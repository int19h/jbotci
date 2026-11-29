use crate::budget::{BudgetedWriter, ByteLimit, OutputBudget};
use std::borrow::Cow;
use std::io::Write;
use std::ops::Range;

use annotate_snippets::{
    Annotation, AnnotationKind, Group, Level, Renderer, Snippet, renderer::DecorStyle,
};
#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
use jbotci_diagnostics::{
    Diagnostic, DiagnosticDetailMode, DiagnosticLabel, DiagnosticSeverity, DiagnosticStyledNote,
    DiagnosticTextRole, DiagnosticTextSegment,
};
use owo_colors::OwoColorize;
use unicode_width::UnicodeWidthStr;

use crate::{GlyphStyle, OutputError};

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

#[requires(!source_label.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|text| text.is_empty() == diagnostics.is_empty()) || ret.is_err())]
pub fn render_diagnostics(
    source_label: &str,
    source: &str,
    diagnostics: &[Diagnostic],
    options: DiagnosticRenderOptions,
) -> Result<String, OutputError> {
    render_diagnostics_with_limit(
        source_label,
        source,
        diagnostics,
        options,
        ByteLimit::new(usize::MAX).expect("positive limit"),
    )
}

#[requires(!source_label.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn render_diagnostics_with_limit(
    source_label: &str,
    source: &str,
    diagnostics: &[Diagnostic],
    options: DiagnosticRenderOptions,
    limit: ByteLimit,
) -> Result<String, OutputError> {
    if diagnostics.is_empty() {
        return Ok(String::new());
    }
    let renderer = diagnostic_renderer(options);
    let mut output = OutputBudget::new(limit).writer();
    let limited = limit.get() != usize::MAX;
    let mut escaped_label: Option<Cow<'_, str>> = None;
    for diagnostic in diagnostics {
        let remaining =
            ByteLimit::new(output.remaining()).ok_or_else(|| OutputError::Limit { limit })?;
        if limited {
            let escaped_label_live = match &escaped_label {
                Some(Cow::Owned(text)) => text.capacity(),
                _ => 0,
            };
            let _charge = crate::diagnostic_bound::diagnostic_heap_charge(
                source_label,
                source,
                diagnostic,
                options,
                output.as_bytes().len(),
                output.capacity(),
                escaped_label_live,
                limit.get(),
            )
            .filter(|charge| charge.total <= limit.get())
            .ok_or(OutputError::Limit { limit })?;
        }
        if escaped_label.is_none() {
            escaped_label = Some(crate::styled::escape_terminal_field(source_label));
        }
        let source_label = escaped_label.as_ref().expect("label escaped above");
        let message = crate::styled::escape_terminal_field(&diagnostic.message);
        let code = crate::styled::escape_terminal_field(&diagnostic.code);
        let mut notes = Vec::with_capacity(diagnostic.notes.len());
        for note in &diagnostic.notes {
            notes.push(crate::styled::escape_terminal_note(note));
        }
        let mut label_messages = Vec::with_capacity(diagnostic.labels.len());
        for label in &diagnostic.labels {
            label_messages.push(crate::styled::escape_terminal_field(&label.message));
        }
        let group = diagnostic_group(
            source_label.as_ref(),
            source,
            diagnostic,
            &label_messages,
            message.as_ref(),
            code.as_ref(),
            &notes,
            options,
            remaining,
            limited,
        )?;
        renderer
            .render_into(&[group], &mut output, remaining.get())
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
    limit: ByteLimit,
    limited: bool,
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
    let visible_styled = diagnostic
        .styled_notes
        .iter()
        .filter(|note| note.mode.visible_in(options.detail))
        .count();
    let mut group = Group::with_title(
        severity_level(diagnostic.severity)
            .primary_title(message)
            .id(code),
    );
    // The snippet, each plain note, and each visible styled note.
    group.reserve_elements(1 + notes.len() + visible_styled);
    group = group.element(snippet);

    for note in notes {
        group = group.element(Level::NOTE.message(note.as_ref()));
    }
    if limited {
        for note in &diagnostic.styled_notes {
            if note.mode.visible_in(options.detail) {
                let bound = crate::diagnostic_bound::styled_note_bound(note, options)
                    .ok_or(OutputError::Limit { limit })?;
                let note_limit = ByteLimit::new(bound.output_bytes.max(1))
                    .ok_or(OutputError::Limit { limit })?;
                let rendered = render_styled_note_with_limit(note, options, note_limit)
                    .map_err(|error| OutputError::from_render_io(error, limit))?;
                group = group.element(Level::NOTE.message(kept_styled_note(&rendered)));
            }
        }
    } else {
        let mut remaining = limit.get();
        for note in &diagnostic.styled_notes {
            if note.mode.visible_in(options.detail) {
                let note_limit =
                    ByteLimit::new(remaining).ok_or_else(|| OutputError::Limit { limit })?;
                let rendered = render_styled_note_with_limit(note, options, note_limit)
                    .map_err(|error| OutputError::from_render_io(error, limit))?;
                let kept = kept_styled_note(&rendered);
                remaining -= kept.len();
                group = group.element(Level::NOTE.message(kept));
            }
        }
    }
    Ok(group)
}

/// Keep one styled note at the normalized length.
///
/// The renderer string can have spare capacity. The stored note does not.
#[requires(true)]
#[ensures(ret.len() == crate::styled::normalize_terminal_breaks(rendered).len())]
fn kept_styled_note(rendered: &str) -> String {
    let normalized = crate::styled::normalize_terminal_breaks(rendered);
    let mut kept = String::with_capacity(normalized.len());
    kept.push_str(normalized.as_ref());
    kept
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

#[requires(!note.segments.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
fn render_styled_note_with_limit(
    note: &DiagnosticStyledNote,
    options: DiagnosticRenderOptions,
    limit: ByteLimit,
) -> std::io::Result<String> {
    let mut rendered = OutputBudget::new(limit).writer();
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
    let visible_text = visible_segment_text(role, text, color, rendered.remaining())?;
    let blank = visible_text.chars().all(char::is_whitespace);
    let escaped = crate::styled::escape_terminal_controls(visible_text.as_ref());
    let run_width = UnicodeWidthStr::width(escaped.as_ref());
    if text.chars().all(char::is_whitespace) {
        if *line_width == 0 || *line_width + run_width <= wrap_width {
            push_visible_run(
                rendered,
                line_width,
                line_text,
                role,
                escaped.as_ref(),
                color,
                run_width,
                blank,
            )?;
        } else {
            push_auto_break(rendered, line_width, line_text)?;
        }
        return Ok(());
    }
    if *line_width > 0
        && *line_width + run_width > wrap_width
        && !can_trail_previous_run(role, text)
    {
        push_auto_break(rendered, line_width, line_text)?;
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
    let extra = visible_text.len();
    if line_text.len().saturating_add(extra) > line_text.capacity() {
        line_text.reserve_exact(extra);
    }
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
#[ensures(ret.as_ref().is_ok_and(|text| !text.as_ref().is_empty()) || ret.is_err())]
fn visible_segment_text<'text>(
    role: DiagnosticTextRole,
    text: &'text str,
    color: bool,
    remaining: usize,
) -> std::io::Result<Cow<'text, str>> {
    match (color, role) {
        (false, DiagnosticTextRole::SpecificWord) => {
            let len = text.len().checked_add(2).ok_or_else(note_byte_limit)?;
            if len > remaining {
                return Err(note_byte_limit());
            }
            let mut owned = String::with_capacity(len);
            owned.push('{');
            owned.push_str(text);
            owned.push('}');
            Ok(Cow::Owned(owned))
        }
        (true, DiagnosticTextRole::WordCategory) => {
            let len = lowercase_byte_len(text);
            if len > remaining {
                return Err(note_byte_limit());
            }
            let mut owned = String::with_capacity(len);
            for character in text.chars().flat_map(char::to_lowercase) {
                owned.push(character);
            }
            debug_assert_eq!(owned.len(), len);
            Ok(Cow::Owned(owned))
        }
        _ => Ok(Cow::Borrowed(text)),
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
#[ensures(true)]
fn note_byte_limit() -> std::io::Error {
    std::io::Error::new(
        std::io::ErrorKind::FileTooLarge,
        "diagnostic byte limit reached",
    )
}

#[requires(true)]
#[ensures(true)]
fn lowercase_byte_len(text: &str) -> usize {
    text.chars()
        .flat_map(char::to_lowercase)
        .fold(0usize, |total, character| {
            total.saturating_add(character.len_utf8())
        })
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
        DiagnosticTextRole, DiagnosticTextSegment, source_span_from_byte_offsets,
    };
    use jbotci_source::SourceId;

    use super::*;

    #[requires(true)]
    #[ensures(!ret.labels.is_empty())]
    fn warning_diagnostic(source: &str) -> Diagnostic {
        let span =
            source_span_from_byte_offsets(Some(SourceId("<input>".to_owned())), source, 9, 14)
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
        let rendered = render_diagnostics(
            "<input>",
            source,
            &[warning_diagnostic(source)],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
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
        let rendered = render_diagnostics(
            "<input>",
            source,
            &[warning_diagnostic(source)],
            new!(DiagnosticRenderOptions {
                color: true,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
        )
        .expect("render diagnostic");

        assert!(rendered.contains("\x1b["));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ascii_decor_style_preserves_source_snippet() {
        let source = "mi kláma fi'oi broda";
        let rendered = render_diagnostics(
            "<input>",
            source,
            &[warning_diagnostic(source)],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::Ascii,
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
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
        let rendered = render_diagnostics(
            "<input>",
            "coi",
            &[],
            new!(DiagnosticRenderOptions {
                color: true,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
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

        let summary = render_diagnostics(
            "<input>",
            source,
            std::slice::from_ref(&diagnostic),
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
        )
        .expect("summary diagnostic");
        assert!(summary.contains("expected one of: {lo}"));
        assert!(!summary.contains("needs one of:"));

        let detailed = render_diagnostics(
            "<input>",
            source,
            &[diagnostic],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Detailed,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
        )
        .expect("detailed diagnostic");
        assert!(detailed.contains("needs one of:"));
        assert!(!detailed.contains("expected one of: {lo}"));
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

        let rendered = render_diagnostics(
            "<input>",
            source,
            &[diagnostic],
            new!(DiagnosticRenderOptions {
                color: true,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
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
    fn term_width_elides_long_single_line_source() {
        let source = "mi klama lo mutce mutce mutce mutce mutce mutce mutce mutce zdani";
        let start = source.find("zdani").expect("highlight word");
        let end = start + "zdani".len();
        let span =
            source_span_from_byte_offsets(Some(SourceId("<input>".to_owned())), source, start, end)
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
        let rendered = render_diagnostics(
            "<input>",
            source,
            &[diagnostic],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: 44,
            }),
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
        let span =
            source_span_from_byte_offsets(Some(SourceId("<input>".to_owned())), source, start, end)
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
        let rendered = render_diagnostics(
            "<input>",
            source,
            &[diagnostic],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::default(),
                terminal_width: DEFAULT_DIAGNOSTIC_TERMINAL_WIDTH,
            }),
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
        let labels = labels
            .iter()
            .map(|label| {
                let span = source_span_from_byte_offsets(
                    Some(SourceId("<input>".to_owned())),
                    source,
                    label.start,
                    label.end,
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
        render_diagnostics(
            "<input>",
            source,
            &[diagnostic],
            new!(DiagnosticRenderOptions {
                color: false,
                detail: DiagnosticDetailMode::Summary,
                glyphs: GlyphStyle::Unicode,
                terminal_width,
            }),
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
        let rendered = render_diagnostics("<input>", &source, &[], options).expect("empty");
        assert_eq!(rendered, "");
        let limited = render_diagnostics_with_limit(
            "<input>",
            &source,
            &[],
            options,
            ByteLimit::new(32).expect("positive limit"),
        )
        .expect("empty diagnostics do not read the source budget");
        assert_eq!(limited, "");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_source_longer_than_the_budget_is_refused_before_the_snippet() {
        // The charge is the renderer heap, not the source length.
        // One byte under the charge refuses. The charge itself renders.
        let source = "a".repeat(200);
        let diagnostic = primary_on_first_byte(&source);
        let options = plain_options();
        let charge = crate::diagnostic_bound::diagnostic_heap_charge(
            "<input>",
            &source,
            &diagnostic,
            options,
            0,
            0,
            0,
            usize::MAX,
        )
        .expect("charge");
        let refused = render_diagnostics_with_limit(
            "<input>",
            &source,
            &[diagnostic.clone()],
            options,
            ByteLimit::new(charge.total - 1).expect("positive limit"),
        );
        assert!(
            matches!(refused, Err(OutputError::Limit { .. })),
            "{refused:?}"
        );
        let rendered = render_diagnostics_with_limit(
            "<input>",
            &source,
            &[diagnostic],
            options,
            ByteLimit::new(charge.total).expect("positive limit"),
        )
        .expect("the charge fits");
        assert!(rendered.contains('a'), "{rendered}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn many_lines_are_refused_when_their_records_exceed_the_budget() {
        // Twenty line records exceed a budget that still holds the source text.
        let source = format!("a{}", "\n".repeat(20));
        let diagnostic = primary_on_first_byte(&source);
        let options = plain_options();
        let charge = crate::diagnostic_bound::diagnostic_heap_charge(
            "<input>",
            &source,
            &diagnostic,
            options,
            0,
            0,
            0,
            usize::MAX,
        )
        .expect("charge");
        assert!(charge.line_record_bytes > source.len(), "{charge:?}");
        let limited = render_diagnostics_with_limit(
            "<input>",
            &source,
            &[diagnostic],
            options,
            ByteLimit::new(charge.total - 1).expect("positive limit"),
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
            let rendered =
                render_diagnostics("<input>", source, &[primary_on_first_byte(source)], options)
                    .expect("local render");
            assert!(rendered.contains('a'), "{rendered}");
            assert!(!matches!(
                render_diagnostics_with_limit(
                    "<input>",
                    source,
                    &[primary_on_first_byte(source)],
                    options,
                    ByteLimit::new(usize::MAX).expect("positive limit"),
                ),
                Err(OutputError::Limit { .. })
            ));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_short_limit_stops_a_long_unannotated_source() {
        let mut source = String::from("mi klama\n");
        source.push_str(&" ".repeat(1_000_000));
        source.push('\u{85}');
        let span =
            source_span_from_byte_offsets(Some(SourceId("<input>".to_owned())), &source, 0, 2)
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
        let rendered = render_diagnostics("<input>", &source, &[diagnostic.clone()], options)
            .expect("local render of a long source");
        assert!(rendered.len() < 10_000, "{}", rendered.len());
        assert!(rendered.contains("mi klama"), "{rendered}");
        assert!(!rendered.contains('\u{85}'), "{rendered}");
        let limited = render_diagnostics_with_limit(
            "<input>",
            &source,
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
        let span = source_span_from_byte_offsets(
            Some(SourceId("<input>".to_owned())),
            source,
            0,
            source.len(),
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
        let rendered =
            render_diagnostics("bad\r\nFAKE.loj", source, &[diagnostic], plain_options())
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
                "a\u{1b}b\u{9f}".to_owned(),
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
            assert!(rendered.contains("a\\u{1b}b\\u{9f}"), "{rendered:?}");
            assert!(!rendered.contains('\u{9f}'), "{rendered:?}");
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
        let span =
            source_span_from_byte_offsets(Some(SourceId("<input>".to_owned())), source, 0, end)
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
