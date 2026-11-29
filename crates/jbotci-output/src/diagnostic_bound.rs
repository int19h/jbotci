//! Upper bound on the heap one server diagnostic allocates before the layout limit.

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
use std::borrow::Cow;
use std::mem::size_of;
use std::ops::Range;

use annotate_snippets::renderer::{SnippetHeapInput, diagnostic_snippet_heap};
use jbotci_diagnostics::{Diagnostic, DiagnosticTextRole};
use owo_colors::OwoColorize;

use crate::diagnostics::DiagnosticRenderOptions;
use crate::styled;

/// Heap charge for one diagnostic, including earlier diagnostics' output buffer.
#[invariant(
    [
        *normalized_line_bytes,
        *code_window_bytes,
        *line_record_bytes,
        *annotation_bytes,
        *label_draw_bytes,
        *field_escape_bytes,
        *note_escape_bytes,
        *styled_note_bytes,
        *output_reserve_bytes,
        *other_bytes,
    ]
    .into_iter()
    .try_fold(0usize, usize::checked_add)
        == Some(*total)
)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct DiagnosticHeapCharge {
    pub normalized_line_bytes: usize,
    pub code_window_bytes: usize,
    pub line_record_bytes: usize,
    pub annotation_bytes: usize,
    pub label_draw_bytes: usize,
    pub field_escape_bytes: usize,
    pub note_escape_bytes: usize,
    pub styled_note_bytes: usize,
    pub output_reserve_bytes: usize,
    pub other_bytes: usize,
    pub output_text_bytes: usize,
    pub total: usize,
}

#[cfg(test)]
impl DiagnosticHeapCharge {
    /// Every term in [`Self::total`]. A zero term is absent for this input.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn terms(self) -> [usize; 10] {
        [
            self.normalized_line_bytes,
            self.code_window_bytes,
            self.line_record_bytes,
            self.annotation_bytes,
            self.label_draw_bytes,
            self.field_escape_bytes,
            self.note_escape_bytes,
            self.styled_note_bytes,
            self.output_reserve_bytes,
            self.other_bytes,
        ]
    }
}

/// Width-independent upper bound on one styled note's rendered output and live scratch.
#[invariant(*output_bytes >= *newlines && *max_indent >= 2)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct StyledNoteBound {
    pub output_bytes: usize,
    pub newlines: usize,
    pub max_indent: usize,
    pub max_run_visible: usize,
    pub max_run_escaped: usize,
}

/// Bound one diagnostic.
///
/// `output_written` and `output_cap` are the length and live heap capacity of the
/// shared output writer before this diagnostic renders.
/// `escaped_label_live` is the live heap bytes of the cached escaped `source_label`
/// (zero before the first diagnostic escapes it).
/// `limit` is the original byte budget.
/// `None` means the charge overflows, or the live heap plus preflight scratch alone
/// exceeds `limit`.
#[allow(clippy::too_many_arguments)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn diagnostic_heap_charge(
    source_label: &str,
    source: &str,
    diagnostic: &Diagnostic,
    options: DiagnosticRenderOptions,
    output_written: usize,
    output_cap: usize,
    escaped_label_live: usize,
    limit: usize,
) -> Option<DiagnosticHeapCharge> {
    let outer_budget_overhead = crate::budget::budget_heap_overhead();
    let already_live = outer_budget_overhead
        .checked_add(output_cap)?
        .checked_add(escaped_label_live)?;
    if limit == 0 || options.terminal_width == 0 || already_live > limit {
        return None;
    }
    let label_count = diagnostic.labels.len();
    let plain_count = diagnostic.notes.len();
    let styled_count = diagnostic
        .styled_notes
        .iter()
        .filter(|note| note.mode.visible_in(options.detail))
        .count();
    let note_count = plain_count.checked_add(styled_count)?;
    // These four vectors are the only heap this function builds.
    // Span ranges, label lengths, note lengths, and note newline counts.
    let prep = label_count
        .checked_mul(size_of::<Range<usize>>())?
        .checked_add(label_count.checked_mul(size_of::<usize>())?)?
        .checked_add(note_count.checked_mul(size_of::<usize>())?)?
        .checked_add(note_count.checked_mul(size_of::<usize>())?)?;
    if already_live.checked_add(prep)? > limit {
        return None;
    }

    let mut spans = Vec::with_capacity(label_count);
    let mut label_lengths = Vec::with_capacity(label_count);
    let mut label_escape = 0usize;
    for label in &diagnostic.labels {
        spans.push(label.span.byte_start..label.span.byte_end);
        label_lengths.push(styled::field_kept_len(&label.message));
        label_escape = label_escape.checked_add(styled::field_escape_owned_len(&label.message))?;
    }
    let mut note_bytes = Vec::with_capacity(note_count);
    let mut note_newlines = Vec::with_capacity(note_count);
    let mut note_escape = 0usize;
    for note in &diagnostic.notes {
        let alloc = styled::note_escape_alloc(note);
        note_bytes.push(alloc.kept_len);
        note_newlines.push(alloc.newlines);
        note_escape = note_escape
            .checked_add(alloc.normalized)?
            .checked_add(alloc.escaped)?;
    }
    let mut kept_styled = 0usize;
    let mut max_styled_transient = 0usize;
    for note in &diagnostic.styled_notes {
        if note.mode.visible_in(options.detail) {
            let bound = styled_note_bound(note, options)?;
            let note_limit = bound.output_bytes.max(1);
            note_bytes.push(bound.output_bytes);
            note_newlines.push(bound.newlines);
            kept_styled = kept_styled.checked_add(bound.output_bytes)?;
            // While note `k` renders, `kept[0..k]` stay live in `group`, alongside:
            // - `render_styled_note_with_limit`: `Arc<BudgetState>` + `rendered` (`note_limit`)
            //   + `line_text` (`note_limit`) + `continuation_indent` (`max_indent`)
            //   + `visible_text` (`max_run_visible`) + `escaped` (`max_run_escaped`).
            // - `kept_styled_note`: `rendered` (`note_limit`) + `normalized` (`note_limit`)
            //   (while `kept[k]` is already accounted for in `kept_styled`).
            let transient = outer_budget_overhead
                .checked_add(note_limit.checked_mul(2)?)?
                .checked_add(bound.max_indent)?
                .checked_add(bound.max_run_visible)?
                .checked_add(bound.max_run_escaped)?;
            max_styled_transient = max_styled_transient.max(transient);
        }
    }
    let styled_bytes = kept_styled.checked_add(max_styled_transient)?;

    let (title_normalized, title_cells) = styled::normalized_field_charge(&diagnostic.message);
    // Plain-note escapes are `note_escape`. Field escapes are the other copies.
    // The `Cow` vectors are the label messages and the plain notes.
    let cow_count = label_count.checked_add(plain_count)?;
    let field_escape = label_escape
        .checked_add(styled::field_escape_owned_len(source_label))?
        .checked_add(styled::field_escape_owned_len(&diagnostic.message))?
        .checked_add(styled::field_escape_owned_len(&diagnostic.code))?
        .checked_add(cow_count.checked_mul(size_of::<Cow<'_, str>>())?)?;

    let preflight_room = limit.checked_sub(already_live)?.checked_sub(prep)?;
    let snippet = diagnostic_snippet_heap(
        &SnippetHeapInput {
            source,
            line_start: 1,
            spans: &spans,
            label_bytes: &label_lengths,
            title_normalized_bytes: title_normalized,
            title_cell_bytes: title_cells,
            code_bytes: styled::field_kept_len(&diagnostic.code),
            code_width: styled::field_kept_width(&diagnostic.code),
            path_bytes: styled::field_kept_len(source_label),
            note_bytes: &note_bytes,
            note_newlines: &note_newlines,
            color: options.color,
        },
        preflight_room,
    )?;
    let output_text = snippet.output_text_bytes;
    let output_reserve = output_cap.max(output_written.checked_add(output_text)?.checked_mul(2)?);
    let line_record = snippet
        .source_map_bytes
        .checked_add(snippet.annotated_line_bytes)?;
    let annotation = snippet
        .line_annotation_bytes
        .checked_add(snippet.marker_clone_bytes)?
        .checked_add(snippet.annotation_vec_bytes)?
        .checked_add(snippet.draw_clone_bytes)?
        .checked_add(snippet.draw_scratch_bytes)?
        .checked_add(snippet.multiline_scratch_bytes)?;
    let named_renderer = line_record
        .checked_add(annotation)?
        .checked_add(snippet.label_draw_bytes)?
        .checked_add(snippet.normalized_line_bytes)?
        .checked_add(snippet.code_window_bytes)?;
    let renderer = snippet.renderer_heap()?;
    let other = renderer
        .checked_add(prep)?
        .checked_add(outer_budget_overhead)?
        .checked_sub(named_renderer)?;
    let total = renderer
        .checked_add(prep)?
        .checked_add(outer_budget_overhead)?
        .checked_add(field_escape)?
        .checked_add(note_escape)?
        .checked_add(styled_bytes)?
        .checked_add(output_reserve)?;
    Some(new!(DiagnosticHeapCharge {
        normalized_line_bytes: snippet.normalized_line_bytes,
        code_window_bytes: snippet.code_window_bytes,
        line_record_bytes: line_record,
        annotation_bytes: annotation,
        label_draw_bytes: snippet.label_draw_bytes,
        field_escape_bytes: field_escape,
        note_escape_bytes: note_escape,
        styled_note_bytes: styled_bytes,
        output_reserve_bytes: output_reserve,
        other_bytes: other,
        output_text_bytes: output_text,
        total,
    }))
}

/// Width-independent upper bound on `render_styled_note_with_limit`.
///
/// Counts exact run lengths and charges the worst case where every run after the
/// first on each hard line triggers an automatic wrap with the maximum possible
/// continuation indent (`leading_spaces + 2`). Avoiding `unicode_width` makes the
/// bound immune to grapheme-width vs per-character-width discrepancies.
#[requires(true)]
#[ensures(true)]
pub(crate) fn styled_note_bound(
    note: &jbotci_diagnostics::DiagnosticStyledNote,
    options: DiagnosticRenderOptions,
) -> Option<StyledNoteBound> {
    if options.terminal_width == 0 {
        return None;
    }
    let mut output_bytes = 0usize;
    let mut newlines = 0usize;
    let mut max_indent = 2usize;
    let mut max_run_visible = 0usize;
    let mut max_run_escaped = 0usize;

    let mut line_runs = 0usize;
    let mut line_runs_bytes = 0usize;
    let mut leading_spaces = 0usize;
    let mut in_leading_spaces = true;

    for segment in &note.segments {
        let text = segment.text.as_str();
        let mut start = 0usize;
        let mut index = 0usize;
        let mut whitespace: Option<bool> = None;
        while index < text.len() {
            let character = text[index..].chars().next()?;
            let character_len = character.len_utf8();
            if character == '\n' || character == '\r' {
                let (content_end, consumed, ending) =
                    if character == '\r' && text.as_bytes().get(index + 1) == Some(&b'\n') {
                        (index, 2, 2usize)
                    } else {
                        (index, 1, 1usize)
                    };
                if start != content_end {
                    let run = measure_styled_run(
                        segment.role,
                        &text[start..content_end],
                        options.color,
                        &mut leading_spaces,
                        &mut in_leading_spaces,
                    )?;
                    line_runs = line_runs.checked_add(1)?;
                    line_runs_bytes = line_runs_bytes.checked_add(run.output_bytes)?;
                    max_run_visible = max_run_visible.max(run.visible_alloc);
                    max_run_escaped = max_run_escaped.max(run.escaped_alloc);
                }
                let indent = leading_spaces.checked_add(2)?;
                let auto_breaks = line_runs.saturating_sub(1);
                let wrap_bytes = auto_breaks.checked_mul(indent.checked_add(1)?)?;
                output_bytes = output_bytes
                    .checked_add(line_runs_bytes)?
                    .checked_add(wrap_bytes)?
                    .checked_add(ending)?;
                newlines = newlines.checked_add(auto_breaks)?.checked_add(1)?;
                max_indent = max_indent.max(indent);

                line_runs = 0;
                line_runs_bytes = 0;
                leading_spaces = 0;
                in_leading_spaces = true;

                index += consumed;
                start = index;
                whitespace = None;
                continue;
            }
            let next_whitespace = character.is_whitespace();
            if whitespace.is_some_and(|old| old != next_whitespace) {
                let run = measure_styled_run(
                    segment.role,
                    &text[start..index],
                    options.color,
                    &mut leading_spaces,
                    &mut in_leading_spaces,
                )?;
                line_runs = line_runs.checked_add(1)?;
                line_runs_bytes = line_runs_bytes.checked_add(run.output_bytes)?;
                max_run_visible = max_run_visible.max(run.visible_alloc);
                max_run_escaped = max_run_escaped.max(run.escaped_alloc);
                start = index;
            }
            whitespace = Some(next_whitespace);
            index += character_len;
        }
        if start != text.len() {
            let run = measure_styled_run(
                segment.role,
                &text[start..],
                options.color,
                &mut leading_spaces,
                &mut in_leading_spaces,
            )?;
            line_runs = line_runs.checked_add(1)?;
            line_runs_bytes = line_runs_bytes.checked_add(run.output_bytes)?;
            max_run_visible = max_run_visible.max(run.visible_alloc);
            max_run_escaped = max_run_escaped.max(run.escaped_alloc);
        }
    }

    let indent = leading_spaces.checked_add(2)?;
    let auto_breaks = line_runs.saturating_sub(1);
    let wrap_bytes = auto_breaks.checked_mul(indent.checked_add(1)?)?;
    output_bytes = output_bytes
        .checked_add(line_runs_bytes)?
        .checked_add(wrap_bytes)?;
    newlines = newlines.checked_add(auto_breaks)?;
    max_indent = max_indent.max(indent);

    Some(new!(StyledNoteBound {
        output_bytes,
        newlines,
        max_indent,
        max_run_visible,
        max_run_escaped,
    }))
}

#[invariant(*output_bytes >= *escaped_alloc)]
struct StyledRunMeasure {
    output_bytes: usize,
    visible_alloc: usize,
    escaped_alloc: usize,
}

#[requires(true)]
#[ensures(true)]
fn measure_styled_run(
    role: DiagnosticTextRole,
    text: &str,
    color: bool,
    leading_spaces: &mut usize,
    in_leading_spaces: &mut bool,
) -> Option<StyledRunMeasure> {
    let mut visible_bytes = 0usize;
    let mut escaped_bytes = 0usize;
    let mut any_control = false;
    let mut failed = false;

    let mut feed = |character: char| {
        if failed {
            return;
        }
        match visible_bytes.checked_add(character.len_utf8()) {
            Some(next) => visible_bytes = next,
            None => {
                failed = true;
                return;
            }
        }
        if styled::is_raw_terminal_control(character) {
            any_control = true;
            *in_leading_spaces = false;
            let mut buf = [0u8; 6];
            let len = styled::control_escape_bytes(character, &mut buf);
            match escaped_bytes.checked_add(len) {
                Some(next) => escaped_bytes = next,
                None => failed = true,
            }
        } else {
            if *in_leading_spaces {
                if character == ' ' {
                    match leading_spaces.checked_add(1) {
                        Some(next) => *leading_spaces = next,
                        None => {
                            failed = true;
                            return;
                        }
                    }
                } else {
                    *in_leading_spaces = false;
                }
            }
            match escaped_bytes.checked_add(character.len_utf8()) {
                Some(next) => escaped_bytes = next,
                None => failed = true,
            }
        }
    };

    let visible_allocates = match (color, role) {
        (false, DiagnosticTextRole::SpecificWord) => {
            feed('{');
            for character in text.chars() {
                feed(character);
            }
            feed('}');
            true
        }
        (true, DiagnosticTextRole::WordCategory) => {
            for character in text.chars().flat_map(char::to_lowercase) {
                feed(character);
            }
            true
        }
        _ => {
            for character in text.chars() {
                feed(character);
            }
            false
        }
    };
    if failed {
        return None;
    }

    let color_extra = if color { color_frame_bytes(role) } else { 0 };
    let output_bytes = escaped_bytes.checked_add(color_extra)?;
    let visible_alloc = if visible_allocates { visible_bytes } else { 0 };
    let escaped_alloc = if any_control { escaped_bytes } else { 0 };
    Some(new!(StyledRunMeasure {
        output_bytes,
        visible_alloc,
        escaped_alloc,
    }))
}

#[requires(true)]
#[ensures(true)]
fn color_frame_bytes(role: DiagnosticTextRole) -> usize {
    use std::fmt::Write as _;
    #[invariant(true)]
    struct Count(usize);
    impl std::fmt::Write for Count {
        #[requires(true)]
        #[ensures(true)]
        fn write_str(&mut self, text: &str) -> std::fmt::Result {
            self.0 = self.0.saturating_add(text.len());
            Ok(())
        }
    }
    let sample = "x";
    let mut count = Count(0);
    let wrote = match role {
        DiagnosticTextRole::Construct => write!(count, "{}", sample.bright_white()),
        DiagnosticTextRole::SpecificWord => write!(count, "{}", sample.bright_cyan().italic()),
        DiagnosticTextRole::Selmaho => write!(count, "{}", sample.bright_cyan()),
        DiagnosticTextRole::WordCategory => write!(count, "{}", sample.bright_green()),
        DiagnosticTextRole::Keyword => write!(count, "{}", sample.truecolor(170, 170, 170)),
        DiagnosticTextRole::Punctuation => write!(count, "{}", sample.bright_black()),
        DiagnosticTextRole::Plain => return 0,
    };
    wrote.expect("color frame");
    count.0.saturating_sub(sample.len())
}

#[cfg(test)]
mod tests {
    use std::alloc::{GlobalAlloc, Layout, System};
    use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};

    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, new, requires};
    use jbotci_diagnostics::{
        Diagnostic, DiagnosticLabel, DiagnosticNoteMode, DiagnosticPhase, DiagnosticSeverity,
        DiagnosticStyledNote, DiagnosticTextRole, DiagnosticTextSegment,
        source_span_from_byte_offsets,
    };
    use jbotci_source::SourceId;

    use super::diagnostic_heap_charge;
    use crate::budget::ByteLimit;
    use crate::diagnostics::{DiagnosticRenderOptions, render_diagnostics_with_limit};
    use crate::{GlyphStyle, OutputError};

    #[invariant(true)]
    struct AllocProbe;

    static ARMED: AtomicBool = AtomicBool::new(false);
    static OUTSTANDING: AtomicUsize = AtomicUsize::new(0);
    static PEAK: AtomicUsize = AtomicUsize::new(0);
    static BASE: AtomicUsize = AtomicUsize::new(0);

    #[global_allocator]
    static ALLOC_PROBE: AllocProbe = AllocProbe;

    unsafe impl GlobalAlloc for AllocProbe {
        #[requires(true)]
        #[ensures(true)]
        unsafe fn alloc(&self, layout: Layout) -> *mut u8 {
            let ptr = unsafe { System.alloc(layout) };
            if !ptr.is_null() {
                record_alloc(layout.size());
            }
            ptr
        }

        #[requires(true)]
        #[ensures(true)]
        unsafe fn alloc_zeroed(&self, layout: Layout) -> *mut u8 {
            let ptr = unsafe { System.alloc_zeroed(layout) };
            if !ptr.is_null() {
                record_alloc(layout.size());
            }
            ptr
        }

        #[requires(true)]
        #[ensures(true)]
        unsafe fn dealloc(&self, ptr: *mut u8, layout: Layout) {
            unsafe { System.dealloc(ptr, layout) };
            record_free(layout.size());
        }

        #[requires(true)]
        #[ensures(true)]
        unsafe fn realloc(&self, ptr: *mut u8, layout: Layout, new_size: usize) -> *mut u8 {
            let new_ptr = unsafe { System.realloc(ptr, layout, new_size) };
            if !new_ptr.is_null() {
                record_free(layout.size());
                record_alloc(new_size);
            }
            new_ptr
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn record_alloc(size: usize) {
        let now = OUTSTANDING.fetch_add(size, Ordering::Relaxed) + size;
        if ARMED.load(Ordering::Relaxed) {
            let mut peak = PEAK.load(Ordering::Relaxed);
            while now > peak {
                match PEAK.compare_exchange_weak(peak, now, Ordering::Relaxed, Ordering::Relaxed) {
                    Ok(_) => break,
                    Err(seen) => peak = seen,
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn record_free(size: usize) {
        let _ = OUTSTANDING.try_update(Ordering::Relaxed, Ordering::Relaxed, |current| {
            Some(current.saturating_sub(size))
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn arm() {
        let now = OUTSTANDING.load(Ordering::Relaxed);
        BASE.store(now, Ordering::Relaxed);
        PEAK.store(now, Ordering::Relaxed);
        ARMED.store(true, Ordering::Release);
    }

    #[requires(true)]
    #[ensures(true)]
    fn disarm() -> usize {
        ARMED.store(false, Ordering::Release);
        PEAK.load(Ordering::Relaxed)
            .saturating_sub(BASE.load(Ordering::Relaxed))
    }

    #[requires(true)]
    #[ensures(ret.terminal_width > 0)]
    fn options(color: bool) -> DiagnosticRenderOptions {
        new!(DiagnosticRenderOptions {
            color,
            detail: jbotci_diagnostics::DiagnosticDetailMode::Summary,
            glyphs: GlyphStyle::Ascii,
            terminal_width: 80,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn label_at(
        source: &str,
        start: usize,
        end: usize,
        message: &str,
        primary: bool,
    ) -> DiagnosticLabel {
        let span =
            source_span_from_byte_offsets(Some(SourceId("<input>".to_owned())), source, start, end)
                .expect("span");
        DiagnosticLabel::new(span, message.to_owned(), primary)
    }

    #[requires(true)]
    #[ensures(true)]
    fn one_label(source: &str, start: usize, end: usize, label: &str) -> Diagnostic {
        Diagnostic::new(
            DiagnosticSeverity::Error,
            DiagnosticPhase::Syntax,
            "syntax.sample".to_owned(),
            "sample".to_owned(),
            vec![label_at(source, start, end, label, true)],
            Vec::new(),
            None,
        )
    }

    /// Run the body in a process that has no other test threads.
    ///
    /// The counter is process-wide. A parallel test would add its own bytes.
    #[requires(true)]
    #[ensures(true)]
    fn enter_probe() -> bool {
        if std::env::var_os("JBOTCI_ALLOC_PROBE").is_some() {
            return true;
        }
        let exe = std::env::current_exe().expect("test executable");
        let output = std::process::Command::new(exe)
            .env("JBOTCI_ALLOC_PROBE", "1")
            .arg("--test-threads=1")
            .arg("--exact")
            .arg("diagnostic_bound::tests::server_preflight_stays_inside_its_charge")
            .output()
            .expect("probe process");
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success() && stdout.contains("server_preflight_stays_inside_its_charge"),
            "probe exited {:?}\n{stdout}\n{stderr}",
            output.status
        );
        false
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_terms_cover(charge: &super::DiagnosticHeapCharge) {
        let summed = charge
            .terms()
            .into_iter()
            .try_fold(0usize, |sum, term| sum.checked_add(term));
        assert_eq!(summed, Some(charge.total), "{charge:?}");
    }

    #[requires(true)]
    #[ensures(true)]
    fn render_peak(
        source: &str,
        diagnostics: &[Diagnostic],
        color: bool,
        budget: usize,
    ) -> (Result<String, OutputError>, usize) {
        arm();
        let rendered = render_diagnostics_with_limit(
            "<input>",
            source,
            diagnostics,
            options(color),
            ByteLimit::new(budget).expect("positive budget"),
        );
        let peak = disarm();
        (rendered, peak)
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_budget_holds(
        source: &str,
        diagnostic: &Diagnostic,
        color: bool,
    ) -> super::DiagnosticHeapCharge {
        let charge = diagnostic_heap_charge(
            "<input>",
            source,
            diagnostic,
            options(color),
            0,
            0,
            0,
            usize::MAX,
        )
        .expect("charge");
        assert_terms_cover(&charge);
        assert!(charge.total > 1, "{charge:?}");
        let (rendered, peak) = render_peak(
            source,
            std::slice::from_ref(diagnostic),
            color,
            charge.total,
        );
        assert!(
            rendered.is_ok(),
            "render failed at {} peak {peak}: {rendered:?}",
            charge.total
        );
        assert!(
            peak <= charge.total,
            "peak {peak} exceeds {} for {charge:?}",
            charge.total
        );
        for term in charge.terms() {
            if term == 0 || charge.total <= term {
                continue;
            }
            let tight = charge.total - term;
            let (refused, refused_peak) =
                render_peak(source, std::slice::from_ref(diagnostic), color, tight);
            assert!(
                matches!(refused, Err(OutputError::Limit { .. })),
                "term {term} still rendered at {tight}: {refused:?} charge {charge:?}"
            );
            assert!(
                refused_peak <= tight,
                "refusal peak {refused_peak} exceeds {tight} after removing {term} from {charge:?}"
            );
        }
        charge
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn server_preflight_stays_inside_its_charge() {
        if !enter_probe() {
            return;
        }

        // 1. Tabs (4x growth from OUTPUT_REPLACEMENTS).
        let tabs = "\t".repeat(2_000);
        let tab_charge = assert_budget_holds(&tabs, &one_label(&tabs, 0, 1, "here"), false);
        let expanded: usize = tabs
            .chars()
            .map(annotate_snippets::renderer::normalized_char_len)
            .sum();
        assert!(
            tab_charge.normalized_line_bytes >= expanded,
            "{tab_charge:?}"
        );
        assert!(expanded > tabs.len());
        assert!(expanded <= tabs.len() * annotate_snippets::renderer::output_replacement_growth());

        // 2. C0 controls (3x growth: 1-byte C0 -> 3-byte control picture).
        let controls = "\u{1}".repeat(400);
        let control_charge =
            assert_budget_holds(&controls, &one_label(&controls, 0, 1, "here"), false);
        let control_expanded: usize = controls
            .chars()
            .map(annotate_snippets::renderer::normalized_char_len)
            .sum();
        assert!(control_charge.normalized_line_bytes >= control_expanded);
        assert!(control_expanded > controls.len());

        // 3. C1 controls (not replaced by upstream OUTPUT_REPLACEMENTS; borrowed without normalizing).
        let c1 = "\u{80}".repeat(400);
        let c1_charge = assert_budget_holds(&c1, &one_label(&c1, 0, 2, "here"), false);
        let c1_expanded: usize = c1
            .chars()
            .map(annotate_snippets::renderer::normalized_char_len)
            .sum();
        assert_eq!(c1_expanded, c1.len());
        assert_eq!(c1_charge.normalized_line_bytes, 0);

        // 4. Zero-width combining marks (0 display width, 1 StyledChar per mark).
        let combining = format!("a{}", "\u{0301}".repeat(2_000));
        assert_budget_holds(&combining, &one_label(&combining, 0, 1, "mark"), false);

        // 5. Many short lines.
        let short_lines = "a\n".repeat(1_500);
        let short_charge =
            assert_budget_holds(&short_lines, &one_label(&short_lines, 0, 1, "here"), false);
        assert!(
            short_charge.line_record_bytes > short_lines.len(),
            "{short_charge:?}"
        );

        // 6. Many empty lines with one annotation.
        let empty_lines = "\n".repeat(1_500);
        let empty_charge =
            assert_budget_holds(&empty_lines, &one_label(&empty_lines, 0, 1, "here"), false);
        assert!(empty_charge.line_record_bytes > 1_000, "{empty_charge:?}");
        assert!(empty_charge.annotation_bytes > 0);

        // 7. Many annotations on one line in unsorted order (triggers driftsort scratch).
        let wide = "a".repeat(120);
        let mut labels = Vec::new();
        for index in 0..100usize {
            let col = (index * 37) % 100;
            labels.push(label_at(&wide, col, col + 1, "x", index == 0));
        }
        let many = Diagnostic::new(
            DiagnosticSeverity::Error,
            DiagnosticPhase::Syntax,
            "syntax.sample".to_owned(),
            "sample".to_owned(),
            labels,
            Vec::new(),
            None,
        );
        let many_charge = assert_budget_holds(&wide, &many, false);
        let one_charge = assert_budget_holds(&wide, &one_label(&wide, 0, 1, "x"), false);
        assert!(many_charge.annotation_bytes > one_charge.annotation_bytes * 20);

        // 8. Many unsorted overlapping multiline annotations (triggers multiline sort_by_key).
        let multi_src = "abc\n".repeat(45);
        let mut multi_labels = Vec::new();
        for index in 0..35usize {
            let line = (index * 13) % 35;
            let start = line * 4;
            let end = (line + 6) * 4 + 2;
            multi_labels.push(label_at(&multi_src, start, end, "ml", index == 0));
        }
        let many_multi = Diagnostic::new(
            DiagnosticSeverity::Error,
            DiagnosticPhase::Syntax,
            "syntax.multi".to_owned(),
            "multi".to_owned(),
            multi_labels,
            Vec::new(),
            None,
        );
        assert_budget_holds(&multi_src, &many_multi, false);

        // 9. Long label.
        let word = "mi";
        let long_label = "x".repeat(2_000);
        let long_charge = assert_budget_holds(word, &one_label(word, 0, 2, &long_label), false);
        let short_label = assert_budget_holds(word, &one_label(word, 0, 2, "x"), false);
        assert!(long_charge.label_draw_bytes > short_label.label_draw_bytes);

        // 10. Tabbed diagnostic code (4x expansion in render_title padding).
        let tabbed_code = Diagnostic::new(
            DiagnosticSeverity::Error,
            DiagnosticPhase::Syntax,
            "\t".repeat(500),
            "sample".to_owned(),
            vec![label_at(word, 0, 2, "here", true)],
            Vec::new(),
            None,
        );
        assert_budget_holds(word, &tabbed_code, false);

        // 11. Mixed fields, plain notes, and styled notes (including emoji variation selectors
        // and leading-space bullet indents) in both plain and color modes.
        let mixed = format!("{}mi", "\t".repeat(8));
        let mixed_end = mixed.len();
        let mixed_diagnostic = Diagnostic::new(
            DiagnosticSeverity::Error,
            DiagnosticPhase::Syntax,
            "code\nX".to_owned(),
            "msg\nY".to_owned(),
            vec![label_at(
                &mixed,
                mixed_end - 2,
                mixed_end,
                &format!("lab\u{1}{}", "y".repeat(40)),
                true,
            )],
            vec!["note\rline".to_owned()],
            None,
        )
        .with_styled_notes(vec![
            DiagnosticStyledNote::new(
                DiagnosticNoteMode::Summary,
                vec![
                    DiagnosticTextSegment::new(
                        DiagnosticTextRole::Plain,
                        "    - wide part ".to_owned(),
                    ),
                    DiagnosticTextSegment::new(
                        DiagnosticTextRole::SpecificWord,
                        "\u{2764}\u{fe0f} ".repeat(20),
                    ),
                    DiagnosticTextSegment::new(
                        DiagnosticTextRole::WordCategory,
                        "SELMAHO\u{1}".to_owned(),
                    ),
                ],
            ),
            DiagnosticStyledNote::new(
                DiagnosticNoteMode::Summary,
                vec![DiagnosticTextSegment::new(
                    DiagnosticTextRole::Plain,
                    "a".to_owned(),
                )],
            ),
        ]);
        for color in [false, true] {
            let mixed_charge = assert_budget_holds(&mixed, &mixed_diagnostic, color);
            for term in mixed_charge.terms() {
                assert!(term > 0, "color {color} missing term in {mixed_charge:?}");
            }
        }

        // 12. Multiple diagnostics on one source: verify acceptance and refusal peak.
        let source = "mi klama";
        let diagnostic = one_label(source, 0, 2, "here");
        let first = diagnostic_heap_charge(
            "<input>",
            source,
            &diagnostic,
            options(false),
            0,
            0,
            0,
            usize::MAX,
        )
        .expect("first charge");
        let first_rendered = render_diagnostics_with_limit(
            "<input>",
            source,
            std::slice::from_ref(&diagnostic),
            options(false),
            ByteLimit::new(first.total).expect("first budget"),
        )
        .expect("first renders");
        let second = diagnostic_heap_charge(
            "<input>",
            source,
            &diagnostic,
            options(false),
            first_rendered.len(),
            first_rendered.capacity(),
            0,
            usize::MAX,
        )
        .expect("second charge");
        assert!(second.total > first.total, "{first:?} {second:?}");
        let pair = [diagnostic.clone(), diagnostic];
        let (alone, _) = render_peak(source, &pair[..1], false, second.total - 1);
        assert!(alone.is_ok(), "{alone:?}");
        let (refused, refused_peak) = render_peak(source, &pair, false, second.total - 1);
        assert!(
            matches!(refused, Err(OutputError::Limit { .. })),
            "{refused:?}"
        );
        assert!(refused_peak <= second.total - 1, "{refused_peak}");
        let (both, both_peak) = render_peak(source, &pair, false, second.total);
        assert!(both.is_ok(), "{both:?}");
        assert!(both_peak <= second.total, "{both_peak} {}", second.total);
    }
}
