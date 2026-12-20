use crate::budget::{BudgetedWriter, ByteLimit, OutputBudget};
use std::borrow::Cow;
use std::io::Write;
use std::ops::Range;

use annotate_snippets::{
    Annotation, AnnotationKind, Group, Level, Renderer, Snippet,
    renderer::{DecorStyle, indexed::IndexedCause},
};
#[allow(unused_imports)]
use bityzba::{ensures, expensive_requires, invariant, new, requires};
use jbotci_diagnostics::{
    Diagnostic, DiagnosticDetailMode, DiagnosticLabel, DiagnosticSeverity, DiagnosticStyledNote,
    DiagnosticTextRole, DiagnosticTextSegment,
};
use jbotci_source::IndexedSource;
use owo_colors::OwoColorize;
use unicode_width::UnicodeWidthStr;

use crate::{GlyphStyle, OutputError};

mod source_view;
use source_view::TerminalSource;

pub const DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH: usize = 80;

#[invariant(*terminal_width > 0, "diagnostic render width must be positive")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DiagnosticRenderOptions {
    pub color: bool,
    pub detail: DiagnosticDetailMode,
    pub glyphs: GlyphStyle,
    pub terminal_width: usize,
}

impl Default for DiagnosticRenderOptions {
    #[requires(true)]
    #[ensures(!ret.color)]
    #[ensures(ret.glyphs == GlyphStyle::default())]
    #[ensures(ret.terminal_width == DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH)]
    fn default() -> Self {
        new!(DiagnosticRenderOptions {
            color: false,
            detail: DiagnosticDetailMode::Summary,
            glyphs: GlyphStyle::default(),
            terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
        })
    }
}

/// Bytes of line records the renderer allocates before it folds.
///
/// `LineInfo` is a borrowed string and four `usize` fields: 16 + 32 = 48.
/// `AnnotatedLineInfo` is a borrowed string, one `usize`, one `Vec`, and one `bool`:
/// 16 + 8 + 24 + 1, padded to 56.
/// Both vectors exist before folding drops unannotated lines.
const DIAGNOSTIC_LINE_RECORD_BYTES: usize = 48 + 56;

#[requires(true)]
#[ensures(ret >= 1)]
fn diagnostic_line_count(source: &str) -> usize {
    if source.is_empty() {
        return 1;
    }
    let newlines = source.bytes().filter(|byte| *byte == b'\n').count();
    if source.as_bytes().last() == Some(&b'\n') {
        newlines
    } else {
        newlines + 1
    }
}

#[requires(true)]
#[ensures(true)]
fn prepare_terminal_field<'a>(
    text: &'a str,
    preparation: &OutputBudget,
) -> Result<Cow<'a, str>, OutputError> {
    let Some(bytes) = crate::styled::escaped_field_len_within(text, preparation.remaining()) else {
        return Err(OutputError::Limit {
            limit: preparation.limit(),
        });
    };
    preparation
        .charge(bytes)
        .map_err(|error| OutputError::Limit { limit: error.limit })?;
    Ok(crate::styled::escape_terminal_field(text))
}

#[requires(true)]
#[ensures(true)]
fn prepare_terminal_note<'a>(
    text: &'a str,
    preparation: &OutputBudget,
) -> Result<Cow<'a, str>, OutputError> {
    let Some(bytes) = crate::styled::escaped_note_len_within(text, preparation.remaining()) else {
        return Err(OutputError::Limit {
            limit: preparation.limit(),
        });
    };
    preparation
        .charge(bytes)
        .map_err(|error| OutputError::Limit { limit: error.limit })?;
    Ok(crate::styled::escape_terminal_note(text))
}

/// Render diagnostics against the source used to construct their spans.
#[requires(!source_label.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn render_indexed_diagnostics_with_limit(
    source_label: &str,
    source: &IndexedSource<'_>,
    diagnostics: &[Diagnostic],
    options: DiagnosticRenderOptions,
    limit: ByteLimit,
) -> Result<String, OutputError> {
    render_diagnostics_with_projection(
        source_label,
        &TerminalSource::new(source),
        diagnostics,
        options,
        limit,
    )
}

#[requires(!source_label.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
fn render_diagnostics_with_projection(
    source_label: &str,
    projection: &TerminalSource<'_, '_>,
    diagnostics: &[Diagnostic],
    options: DiagnosticRenderOptions,
    limit: ByteLimit,
) -> Result<String, OutputError> {
    if diagnostics.is_empty() {
        return Ok(String::new());
    }
    let renderer = diagnostic_renderer(options);
    let request = crate::budget::RequestOutput::for_text(limit);
    let mut output = request.response().writer();
    let preparation = request.projection();
    let source_label = prepare_terminal_field(source_label, &preparation)?;
    let unlimited = limit.get() == usize::MAX;
    let mut line_record_bytes = None;
    let source_text = projection.text();
    for diagnostic in diagnostics {
        let remaining =
            ByteLimit::new(output.remaining()).ok_or_else(|| OutputError::Limit { limit })?;
        if !unlimited {
            if source_text.len() > remaining.get() {
                return Err(OutputError::Limit { limit });
            }
            let line_bytes = line_record_bytes.get_or_insert_with(|| {
                diagnostic_line_count(source_text).checked_mul(DIAGNOSTIC_LINE_RECORD_BYTES)
            });
            if line_bytes.is_none_or(|bytes| bytes > remaining.get()) {
                return Err(OutputError::Limit { limit });
            }
        }
        let message = prepare_terminal_field(&diagnostic.message, &preparation)?;
        let code = prepare_terminal_field(&diagnostic.code, &preparation)?;
        let notes = diagnostic
            .notes
            .iter()
            .map(|note| prepare_terminal_note(note, &preparation))
            .collect::<Result<Vec<_>, _>>()?;
        let label_messages = diagnostic
            .labels
            .iter()
            .map(|label| prepare_terminal_field(&label.message, &preparation))
            .collect::<Result<Vec<_>, _>>()?;
        let group = diagnostic_group(
            source_label.as_ref(),
            source_text,
            diagnostic,
            &label_messages,
            message.as_ref(),
            code.as_ref(),
            &notes,
            options,
            &request,
            remaining,
        )?;
        renderer
            .render_indexed_into(&[group], projection, &mut output, remaining.get())
            .map_err(|_| OutputError::Limit { limit })?;
        if output.last_byte() != Some(b'\n') {
            output
                .write_all(b"\n")
                .map_err(|error| OutputError::from_render_io(error, limit))?;
        }
    }
    Ok(output
        .into_string()
        .expect("diagnostic rendering writes UTF-8"))
}

#[requires(!source_label.is_empty())]
#[ensures(true)]
fn diagnostic_group<'diagnostic>(
    source_label: &'diagnostic str,
    source: &'diagnostic str,
    diagnostic: &'diagnostic Diagnostic,
    label_messages: &'diagnostic [Cow<'diagnostic, str>],
    message: &'diagnostic str,
    code: &'diagnostic str,
    notes: &'diagnostic [Cow<'diagnostic, str>],
    options: DiagnosticRenderOptions,
    request: &crate::budget::RequestOutput,
    limit: ByteLimit,
) -> Result<Group<'diagnostic>, OutputError> {
    let snippet = Snippet::source(source)
        .line_start(1)
        .path(source_label)
        .annotations(
            diagnostic
                .labels
                .iter()
                .zip(label_messages)
                .map(|(label, label_message)| annotation_for_label(label, label_message.as_ref())),
        );
    let mut group = Group::with_title(
        severity_level(diagnostic.severity)
            .primary_title(message)
            .id(code),
    )
    .element(snippet);

    for note in notes {
        group = group.element(Level::NOTE.message(note.as_ref()));
    }
    let mut remaining = limit.get();
    for note in &diagnostic.styled_notes {
        if note.mode.visible_in(options.detail) {
            let note_limit =
                ByteLimit::new(remaining).ok_or_else(|| OutputError::Limit { limit })?;
            let rendered =
                render_styled_note_with_budget(note, options, request.account(note_limit))
                    .map_err(|error| OutputError::from_render_io(error, limit))?;
            let rendered = crate::styled::normalize_terminal_breaks(&rendered).into_owned();
            remaining -= rendered.len();
            group = group.element(Level::NOTE.message(rendered));
        }
    }
    Ok(group)
}

#[requires(true)]
#[ensures(true)]
fn diagnostic_renderer(options: DiagnosticRenderOptions) -> Renderer {
    let renderer = if options.color {
        Renderer::styled()
    } else {
        Renderer::plain()
    };
    let decor_style = match options.glyphs {
        GlyphStyle::Unicode => DecorStyle::Unicode,
        GlyphStyle::Ascii => DecorStyle::Ascii,
    };
    renderer
        .decor_style(decor_style)
        .term_width(options.terminal_width)
}

#[requires(true)]
#[ensures(true)]
fn annotation_for_label<'a>(label: &'a DiagnosticLabel, message: &'a str) -> Annotation<'a> {
    annotation_kind(label.primary)
        .span(label_span(label))
        .label(message)
}

#[requires(true)]
#[ensures(true)]
fn annotation_kind(primary: bool) -> AnnotationKind {
    if primary {
        AnnotationKind::Primary
    } else {
        AnnotationKind::Context
    }
}

#[requires(true)]
#[ensures(true)]
fn severity_level(severity: DiagnosticSeverity) -> Level<'static> {
    match severity {
        DiagnosticSeverity::Error => Level::ERROR,
        DiagnosticSeverity::Warning => Level::WARNING,
        DiagnosticSeverity::Advice => Level::HELP,
    }
}

#[cfg(test)]
#[requires(!note.segments.is_empty())]
#[ensures(!ret.is_empty())]
fn render_styled_note(note: &DiagnosticStyledNote, options: DiagnosticRenderOptions) -> String {
    render_styled_note_with_limit(
        note,
        options,
        ByteLimit::new(usize::MAX).expect("positive limit"),
    )
    .expect("unrestricted diagnostic note")
}

#[cfg(test)]
#[requires(!note.segments.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
fn render_styled_note_with_limit(
    note: &DiagnosticStyledNote,
    options: DiagnosticRenderOptions,
    limit: ByteLimit,
) -> std::io::Result<String> {
    let request = crate::budget::RequestOutput::for_text(limit);
    render_styled_note_with_budget(note, options, request.response())
}

#[requires(!note.segments.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= old(budget.limit()).get()) || ret.is_err())]
fn render_styled_note_with_budget(
    note: &DiagnosticStyledNote,
    options: DiagnosticRenderOptions,
    budget: OutputBudget,
) -> std::io::Result<String> {
    let mut rendered = budget.writer();
    let wrap_width = diagnostic_note_wrap_width(options.terminal_width);
    let mut line_width = 0;
    let mut line_text = String::new();
    for segment in &note.segments {
        render_wrapped_segment(
            &mut rendered,
            &mut line_width,
            &mut line_text,
            segment,
            options.color,
            wrap_width,
        )?;
    }
    Ok(rendered.into_string().expect("diagnostic notes are UTF-8"))
}

#[requires(!segment.text.is_empty() && wrap_width > 0)]
#[ensures(true)]
fn render_wrapped_segment(
    rendered: &mut BudgetedWriter,
    line_width: &mut usize,
    line_text: &mut String,
    segment: &DiagnosticTextSegment,
    color: bool,
    wrap_width: usize,
) -> std::io::Result<()> {
    let text = &segment.text;
    let mut start = 0;
    let mut index = 0;
    let mut whitespace = None;
    while index < text.len() {
        let character = text[index..].chars().next().expect("utf-8 character");
        let character_len = character.len_utf8();
        if character == '\n' || character == '\r' {
            let (content_end, consumed, ending) =
                if character == '\r' && text.as_bytes().get(index + 1) == Some(&b'\n') {
                    (index, 2, "\r\n")
                } else if character == '\n' {
                    (index, 1, "\n")
                } else {
                    (index, 1, "\r")
                };
            if start != content_end {
                push_soft_run(
                    rendered,
                    line_width,
                    line_text,
                    segment.role,
                    &text[start..content_end],
                    color,
                    wrap_width,
                )?;
            }
            push_hard_break(rendered, line_width, line_text, ending)?;
            index += consumed;
            start = index;
            whitespace = None;
            continue;
        }
        let next_whitespace = character.is_whitespace();
        if whitespace.is_some_and(|old| old != next_whitespace) {
            push_soft_run(
                rendered,
                line_width,
                line_text,
                segment.role,
                &text[start..index],
                color,
                wrap_width,
            )?;
            start = index;
        }
        whitespace = Some(next_whitespace);
        index += character_len;
    }
    if start != text.len() {
        push_soft_run(
            rendered,
            line_width,
            line_text,
            segment.role,
            &text[start..],
            color,
            wrap_width,
        )?;
    }
    Ok(())
}

#[requires(!text.is_empty() && wrap_width > 0)]
#[ensures(true)]
fn push_soft_run(
    rendered: &mut BudgetedWriter,
    line_width: &mut usize,
    line_text: &mut String,
    role: DiagnosticTextRole,
    text: &str,
    color: bool,
    wrap_width: usize,
) -> std::io::Result<()> {
    let whitespace = text.chars().all(char::is_whitespace);
    if whitespace {
        let run_width = whitespace_segment_width(role, text, color);
        if *line_width > 0 && *line_width + run_width > wrap_width {
            return push_auto_break(rendered, line_width, line_text);
        }
    }
    let escaped = visible_segment_text(role, text, color, rendered.remaining())?;
    let run_width = UnicodeWidthStr::width(escaped.as_ref());
    if !whitespace
        && *line_width > 0
        && *line_width + run_width > wrap_width
        && !can_trail_previous_run(role, text)
    {
        push_auto_break(rendered, line_width, line_text)?;
    }
    let blank = !matches!((color, role), (false, DiagnosticTextRole::SpecificWord)) && whitespace;
    // Both branches of `visible_segment_text` already escaped the controls, so
    // the escaped text needs no second escape pass and its byte length is the
    // charge. Read the balance here, after a possible line break changed it.
    if escaped.len() > rendered.remaining() {
        return Err(note_byte_limit());
    }
    push_visible_run(
        rendered,
        line_width,
        line_text,
        role,
        escaped.as_ref(),
        color,
        run_width,
        blank,
    )
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn can_trail_previous_run(role: DiagnosticTextRole, text: &str) -> bool {
    role == DiagnosticTextRole::Punctuation
        && text
            .chars()
            .all(|character| matches!(character, ',' | ';' | ':' | ')' | ']' | '}'))
}

#[requires(!visible_text.is_empty())]
#[ensures(true)]
fn push_visible_run(
    rendered: &mut BudgetedWriter,
    line_width: &mut usize,
    line_text: &mut String,
    role: DiagnosticTextRole,
    visible_text: &str,
    color: bool,
    width: usize,
    blank: bool,
) -> std::io::Result<()> {
    if !color || blank {
        rendered.write_all(visible_text.as_bytes())?;
    } else {
        match role {
            DiagnosticTextRole::Construct => write!(rendered, "{}", visible_text.bright_white())?,
            DiagnosticTextRole::SpecificWord => {
                write!(rendered, "{}", visible_text.bright_cyan().italic())?
            }
            DiagnosticTextRole::Selmaho => write!(rendered, "{}", visible_text.bright_cyan())?,
            DiagnosticTextRole::WordCategory => {
                write!(rendered, "{}", visible_text.bright_green())?
            }
            DiagnosticTextRole::Keyword => {
                write!(rendered, "{}", visible_text.truecolor(170, 170, 170))?
            }
            DiagnosticTextRole::Punctuation => write!(rendered, "{}", visible_text.bright_black())?,
            DiagnosticTextRole::Plain => rendered.write_all(visible_text.as_bytes())?,
        }
    }
    *line_width += width;
    line_text.push_str(visible_text);
    Ok(())
}

#[requires(line_ending == "\n" || line_ending == "\r\n" || line_ending == "\r")]
#[ensures(*line_width == 0 && line_text.is_empty() || ret.is_err())]
fn push_hard_break(
    rendered: &mut BudgetedWriter,
    line_width: &mut usize,
    line_text: &mut String,
    line_ending: &str,
) -> std::io::Result<()> {
    rendered.write_all(line_ending.as_bytes())?;
    *line_width = 0;
    line_text.clear();
    Ok(())
}

#[requires(!line_text.is_empty())]
#[ensures(!line_text.is_empty())]
fn push_auto_break(
    rendered: &mut BudgetedWriter,
    line_width: &mut usize,
    line_text: &mut String,
) -> std::io::Result<()> {
    let indent = continuation_indent(line_text);
    rendered.write_all(b"\n")?;
    rendered.write_all(indent.as_bytes())?;
    *line_width = UnicodeWidthStr::width(indent.as_str());
    *line_text = indent;
    Ok(())
}

#[requires(!text.is_empty())]
#[expensive_requires(text.chars().all(char::is_whitespace))]
#[ensures(true)]
fn whitespace_segment_width(role: DiagnosticTextRole, text: &str, color: bool) -> usize {
    let braces = usize::from(matches!(
        (color, role),
        (false, DiagnosticTextRole::SpecificWord)
    ));
    if matches!((color, role), (true, DiagnosticTextRole::WordCategory)) {
        debug_assert!(text.chars().flat_map(char::to_lowercase).eq(text.chars()));
    }
    crate::styled::escaped_display_width(text) + 2 * braces
}

#[requires(!text.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|text| !text.as_ref().is_empty()) || ret.is_err())]
fn visible_segment_text<'text>(
    role: DiagnosticTextRole,
    text: &'text str,
    color: bool,
    remaining: usize,
) -> std::io::Result<Cow<'text, str>> {
    match (color, role) {
        (false, DiagnosticTextRole::SpecificWord) | (true, DiagnosticTextRole::WordCategory) => {
            let owned = crate::styled::write_twice_into_string(Some(remaining), |writer| {
                write_escaped_visible_segment(writer, role, text, color)
            })
            .map_err(|_| note_byte_limit())?;
            Ok(Cow::Owned(owned))
        }
        _ => {
            if crate::styled::escaped_byte_len_within(text, remaining).is_none() {
                return Err(note_byte_limit());
            }
            Ok(crate::styled::escape_terminal_controls(text))
        }
    }
}

#[requires(!text.is_empty())]
#[ensures(true)]
fn write_escaped_visible_segment(
    writer: &mut (impl Write + ?Sized),
    role: DiagnosticTextRole,
    text: &str,
    color: bool,
) -> std::io::Result<()> {
    match (color, role) {
        (false, DiagnosticTextRole::SpecificWord) => {
            writer.write_all(b"{")?;
            crate::styled::write_escaped(writer, text, None)?;
            writer.write_all(b"}")
        }
        (true, DiagnosticTextRole::WordCategory) => {
            let mut utf8 = [0u8; 4];
            for character in text.chars().flat_map(char::to_lowercase) {
                crate::styled::write_escaped(writer, character.encode_utf8(&mut utf8), None)?;
            }
            Ok(())
        }
        _ => crate::styled::write_escaped(writer, text, None),
    }
}

#[requires(!line_text.is_empty())]
#[ensures(!ret.is_empty())]
fn continuation_indent(line_text: &str) -> String {
    let leading_spaces_len = line_text
        .as_bytes()
        .iter()
        .take_while(|byte| **byte == b' ')
        .count();
    let leading_spaces = &line_text[..leading_spaces_len];
    let rest = &line_text[leading_spaces_len..];
    if rest.starts_with("- ") {
        let mut owned = String::with_capacity(leading_spaces.len().saturating_add(2));
        owned.push_str(leading_spaces);
        owned.push_str("  ");
        owned
    } else if !leading_spaces.is_empty() {
        leading_spaces.to_owned()
    } else {
        "  ".to_owned()
    }
}

#[requires(true)]
#[ensures(ret.kind() == std::io::ErrorKind::FileTooLarge)]
fn note_byte_limit() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::FileTooLarge,
        "diagnostic byte limit reached",
    )
}

#[requires(terminal_width > 0)]
#[ensures(ret > 0)]
fn diagnostic_note_wrap_width(terminal_width: usize) -> usize {
    terminal_width
}

#[requires(true)]
#[ensures(ret.start <= ret.end)]
fn label_span(label: &DiagnosticLabel) -> Range<usize> {
    label.span.byte_start..label.span.byte_end
}

#[cfg(test)]
mod tests {
    use jbotci_diagnostics::{
        DiagnosticNoteMode, DiagnosticPhase, DiagnosticSeverity, DiagnosticStyledNote,
        DiagnosticTextRole, DiagnosticTextSegment,
    };
    use jbotci_source::{ByteOffset, SourceId};

    use super::*;

    thread_local! {
        static LARGEST_ALLOCATION: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    #[invariant(true)]
    struct AllocationCounter;

    #[global_allocator]
    static ALLOCATOR: AllocationCounter = AllocationCounter;

    unsafe impl std::alloc::GlobalAlloc for AllocationCounter {
        #[requires(true)]
        #[ensures(true)]
        unsafe fn alloc(&self, layout: std::alloc::Layout) -> *mut u8 {
            LARGEST_ALLOCATION.with(|largest| largest.set(largest.get().max(layout.size())));
            unsafe { std::alloc::System.alloc(layout) }
        }

        #[requires(true)]
        #[ensures(true)]
        unsafe fn dealloc(&self, pointer: *mut u8, layout: std::alloc::Layout) {
            unsafe { std::alloc::System.dealloc(pointer, layout) }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn measure_largest_allocation<T>(run: impl FnOnce() -> T) -> (T, usize) {
        LARGEST_ALLOCATION.with(|largest| largest.set(0));
        let result = run();
        let largest = LARGEST_ALLOCATION.with(|largest| largest.get());
        (result, largest)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fixed_width_morphology_warnings_keep_bounded_layout_work() {
        use jbotci_morphology::{
            MorphologyOptions, segment_words_with_modifiers_with_options_and_source_id_attempt,
        };

        use jbotci_source::measure_source_index_work;

        for copies in [1_000, 2_000, 4_000, 8_000] {
            for word in ["tamza ", "tamza\n"] {
                let text = word.repeat(copies);
                let source = IndexedSource::borrowed(&text);
                let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
                    &text,
                    &MorphologyOptions::default(),
                    None,
                );
                assert!(attempt.result.is_ok());
                assert_eq!(attempt.warnings.len(), copies);
                let (diagnostics, conversion) = measure_source_index_work(|| {
                    attempt
                        .warnings
                        .iter()
                        .map(|warning| warning.to_indexed_diagnostic(None, &source).unwrap())
                        .collect::<Vec<_>>()
                });
                assert_eq!(conversion.table_builds, 1);
                assert_eq!(conversion.indexed_scalars, 6 * copies);
                assert_eq!(conversion.coordinates, 4 * copies);
                assert_eq!(
                    diagnostics
                        .iter()
                        .map(|diagnostic| diagnostic.labels.len())
                        .sum::<usize>(),
                    2 * copies
                );

                let projection = TerminalSource::new(&source);
                let (rendered, render) = measure_source_index_work(|| {
                    render_diagnostics_with_projection(
                        "<input>",
                        &projection,
                        &diagnostics,
                        DiagnosticRenderOptions::default(),
                        ByteLimit::new(usize::MAX).unwrap(),
                    )
                });
                assert!(rendered.is_ok());
                assert_eq!(render.table_builds, 0);
                assert!(render.coordinates <= 64 * copies);
                let work = &projection.work;
                assert_eq!(work.source_rows.get(), copies);
                let visible_source_bytes = if word.ends_with('\n') { 5 } else { 6 } * copies;
                assert_eq!(work.source_bytes.get(), visible_source_bytes);
                assert!(work.rows.get() <= 8 * copies);
                assert!(work.run_writes.get() <= 128 * copies);
                assert!(work.copied_bytes.get() <= 80 * copies);
                assert!(work.emitted_cells.get() <= 512 * copies);
                eprintln!(
                    "warnings={copies} multiline={} conversion={conversion:?} render_coordinates={} projected_bytes={} source_rows={} layout_rows={} run_writes={} copied_bytes={} emitted_cells={}",
                    word.ends_with('\n'),
                    render.coordinates,
                    work.source_bytes.get(),
                    work.source_rows.get(),
                    work.rows.get(),
                    work.run_writes.get(),
                    work.copied_bytes.get(),
                    work.emitted_cells.get()
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn interior_offsets_render_at_the_previous_scalar_boundary() {
        for (source, actual, clamped) in
            [("é", 1..2, 0..2), ("é", 0..1, 0..0), ("a\né", 0..3, 0..2)]
        {
            let options = DiagnosticRenderOptions::default();
            let diagnostic = Diagnostic::new(
                DiagnosticSeverity::Error,
                DiagnosticPhase::Syntax,
                "sample".to_owned(),
                "sample".to_owned(),
                vec![DiagnosticLabel::new(
                    jbotci_source::SourceSpan::new(None, actual.start, actual.end, 0, 0).unwrap(),
                    "L".to_owned(),
                    true,
                )],
                vec![],
                None,
            );
            let snippet = Snippet::source(source)
                .path("source")
                .annotation(AnnotationKind::Primary.span(clamped).label("L"));
            let group = Group::with_title(Level::ERROR.primary_title("sample").id("sample"))
                .element(snippet);
            let mut expected = diagnostic_renderer(options).render(&[group]);
            if !expected.ends_with('\n') {
                expected.push('\n');
            }
            assert_eq!(
                render_indexed_diagnostics_with_limit(
                    "source",
                    &IndexedSource::borrowed(source),
                    &[diagnostic],
                    options,
                    ByteLimit::new(usize::MAX).unwrap()
                )
                .unwrap(),
                expected
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indexed_middle_elision_keeps_the_legacy_layout_limit() {
        for decorations in [DecorStyle::Ascii, DecorStyle::Unicode] {
            let text = "a".repeat(200);
            let indexed = IndexedSource::borrowed(&text);
            let projection = TerminalSource::new(&indexed);
            let snippet = Snippet::source(text.as_str())
                .path("source")
                .annotation(AnnotationKind::Primary.span(0..200).label("L"));
            let groups = [Group::with_title(Level::ERROR.primary_title("sample")).element(snippet)];
            let renderer = Renderer::plain().decor_style(decorations).term_width(20);
            for limit in 1..500 {
                let mut legacy = String::new();
                let mut actual = String::new();
                let expected_result = renderer.render_into(&groups, &mut legacy, limit);
                let actual_result =
                    renderer.render_indexed_into(&groups, &projection, &mut actual, limit);
                assert_eq!(
                    (actual_result, actual),
                    (expected_result, legacy),
                    "layout limit {limit}"
                );
            }
        }
    }

    #[requires(true)]
    #[ensures(!ret.labels.is_empty())]
    fn warning_diagnostic(source: &str) -> Diagnostic {
        let span = jbotci_source::IndexedSource::borrowed(source)
            .span_from_bytes(
                Some(SourceId("<input>".to_owned())),
                jbotci_source::ByteOffset(9),
                jbotci_source::ByteOffset(14),
            )
            .expect("test span is valid");
        Diagnostic::new(
            DiagnosticSeverity::Warning,
            DiagnosticPhase::Syntax,
            "syntax.warning.experimental-fihoi-adverbial".to_owned(),
            "experimental syntax".to_owned(),
            vec![DiagnosticLabel::new(
                span,
                "FIhOI bridi/subbridi adverbial term".to_owned(),
                true,
            )],
            vec!["syntax accepted with warning".to_owned()],
            Some(2),
        )
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_plain_warning_with_source_label_and_span_text() {
        let source = "mi klama fi'oi broda";
        let rendered = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(source),
            &[warning_diagnostic(source)],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("render diagnostic");

        assert!(rendered.contains("warning"));
        assert!(rendered.contains("syntax.warning.experimental-fihoi-adverbial"));
        assert!(rendered.contains("<input>"));
        assert!(rendered.contains("fi'oi"));
        assert!(rendered.contains("FIhOI bridi/subbridi adverbial term"));
        assert!(rendered.contains("syntax accepted with warning"));
        assert!(!rendered.contains("\x1b["));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_color_when_requested() {
        let source = "mi klama fi'oi broda";
        let rendered = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(source),
            &[warning_diagnostic(source)],
            new!(DiagnosticRenderOptions {
                color: true,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("render diagnostic");

        assert!(rendered.contains("\x1b["));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ascii_decor_style_preserves_source_snippet() {
        let source = "mi kláma fi'oi broda";
        let rendered = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(source),
            &[warning_diagnostic(source)],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::Ascii,
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("render ASCII diagnostic");

        assert!(rendered.contains("--> <input>:"));
        assert!(!rendered.contains('╭'));
        assert!(rendered.contains("mi kláma fi'oi broda"));
        assert!(rendered.contains("^^^^^"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_diagnostics_render_empty_text() {
        let rendered = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed("coi"),
            &[],
            new!(DiagnosticRenderOptions {
                color: true,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("render diagnostics");

        assert_eq!(rendered, "");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn styled_notes_respect_detail_mode_and_plain_word_braces() {
        let source = "mi klama fi'oi broda";
        let diagnostic = warning_diagnostic(source).with_styled_notes(vec![
            DiagnosticStyledNote::new(
                DiagnosticNoteMode::Summary,
                vec![
                    DiagnosticTextSegment::new(
                        DiagnosticTextRole::Plain,
                        "expected one of: ".to_owned(),
                    ),
                    DiagnosticTextSegment::new(DiagnosticTextRole::SpecificWord, "lo".to_owned()),
                ],
            ),
            DiagnosticStyledNote::new(
                DiagnosticNoteMode::Detailed,
                vec![DiagnosticTextSegment::new(
                    DiagnosticTextRole::Plain,
                    "needs one of:\n- selbri".to_owned(),
                )],
            ),
        ]);

        let summary = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(source),
            std::slice::from_ref(&diagnostic),
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("summary diagnostic");
        assert!(summary.contains("expected one of: {lo}"));
        assert!(!summary.contains("needs one of:"));

        let detailed = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(source),
            &[diagnostic],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Detailed,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("detailed diagnostic");
        assert!(detailed.contains("needs one of:"));
        assert!(!detailed.contains("expected one of: {lo}"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn discarded_wrap_spaces_do_not_consume_the_output_budget() {
        for spaces in [127, 128] {
            let note = DiagnosticStyledNote::new(
                DiagnosticNoteMode::Always,
                vec![DiagnosticTextSegment::new(
                    DiagnosticTextRole::Plain,
                    format!("x{}y", " ".repeat(spaces)),
                )],
            );
            let diagnostic = Diagnostic::new(
                DiagnosticSeverity::Error,
                DiagnosticPhase::Syntax,
                "c".to_owned(),
                "msg".to_owned(),
                vec![DiagnosticLabel::new(
                    IndexedSource::borrowed("x")
                        .span_from_bytes(None, ByteOffset(0), ByteOffset(1))
                        .unwrap(),
                    "label".to_owned(),
                    true,
                )],
                vec![],
                None,
            )
            .with_styled_notes(vec![note]);
            let render = |limit| {
                render_indexed_diagnostics_with_limit(
                    "src",
                    &IndexedSource::borrowed("x"),
                    std::slice::from_ref(&diagnostic),
                    DiagnosticRenderOptions::default(),
                    ByteLimit::new(limit).unwrap(),
                )
            };
            let expected = render(usize::MAX).unwrap();
            assert_eq!(expected.len(), 95);
            assert_eq!(render(128).unwrap(), expected);
            assert!(render(94).is_err());
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn styled_notes_color_specific_words_without_plain_braces() {
        let source = "mi klama fi'oi broda";
        let diagnostic =
            warning_diagnostic(source).with_styled_notes(vec![DiagnosticStyledNote::new(
                DiagnosticNoteMode::Summary,
                vec![DiagnosticTextSegment::new(
                    DiagnosticTextRole::SpecificWord,
                    "lo".to_owned(),
                )],
            )]);

        let rendered = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(source),
            &[diagnostic],
            new!(DiagnosticRenderOptions {
                color: true,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("color diagnostic");
        assert!(rendered.contains("\x1b["));
        assert!(rendered.contains("lo"));
        assert!(!rendered.contains("{lo}"));
        assert!(rendered.contains("\x1b[3m"));
        assert!(!rendered.contains("\x1b[4m"));
        assert!(rendered.contains("\x1b[96m"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn styled_segment_visible_text_matches_color_policy() {
        assert_eq!(
            visible_segment_text(
                DiagnosticTextRole::WordCategory,
                "KOhA SUMTI",
                false,
                usize::MAX
            )
            .unwrap(),
            "KOhA SUMTI"
        );
        assert_eq!(
            visible_segment_text(
                DiagnosticTextRole::WordCategory,
                "KOhA SUMTI",
                true,
                usize::MAX
            )
            .unwrap(),
            "koha sumti"
        );
        assert_eq!(
            visible_segment_text(DiagnosticTextRole::SpecificWord, "lo", false, usize::MAX)
                .unwrap(),
            "{lo}"
        );
        assert_eq!(
            visible_segment_text(DiagnosticTextRole::SpecificWord, "lo", true, usize::MAX).unwrap(),
            "lo"
        );
        assert_eq!(
            visible_segment_text(DiagnosticTextRole::Selmaho, "GAhO", true, usize::MAX).unwrap(),
            "GAhO"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn visible_segment_width_matches_every_transformed_representation() {
        for (role, color, text) in [
            (DiagnosticTextRole::SpecificWord, false, "lo"),
            (DiagnosticTextRole::WordCategory, true, "KOhA SUMTI"),
            (DiagnosticTextRole::Construct, true, "a\u{1b}b"),
            (DiagnosticTextRole::Plain, false, "x  y"),
        ] {
            let visible = visible_segment_text(role, text, color, usize::MAX).unwrap();
            let transformed = match (color, role) {
                (false, DiagnosticTextRole::SpecificWord) => format!("{{{text}}}"),
                (true, DiagnosticTextRole::WordCategory) => text.to_lowercase(),
                _ => text.to_owned(),
            };
            let expected = crate::styled::escape_terminal_controls(&transformed);
            assert_eq!(visible, expected);
            assert_eq!(
                UnicodeWidthStr::width(visible.as_ref()),
                UnicodeWidthStr::width(expected.as_ref())
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn whitespace_width_borrows_braces_lowercase_and_escapes() {
        for (role, color, text) in [
            (DiagnosticTextRole::SpecificWord, false, " \u{b}"),
            (DiagnosticTextRole::WordCategory, true, " \u{2003}"),
            (DiagnosticTextRole::Plain, false, " \u{b}"),
        ] {
            let visible = visible_segment_text(role, text, color, usize::MAX).unwrap();
            assert_eq!(
                whitespace_segment_width(role, text, color),
                UnicodeWidthStr::width(visible.as_ref())
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn display_width_uses_the_whole_transformed_run() {
        let note = DiagnosticStyledNote::new(
            DiagnosticNoteMode::Always,
            vec![
                DiagnosticTextSegment::new(
                    DiagnosticTextRole::Plain,
                    format!("{} ", "x".repeat(37)),
                ),
                DiagnosticTextSegment::new(
                    DiagnosticTextRole::WordCategory,
                    "👩\u{200d}💻".to_owned(),
                ),
            ],
        );
        let diagnostic = Diagnostic::new(
            DiagnosticSeverity::Error,
            DiagnosticPhase::Syntax,
            "c".to_owned(),
            "msg".to_owned(),
            vec![DiagnosticLabel::new(
                IndexedSource::borrowed("x")
                    .span_from_bytes(None, ByteOffset(0), ByteOffset(1))
                    .unwrap(),
                "label".to_owned(),
                true,
            )],
            vec![],
            None,
        )
        .with_styled_notes(vec![note]);
        let options = new!(DiagnosticRenderOptions {
            color: true,
            detail: DiagnosticDetailMode::Summary,
            glyphs: GlyphStyle::default(),
            terminal_width: 40,
        });
        let rendered = render_indexed_diagnostics_with_limit(
            "src",
            &IndexedSource::borrowed("x"),
            &[diagnostic],
            options,
            ByteLimit::new(2_000).unwrap(),
        )
        .unwrap();
        assert!(rendered.contains(" \u{1b}[92m👩\u{200d}💻\u{1b}[39m\n"));
        assert!(!rendered.contains("\n            \u{1b}[92m"));
        let visible = visible_segment_text(
            DiagnosticTextRole::WordCategory,
            "👩\u{200d}💻",
            true,
            2_000,
        )
        .unwrap();
        assert_eq!(UnicodeWidthStr::width(visible.as_ref()), 2);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn refused_and_discarded_runs_do_not_allocate_their_transformed_text() {
        for (role, character, color, succeeds) in [
            (DiagnosticTextRole::SpecificWord, 'x', false, false),
            (DiagnosticTextRole::WordCategory, 'A', true, false),
            (DiagnosticTextRole::Plain, '\u{1b}', false, false),
            (DiagnosticTextRole::Plain, 'x', false, false),
            (DiagnosticTextRole::SpecificWord, ' ', false, true),
        ] {
            for count in [1_024, 16_384, 262_144] {
                let note = DiagnosticStyledNote::new(
                    DiagnosticNoteMode::Always,
                    vec![
                        DiagnosticTextSegment::new(DiagnosticTextRole::Plain, "x".to_owned()),
                        DiagnosticTextSegment::new(role, character.to_string().repeat(count)),
                    ],
                );
                let diagnostic = Diagnostic::new(
                    DiagnosticSeverity::Error,
                    DiagnosticPhase::Syntax,
                    "c".to_owned(),
                    "msg".to_owned(),
                    vec![DiagnosticLabel::new(
                        IndexedSource::borrowed("x")
                            .span_from_bytes(None, ByteOffset(0), ByteOffset(1))
                            .unwrap(),
                        "label".to_owned(),
                        true,
                    )],
                    vec![],
                    None,
                )
                .with_styled_notes(vec![note]);
                let mut options = DiagnosticRenderOptions::default().into_data();
                options.color = color;
                options.terminal_width = 40;
                let options = DiagnosticRenderOptions::from_data(options);
                let (result, largest) = measure_largest_allocation(|| {
                    render_indexed_diagnostics_with_limit(
                        "src",
                        &IndexedSource::borrowed("x"),
                        &[diagnostic],
                        options,
                        ByteLimit::new(128).unwrap(),
                    )
                });
                assert_eq!(result.is_ok(), succeeds, "{role:?} {character:?} {count}");
                assert!(
                    largest < 1_024,
                    "{role:?} {character:?} {count} allocated {largest} bytes"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn term_width_elides_long_single_line_source() {
        let source = "mi klama lo mutce mutce mutce mutce mutce mutce mutce mutce zdani";
        let start = source.find("zdani").expect("highlight word");
        let end = start + "zdani".len();
        let span = jbotci_source::IndexedSource::borrowed(source)
            .span_from_bytes(
                Some(SourceId("<input>".to_owned())),
                jbotci_source::ByteOffset(start),
                jbotci_source::ByteOffset(end),
            )
            .expect("highlight span");
        let diagnostic = Diagnostic::new(
            DiagnosticSeverity::Warning,
            DiagnosticPhase::Syntax,
            "syntax.warning.test".to_owned(),
            "test warning".to_owned(),
            vec![DiagnosticLabel::new(span, "end label".to_owned(), true)],
            Vec::new(),
            None,
        );
        let rendered = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(source),
            &[diagnostic],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: 44,
            }),
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("render long source diagnostic");

        assert!(rendered.contains('…'));
        assert!(rendered.contains("zdani"));
        assert!(!rendered.contains(source));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn styled_summary_notes_wrap_before_styling() {
        let note = DiagnosticStyledNote::new(
            DiagnosticNoteMode::Summary,
            vec![
                DiagnosticTextSegment::new(
                    DiagnosticTextRole::Plain,
                    "expected one of: ".to_owned(),
                ),
                DiagnosticTextSegment::new(DiagnosticTextRole::SpecificWord, "lo".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ", ".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::SpecificWord, "le".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ", ".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::WordCategory, "BRIVLA".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ", ".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Selmaho, "GAhO".to_owned()),
            ],
        );
        let rendered = render_styled_note(
            &note,
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: 36,
            }),
        );

        assert!(rendered.contains('\n'));
        assert!(rendered.contains("{lo}"));
        assert!(rendered.contains("BRIVLA"));
        assert!(!rendered.contains("\x1b["));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn styled_detailed_bullets_wrap_with_continuation_indent() {
        let note = DiagnosticStyledNote::new(
            DiagnosticNoteMode::Detailed,
            vec![
                DiagnosticTextSegment::new(DiagnosticTextRole::Plain, "needs one of:\n".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, "- ".to_owned()),
                DiagnosticTextSegment::new(
                    DiagnosticTextRole::Construct,
                    "free modifier".to_owned(),
                ),
                DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, " (".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::SpecificWord, "lo'ai".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ", ".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::SpecificWord, "sa'ai".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ", ".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::SpecificWord, "le'ai".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, " or ".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Selmaho, "XI".to_owned()),
                DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ")".to_owned()),
            ],
        );
        let rendered = render_styled_note(
            &note,
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Detailed,
                glyphs: GlyphStyle::default(),
                terminal_width: 38,
            }),
        );

        assert!(rendered.contains("\n  "));
        assert!(rendered.contains("- free modifier"));
        assert!(rendered.contains("{lo'ai}"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn non_ascii_byte_span_renders_source_text() {
        let source = "mi kláma fi'oi broda";
        let start = source.find("kláma").expect("non-ASCII word");
        let end = start + "kláma".len();
        let span = jbotci_source::IndexedSource::borrowed(source)
            .span_from_bytes(
                Some(SourceId("<input>".to_owned())),
                jbotci_source::ByteOffset(start),
                jbotci_source::ByteOffset(end),
            )
            .expect("non-ASCII byte span");
        let diagnostic = Diagnostic::new(
            DiagnosticSeverity::Warning,
            DiagnosticPhase::Syntax,
            "syntax.warning.test".to_owned(),
            "test warning".to_owned(),
            vec![DiagnosticLabel::new(
                span,
                "non-ASCII label".to_owned(),
                true,
            )],
            Vec::new(),
            None,
        );
        let rendered = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(source),
            &[diagnostic],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("render non-ASCII diagnostic");

        assert!(rendered.contains("kláma"));
        assert!(rendered.contains("non-ASCII label"));
    }

    #[invariant(start <= end)]
    struct MultilineTestLabel<'a> {
        start: usize,
        end: usize,
        message: &'a str,
        is_primary: bool,
    }

    #[requires(labels.iter().all(|label| {
        label.start <= label.end
            && label.end <= source.len()
            && source.is_char_boundary(label.start)
            && source.is_char_boundary(label.end)
    }))]
    #[ensures(true)]
    fn render_unicode_multiline_diagnostic(
        source: &str,
        labels: &[MultilineTestLabel<'_>],
        terminal_width: usize,
    ) -> String {
        let source = IndexedSource::borrowed(source);
        let labels = labels
            .iter()
            .map(|label| {
                let span = source
                    .span_from_bytes(
                        Some(SourceId("<input>".to_owned())),
                        ByteOffset(label.start),
                        ByteOffset(label.end),
                    )
                    .expect("multiline diagnostic span");
                DiagnosticLabel::new(span, label.message.to_owned(), label.is_primary)
            })
            .collect();
        let diagnostic = Diagnostic::new(
            DiagnosticSeverity::Error,
            DiagnosticPhase::Morphology,
            "morphology.unterminated-zoi-quote".to_owned(),
            "unterminated ZOI quote".to_owned(),
            labels,
            Vec::new(),
            None,
        );
        render_indexed_diagnostics_with_limit(
            "<input>",
            &source,
            &[diagnostic],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::Unicode,
                terminal_width,
            }),
            ByteLimit::new(usize::MAX).expect("positive limit"),
        )
        .expect("render unicode multiline diagnostic")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn three_line_multiline_span_cuts_from_the_left_at_term_width() {
        let xs = "x".repeat(200);
        let source = format!("{xs} mi zoi gy. abc\nabc\n{xs}");
        let secondary_start = source.find("zoi gy.").expect("zoi opener");
        let secondary_end = secondary_start + "zoi gy.".len();
        let primary_start = source.find("abc").expect("quote body");

        let rendered = render_unicode_multiline_diagnostic(
            &source,
            &[
                new!(MultilineTestLabel {
                    start: primary_start,
                    end: source.len(),
                    message: "expected closing delimiter `gy`",
                    is_primary: true,
                }),
                new!(MultilineTestLabel {
                    start: secondary_start,
                    end: secondary_end,
                    message: "while parsing ZOI quote",
                    is_primary: false,
                }),
            ],
            80,
        );

        assert_eq!(
            rendered,
            concat!(
                "error[morphology.unterminated-zoi-quote]: unterminated ZOI quote\n",
                "  ╭▸ <input>:1:213\n",
                "  │\n",
                "1 │   …xxxxxxxxxxxxxxxxxxx mi zoi gy. abc\n",
                "  │ ┏━━━━━━━━━━━━━━━━━━━━━━━━━┬──────━┛\n",
                "  │ ┃                         │\n",
                "  │ ┃                         while parsing ZOI quote\n",
                "2 │ ┃ …\n",
                "3 │ ┃ …xxxxxxxxxxxxxxxxxxx\n",
                "  ╰╴┗━━━━━━━━━━━━━━━━━━━━┛ expected closing delimiter `gy`\n",
            )
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn elided_multiline_span_renders_unicode_dotted_elision_glyphs() {
        let mut source = String::from("mi zoi gy. abc");
        for _ in 0..30 {
            source.push_str("\n  abc");
        }
        let secondary_start = source.find("zoi gy.").expect("zoi opener");
        let secondary_end = secondary_start + "zoi gy.".len();
        let primary_start = source.find("abc").expect("quote body");

        let rendered_primary = render_unicode_multiline_diagnostic(
            &source,
            &[
                new!(MultilineTestLabel {
                    start: primary_start,
                    end: source.len(),
                    message: "expected closing delimiter `gy`",
                    is_primary: true,
                }),
                new!(MultilineTestLabel {
                    start: secondary_start,
                    end: secondary_end,
                    message: "while parsing ZOI quote",
                    is_primary: false,
                }),
            ],
            80,
        );

        assert_eq!(
            rendered_primary,
            concat!(
                "error[morphology.unterminated-zoi-quote]: unterminated ZOI quote\n",
                "   ╭▸ <input>:1:12\n",
                "   │\n",
                " 1 │   mi zoi gy. abc\n",
                "   │ ┏━━━━┬──────━┛\n",
                "   │ ┃    │\n",
                "   │ ┃    while parsing ZOI quote\n",
                " 2 │ ┃   abc\n",
                " 3 │ ┃   abc\n",
                " 4 │ ┃   abc\n",
                "   ┆ ┇\n",
                "30 │ ┃   abc\n",
                "31 │ ┃   abc\n",
                "   ╰╴┗━━━━━┛ expected closing delimiter `gy`\n",
            )
        );

        let rendered_secondary = render_unicode_multiline_diagnostic(
            &source,
            &[
                new!(MultilineTestLabel {
                    start: 0,
                    end: 2,
                    message: "primary marker",
                    is_primary: true,
                }),
                new!(MultilineTestLabel {
                    start: primary_start,
                    end: source.len(),
                    message: "secondary span",
                    is_primary: false,
                }),
            ],
            80,
        );
        assert!(rendered_secondary.contains("\n   ┆ ┆\n"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exhausted_diagnostic_preparation_keeps_the_typed_quota_error() {
        for (role, color) in [
            (DiagnosticTextRole::SpecificWord, false),
            (DiagnosticTextRole::WordCategory, true),
        ] {
            assert_eq!(
                visible_segment_text(role, "lo", color, 0)
                    .unwrap_err()
                    .kind(),
                std::io::ErrorKind::FileTooLarge
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_diagnostics_skip_a_long_source() {
        let source = " ".repeat(1_000_000);
        let options = new!(DiagnosticRenderOptions {
            color: false,
            detail: DiagnosticDetailMode::Summary,
            glyphs: GlyphStyle::default(),
            terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
        });
        let rendered = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(&source),
            &[],
            options,
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("empty");
        assert_eq!(rendered, "");
        let (limited, work) = jbotci_source::measure_source_index_work(|| {
            render_indexed_diagnostics_with_limit(
                "<input>",
                &IndexedSource::borrowed(&source),
                &[],
                options,
                ByteLimit::new(32).expect("positive limit"),
            )
        });
        assert_eq!(
            limited.expect("empty diagnostics do not read the source budget"),
            ""
        );
        assert_eq!(work.table_builds, 0);
        assert_eq!(work.indexed_scalars, 0);
        assert_eq!(work.coordinates, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_source_longer_than_the_budget_is_refused_before_the_snippet() {
        // One line costs 48 + 56 = 104 record bytes, which is under this budget.
        // The source itself is longer than the budget, so the length check is the one that fires.
        let source = "a".repeat(200);
        let diagnostic = primary_on_first_byte(&source);
        let options = plain_options();
        let limited = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(&source),
            &[diagnostic],
            options,
            ByteLimit::new(150).expect("positive limit"),
        );
        assert!(
            matches!(limited, Err(OutputError::Limit { .. })),
            "{limited:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn many_lines_are_refused_when_their_records_exceed_the_budget() {
        // `LineInfo` is 48 bytes and `AnnotatedLineInfo` is 56. The product is 104 per line.
        // The source is shorter than the budget. Twenty lines cost 2,080 record bytes.
        let source = format!("a{}", "\n".repeat(20));
        assert!(source.len() <= 104);
        let diagnostic = primary_on_first_byte(&source);
        let options = plain_options();
        let limited = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(&source),
            &[diagnostic],
            options,
            ByteLimit::new(104).expect("positive limit"),
        );
        assert!(
            matches!(limited, Err(OutputError::Limit { .. })),
            "{limited:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn local_rendering_does_not_apply_the_server_line_budget() {
        let long_source = "a".repeat(200);
        let many_lines = format!("a{}", "\n".repeat(20));
        let options = plain_options();
        for source in [&long_source, &many_lines] {
            let rendered = render_indexed_diagnostics_with_limit(
                "<input>",
                &IndexedSource::borrowed(source),
                &[primary_on_first_byte(source)],
                options,
                ByteLimit::new(usize::MAX).unwrap(),
            )
            .expect("local render");
            assert!(rendered.contains('a'), "{rendered}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_short_limit_stops_a_long_unannotated_source() {
        let mut source = String::from("mi klama\n");
        source.push_str(&" ".repeat(1_000_000));
        source.push_str("SENTINEL_UNANNOTATED");
        let span = jbotci_source::IndexedSource::borrowed(&source)
            .span_from_bytes(
                Some(SourceId("<input>".to_owned())),
                jbotci_source::ByteOffset(0),
                jbotci_source::ByteOffset(2),
            )
            .expect("span on mi");
        let diagnostic = Diagnostic::new(
            DiagnosticSeverity::Error,
            DiagnosticPhase::Syntax,
            "syntax.sample".to_owned(),
            "sample".to_owned(),
            vec![DiagnosticLabel::new(span, "here".to_owned(), true)],
            Vec::new(),
            None,
        );
        let options = plain_options();
        let rendered = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(&source),
            &[diagnostic.clone()],
            options,
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("local render of a long source");
        assert!(rendered.len() < 10_000, "{}", rendered.len());
        assert!(rendered.contains("mi klama"), "{rendered}");
        assert!(!rendered.contains("SENTINEL_UNANNOTATED"), "{rendered}");
        let limited = render_indexed_diagnostics_with_limit(
            "<input>",
            &IndexedSource::borrowed(&source),
            &[diagnostic],
            options,
            ByteLimit::new(32).expect("positive limit"),
        );
        assert!(
            matches!(limited, Err(OutputError::Limit { .. })),
            "{limited:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn single_line_fields_escape_breaks_and_notes_keep_both_words() {
        let source = "mi";
        let span = jbotci_source::IndexedSource::borrowed(source)
            .span_from_bytes(
                Some(SourceId("<input>".to_owned())),
                jbotci_source::ByteOffset(0),
                jbotci_source::ByteOffset(source.len()),
            )
            .expect("span on mi");
        let diagnostic = Diagnostic::new(
            DiagnosticSeverity::Error,
            DiagnosticPhase::Syntax,
            "code\rX".to_owned(),
            "msg\nY".to_owned(),
            vec![DiagnosticLabel::new(span, "lab\rel".to_owned(), true)],
            vec!["note\rline".to_owned()],
            None,
        )
        .with_styled_notes(vec![DiagnosticStyledNote::new(
            DiagnosticNoteMode::Summary,
            vec![DiagnosticTextSegment::new(
                DiagnosticTextRole::Plain,
                "wide\rpart".to_owned(),
            )],
        )]);
        let rendered = render_indexed_diagnostics_with_limit(
            "bad\r\nFAKE.loj",
            &IndexedSource::borrowed(source),
            &[diagnostic],
            plain_options(),
            ByteLimit::new(usize::MAX).unwrap(),
        )
        .expect("escaped diagnostic");
        assert!(!rendered.contains('\r'), "{rendered:?}");
        assert!(rendered.contains("bad\\u{d}\\u{a}FAKE.loj"), "{rendered:?}");
        assert!(rendered.contains("code\\u{d}X"), "{rendered:?}");
        assert!(rendered.contains("msg\\u{a}Y"), "{rendered:?}");
        assert!(rendered.contains("lab\\u{d}el"), "{rendered:?}");
        assert!(rendered.contains("note"), "{rendered:?}");
        assert!(rendered.contains("line"), "{rendered:?}");
        assert!(rendered.contains("wide"), "{rendered:?}");
        assert!(rendered.contains("part"), "{rendered:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn styled_notes_reset_before_crlf_and_keep_blank_lines_bare() {
        let note = DiagnosticStyledNote::new(
            DiagnosticNoteMode::Summary,
            vec![DiagnosticTextSegment::new(
                DiagnosticTextRole::Construct,
                "hello\r\n\r\nworld".to_owned(),
            )],
        );
        let rendered = render_styled_note(
            &note,
            new!(DiagnosticRenderOptions {
                color: true,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: 80,
            }),
        );
        assert!(
            rendered
                .lines()
                .all(|line| line.is_empty() || line.ends_with("\x1b[39m")),
            "{rendered:?}"
        );
        assert_eq!(rendered.lines().nth(1), Some(""), "{rendered:?}");
        assert!(!rendered.contains("\r\x1b"), "{rendered:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn styled_notes_leave_whitespace_lines_and_lone_cr_unstyled() {
        let note = DiagnosticStyledNote::new(
            DiagnosticNoteMode::Summary,
            vec![DiagnosticTextSegment::new(
                DiagnosticTextRole::Construct,
                "hello\n   \n\t\nworld\rwide".to_owned(),
            )],
        );
        let rendered = render_styled_note(
            &note,
            new!(DiagnosticRenderOptions {
                color: true,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: 80,
            }),
        );
        let mut lines = Vec::new();
        let mut rest = rendered.as_str();
        while let Some(index) = rest.find(['\n', '\r']) {
            lines.push(&rest[..index]);
            let width = if rest.as_bytes().get(index) == Some(&b'\r')
                && rest.as_bytes().get(index + 1) == Some(&b'\n')
            {
                2
            } else {
                1
            };
            rest = &rest[index + width..];
        }
        lines.push(rest);
        assert_eq!(
            lines,
            [
                "\x1b[97mhello\x1b[39m",
                "   ",
                "\t",
                "\x1b[97mworld\x1b[39m",
                "\x1b[97mwide\x1b[39m"
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn styled_notes_escape_controls_in_both_modes() {
        let note = DiagnosticStyledNote::new(
            DiagnosticNoteMode::Summary,
            vec![DiagnosticTextSegment::new(
                DiagnosticTextRole::Construct,
                "a\u{1b}b\u{07}\u{7f}\u{9f}".to_owned(),
            )],
        );
        for color in [false, true] {
            let rendered = render_styled_note(
                &note,
                new!(DiagnosticRenderOptions {
                    color,
                    detail: DiagnosticDetailMode::Summary,
                    glyphs: GlyphStyle::default(),
                    terminal_width: 80,
                }),
            );
            assert!(
                rendered.contains("a\\u{1b}b\\u{7}\u{7f}\u{9f}"),
                "{rendered:?}"
            );
            assert!(rendered.contains('\u{7f}'), "{rendered:?}");
            assert!(rendered.contains('\u{9f}'), "{rendered:?}");
            if !color {
                assert!(!rendered.contains('\u{1b}'), "{rendered:?}");
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn plain_options() -> DiagnosticRenderOptions {
        new!(DiagnosticRenderOptions {
            color: false,
            detail: DiagnosticDetailMode::Summary,
            glyphs: GlyphStyle::Ascii,
            terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
        })
    }

    #[requires(!source.is_empty())]
    #[ensures(ret.labels.iter().any(|label| label.primary))]
    fn primary_on_first_byte(source: &str) -> Diagnostic {
        let end = source.chars().next().expect("source byte").len_utf8();
        let span = jbotci_source::IndexedSource::borrowed(source)
            .span_from_bytes(
                Some(SourceId("<input>".to_owned())),
                jbotci_source::ByteOffset(0),
                jbotci_source::ByteOffset(end),
            )
            .expect("span on the first byte");
        Diagnostic::new(
            DiagnosticSeverity::Error,
            DiagnosticPhase::Syntax,
            "syntax.sample".to_owned(),
            "sample".to_owned(),
            vec![DiagnosticLabel::new(span, "here".to_owned(), true)],
            Vec::new(),
            None,
        )
    }
}

#[cfg(test)]
mod escaped_budget_tests {
    use super::*;
    use jbotci_diagnostics::DiagnosticPhase;
    use jbotci_source::ByteOffset;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn escaped_title_uses_its_exact_output_boundary() {
        for n in [4, 16, 64] {
            let span = IndexedSource::borrowed("x")
                .span_from_bytes(None, ByteOffset(0), ByteOffset(1))
                .unwrap();
            let diagnostic = Diagnostic::new(
                DiagnosticSeverity::Error,
                DiagnosticPhase::Syntax,
                "sample".into(),
                "\x1b".repeat(n),
                vec![DiagnosticLabel::new(span, "L".into(), true)],
                vec![],
                None,
            );
            let expected = 63 + 6 * n;
            let fit_limit = expected.max(104);
            let fits = render_indexed_diagnostics_with_limit(
                "input",
                &IndexedSource::borrowed("x"),
                std::slice::from_ref(&diagnostic),
                DiagnosticRenderOptions::default(),
                ByteLimit::new(fit_limit).unwrap(),
            )
            .unwrap();
            assert_eq!(fits.len(), expected);
            assert!(matches!(
                render_indexed_diagnostics_with_limit(
                    "input",
                    &IndexedSource::borrowed("x"),
                    std::slice::from_ref(&diagnostic),
                    DiagnosticRenderOptions::default(),
                    ByteLimit::new(fit_limit - 1).unwrap(),
                ),
                Err(OutputError::Limit { .. })
            ));
        }
    }
}
