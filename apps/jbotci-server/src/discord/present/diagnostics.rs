//! Compact Discord rendering of shared diagnostics.
//!
//! Each diagnostic shows its severity, code and message, the source line its
//! primary label points at with a caret underline in a code block, and its
//! notes. What the message shows is bounded so critical diagnostics always fit
//! the reserved budget, and the complete text is carried alongside it: the
//! assembler attaches that whole text whenever the shown form is an excerpt,
//! so nothing a diagnostic said is lost.

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
use jbotci_diagnostics::{Diagnostic, DiagnosticSeverity};

use super::markdown::{
    code_block_in_scope, escape_in_scope, inline_code_in_scope, join_lines_in_scope,
    subtext_in_scope, truncate_units_in_scope,
};
#[cfg(test)]
use crate::discord::request::utf16_len;
use jbotci_output::budget::{TextBuffer, TextScope};
use jbotci_source::{ByteOffset, IndexedSource, LineConvention, Utf16Offset, validate_byte_offset};
use jbotci_source::{WindowPlan, window};
use std::{borrow::Cow, ops::Range};

/// Diagnostics shown in full before the rest is summarized.
pub(crate) const MAX_DETAILED_DIAGNOSTICS: usize = 4;
/// Longest source excerpt line in a caret block.
const MAX_EXCERPT_UNITS: usize = 96;
/// Longest single diagnostic message or note.
const MAX_MESSAGE_UNITS: usize = 300;
/// Notes shown per diagnostic.
const MAX_SHOWN_NOTES: usize = 3;

#[requires(true)]
#[ensures(!ret.is_empty())]
fn severity_label(severity: DiagnosticSeverity) -> &'static str {
    match severity {
        DiagnosticSeverity::Error => "error",
        DiagnosticSeverity::Warning => "warning",
        DiagnosticSeverity::Advice => "advice",
    }
}

/// Diagnostics as the message shows them and as they read in full.
#[invariant(!shown.is_empty() && !complete.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RenderedDiagnostics {
    /// Discord Markdown, bounded to the message's reserved share.
    pub(crate) shown: String,
    /// Every diagnostic in full, as plain text for the attached result.
    pub(crate) complete: String,
    /// Whether `shown` leaves anything out of `complete`.
    pub(crate) is_excerpt: bool,
}

/// Render `diagnostics` against `source`. Returns `None` when there are none.
#[requires(true)]
#[ensures(text_scope.is_exceeded() || (ret.is_some() == !diagnostics.is_empty()))]
pub(crate) fn render_diagnostics_in_scope(
    indexed_source: &IndexedSource<'_>,
    diagnostics: &[Diagnostic],
    text_scope: &jbotci_output::budget::TextScope,
) -> Option<RenderedDiagnostics> {
    if diagnostics.is_empty() {
        return None;
    }
    let mut lines = Vec::new();
    let mut is_excerpt = false;
    for diagnostic in diagnostics.iter().take(MAX_DETAILED_DIAGNOSTICS) {
        let (rendered, cut) = render_one_in_scope(indexed_source, diagnostic, text_scope);
        is_excerpt |= cut;
        lines.push(rendered);
    }
    let remaining = diagnostics.len().saturating_sub(MAX_DETAILED_DIAGNOSTICS);
    if remaining > 0 {
        is_excerpt = true;
        let errors = diagnostics
            .iter()
            .skip(MAX_DETAILED_DIAGNOSTICS)
            .filter(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
            .count();
        lines.push(subtext_in_scope(
            &text_scope.format(format_args!(
                "{remaining} more diagnostic{} not shown ({errors} error{})",
                if remaining == 1 { "" } else { "s" },
                if errors == 1 { "" } else { "s" }
            )),
            text_scope,
        ));
    }
    let shown = join_lines_in_scope(lines, text_scope);
    let complete = complete_text_in_scope(indexed_source, diagnostics, text_scope);
    if text_scope.is_exceeded() {
        return None;
    }
    Some(new!(RenderedDiagnostics {
        shown,
        complete,
        is_excerpt
    }))
}

/// Every diagnostic in full: message, every label with its own source line
/// and caret, and every note, none of them shortened.
#[requires(!diagnostics.is_empty())]
#[ensures(text_scope.is_exceeded() || (!ret.is_empty()))]
fn complete_text_in_scope(
    source: &IndexedSource<'_>,
    diagnostics: &[Diagnostic],
    text_scope: &jbotci_output::budget::TextScope,
) -> String {
    let mut blocks = text_scope.buffer();
    for (index, diagnostic) in diagnostics.iter().enumerate() {
        if text_scope.is_exceeded() {
            break;
        }
        if index != 0 {
            blocks.push_str("\n\n");
        }
        blocks.push_str(&text_scope.format(format_args!(
            "{} {}: {}",
            severity_label(diagnostic.severity),
            diagnostic.code,
            diagnostic.message
        )));
        for label in &diagnostic.labels {
            if text_scope.is_exceeded() {
                break;
            }
            if append_caret_block(
                &mut blocks,
                source,
                label.span.byte_start,
                label.span.byte_end,
                &label.message,
                ExcerptLimits::complete(),
            )
            .is_none()
                && !label.message.is_empty()
            {
                blocks.push('\n');
                blocks.push_str(&label.message);
            }
        }
        for note in &diagnostic.notes {
            if text_scope.is_exceeded() {
                break;
            }
            blocks.push_str("\nnote: ");
            blocks.push_str(note);
        }
    }
    blocks.into_piece()
}

/// Counts by severity, for status lines ("2 errors, 1 warning").
#[requires(true)]
#[ensures(text_scope.is_exceeded() || (ret.is_some() == !diagnostics.is_empty()))]
pub(crate) fn summary_in_scope(
    diagnostics: &[Diagnostic],
    text_scope: &jbotci_output::budget::TextScope,
) -> Option<String> {
    if diagnostics.is_empty() {
        return None;
    }
    let count = |severity: DiagnosticSeverity| {
        diagnostics
            .iter()
            .filter(|diagnostic| diagnostic.severity == severity)
            .count()
    };
    let mut parts = Vec::new();
    for (severity, singular, plural) in [
        (DiagnosticSeverity::Error, "error", "errors"),
        (DiagnosticSeverity::Warning, "warning", "warnings"),
        (DiagnosticSeverity::Advice, "note", "notes"),
    ] {
        let total = count(severity);
        if total > 0 {
            parts.push(text_scope.format(format_args!(
                "{total} {}",
                if total == 1 { singular } else { plural }
            )));
        }
    }
    Some(text_scope.join(&parts, ", "))
}

/// One diagnostic as the message shows it, and whether that left anything out.
#[requires(true)]
#[ensures(text_scope.is_exceeded() || (!ret.0.is_empty()))]
fn render_one_in_scope(
    source: &IndexedSource<'_>,
    diagnostic: &Diagnostic,
    text_scope: &jbotci_output::budget::TextScope,
) -> (String, bool) {
    let (message, mut cut) =
        truncate_units_in_scope(&diagnostic.message, MAX_MESSAGE_UNITS, text_scope);
    cut |= diagnostic.notes.len() > MAX_SHOWN_NOTES;
    let mut output = text_scope.buffer_with(&text_scope.format(format_args!(
        "**{}** {}: {}",
        severity_label(diagnostic.severity),
        inline_code_in_scope(&diagnostic.code, text_scope),
        escape_in_scope(&message, text_scope)
    )));
    let labels = diagnostic
        .labels
        .iter()
        .filter(|label| label.primary)
        .chain(diagnostic.labels.iter().filter(|label| !label.primary));
    for label in labels {
        if text_scope.is_exceeded() {
            break;
        }
        // One newline joins the block to the header or previous label.
        // The two fences and their newlines cost eight more bytes.
        let available = text_scope
            .limit()
            .get()
            .saturating_sub(output.len())
            .saturating_sub(9);
        let excerpt_scope =
            TextScope::new(jbotci_output::budget::ByteLimit::new(available.max(1)).unwrap());
        let excerpt = caret_excerpt_in_scope(
            source,
            label.span.byte_start,
            label.span.byte_end,
            &label.message,
            ExcerptLimits::shown(),
            &excerpt_scope,
        );
        if excerpt_scope.is_exceeded() {
            text_scope.reject();
            break;
        }
        if let Some((excerpt, excerpt_cut)) = excerpt {
            cut |= excerpt_cut;
            output.push('\n');
            output.push_str(&code_block_in_scope(&excerpt, text_scope));
        } else {
            cut |= !label.message.is_empty();
        }
    }
    for note in diagnostic.notes.iter().take(MAX_SHOWN_NOTES) {
        if text_scope.is_exceeded() {
            break;
        }
        let (note, note_cut) = truncate_units_in_scope(note, MAX_MESSAGE_UNITS, text_scope);
        cut |= note_cut;
        output.push('\n');
        output.push_str(&subtext_in_scope(&note.replace('\n', " "), text_scope));
    }
    (output.into_piece(), cut)
}

/// A caret block for every row touched by the label.
#[requires(true)]
#[ensures(true)]
fn caret_excerpt_in_scope(
    source: &IndexedSource<'_>,
    byte_start: usize,
    byte_end: usize,
    label: &str,
    limits: ExcerptLimits,
    text_scope: &TextScope,
) -> Option<(String, bool)> {
    let mut output = text_scope.buffer();
    let cut = append_caret_block(&mut output, source, byte_start, byte_end, label, limits)?;
    Some((output.into_piece(), cut))
}

/// Append an optional leading newline, the rows, and the message on the final caret.
#[requires(true)]
#[ensures(true)]
fn append_caret_block(
    output: &mut TextBuffer,
    source: &IndexedSource<'_>,
    byte_start: usize,
    byte_end: usize,
    label: &str,
    limits: ExcerptLimits,
) -> Option<bool> {
    if byte_end < byte_start {
        return None;
    }
    validate_byte_offset(source.text(), ByteOffset(byte_start)).ok()?;
    validate_byte_offset(source.text(), ByteOffset(byte_end)).ok()?;
    let scope = output.scope();
    if scope.is_exceeded() {
        return Some(false);
    }
    let start = source.clamp_byte(ByteOffset(byte_start));
    let end = source.clamp_byte(ByteOffset(byte_end));
    let first = source
        .line_at_clamped_byte(start.byte, LineConvention::Lf)
        .number();
    // A nonempty label includes the scalar before its end boundary.
    let last_byte = if byte_start == byte_end {
        byte_start
    } else {
        byte_end - 1
    };
    let last = source
        .line_at_clamped_byte(ByteOffset(last_byte), LineConvention::Lf)
        .number();
    let (message, mut cut) = match limits.label_units {
        Some(units) => {
            let (label, cut) = truncate_units_in_scope(label, units, &scope);
            (Cow::Owned(label), cut)
        }
        None => (Cow::Borrowed(label), false),
    };
    for number in first..=last {
        if scope.is_exceeded() {
            break;
        }
        let line = source
            .line(number, LineConvention::Lf)
            .expect("intersected LF row");
        let row_start = line.start().utf16;
        let row_end = line.content_end().utf16;
        let label = start.utf16.clamp(row_start, row_end)..end.utf16.clamp(row_start, row_end);
        let plan = window(line, label.clone(), limits.line_units);
        cut |= plan.gap_count() != 0;
        append_caret_row(
            output,
            &plan,
            label,
            if number == last { message.as_ref() } else { "" },
        );
    }
    Some(cut)
}

/// Charge the whole row before copying text or expanding padding.
#[requires(plan.row.start <= label.start && label.start <= label.end && label.end <= plan.row.end)]
#[ensures(true)]
fn append_caret_row(
    output: &mut TextBuffer,
    plan: &WindowPlan<'_>,
    label: Range<Utf16Offset>,
    message: &str,
) {
    const MARK: char = '…';
    let scope = output.scope();
    let source_bytes = plan.pieces().map(|piece| piece.text.len()).sum::<usize>();
    let caret_len = plan
        .carets(label.clone())
        .last()
        .map_or(0, |caret| caret.end);
    let message_separator = usize::from(!message.is_empty());
    let separator = usize::from(!output.is_empty());
    let bytes = [
        source_bytes,
        plan.gap_count() * MARK.len_utf8(),
        caret_len,
        message.len(),
        message_separator,
        separator + 1,
    ];
    if bytes
        .into_iter()
        .try_fold(output.len(), usize::checked_add)
        .is_none_or(|bytes| bytes > scope.limit().get())
    {
        scope.reject();
        return;
    }

    if separator != 0 {
        output.push('\n');
    }
    let mut cursor = plan.row.start;
    for piece in plan.pieces() {
        if cursor < piece.units.start {
            output.push(MARK);
        }
        let mut parts = piece.text.split('\t');
        output.push_str(parts.next().expect("split keeps the first part"));
        for part in parts {
            output.push(' ');
            output.push_str(part);
        }
        cursor = piece.units.end;
    }
    if cursor < plan.row.end {
        output.push(MARK);
    }
    output.push('\n');
    let mut caret_column = 0;
    for caret in plan.carets(label) {
        output.push_str(&scope.repeat(" ", caret.start - caret_column));
        output.push_str(&scope.repeat("^", caret.end - caret.start));
        caret_column = caret.end;
    }
    if message_separator != 0 {
        output.push(' ');
        output.push_str(message);
    }
}

/// The message uses bounded rows and labels. The attachment uses full text.
#[invariant(line_units.is_none_or(|width| width >= 7))]
#[invariant(label_units.is_none_or(|width| width > 0))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ExcerptLimits {
    line_units: Option<usize>,
    label_units: Option<usize>,
}

impl ExcerptLimits {
    #[requires(true)]
    #[ensures(ret.line_units == Some(MAX_EXCERPT_UNITS))]
    fn shown() -> Self {
        new!(ExcerptLimits {
            line_units: Some(MAX_EXCERPT_UNITS),
            label_units: Some(MAX_MESSAGE_UNITS),
        })
    }

    #[requires(true)]
    #[ensures(ret.line_units.is_none() && ret.label_units.is_none())]
    fn complete() -> Self {
        new!(ExcerptLimits {
            line_units: None,
            label_units: None
        })
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn render_diagnostics(
    source: &IndexedSource<'_>,
    diagnostics: &[Diagnostic],
) -> Option<RenderedDiagnostics> {
    let text_scope = jbotci_output::budget::TextScope::new(
        jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    let result = render_diagnostics_in_scope(source, diagnostics, &text_scope);
    text_scope
        .finish(String::new())
        .expect("unrestricted Discord rendering");
    result
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn summary(diagnostics: &[Diagnostic]) -> Option<String> {
    let text_scope = jbotci_output::budget::TextScope::new(
        jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    let result = summary_in_scope(diagnostics, &text_scope);
    text_scope
        .finish(String::new())
        .expect("unrestricted Discord rendering");
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::data;
    use jbotci_web_core::analyze_vlasei_indexed;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_a_morphology_error_with_a_caret_excerpt() {
        let source = "mi 'klama do";
        let analysis = analyze_vlasei_indexed(
            &jbotci_source::IndexedSource::borrowed(source),
            None,
            None,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("analysis");
        let rendered = render_diagnostics(&IndexedSource::borrowed(source), &analysis.diagnostics)
            .expect("diagnostics");
        assert!(
            rendered.shown.starts_with("**error** `morphology."),
            "{rendered:?}"
        );
        assert!(
            rendered.shown.contains("```\nmi 'klama do\n   ^"),
            "{rendered:?}"
        );
        assert!(!rendered.is_excerpt, "one short diagnostic is shown whole");
        assert!(rendered.complete.contains("morphology."), "{rendered:?}");
        assert_eq!(summary(&analysis.diagnostics).as_deref(), Some("1 error"));
        assert!(render_diagnostics(&IndexedSource::borrowed(source), &[]).is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_complete_text_keeps_whole_labels_and_the_message_says_it_cut_them() {
        // A label longer than the message's own bound is shown short there
        // and whole in the complete text, and the diagnostics know they are
        // an excerpt so the assembler attaches it.
        let source = "mi 'klama do";
        let analysis = analyze_vlasei_indexed(
            &jbotci_source::IndexedSource::borrowed(source),
            None,
            None,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("analysis");
        let long_label = "why this word cannot start here ".repeat(20);
        let diagnostics = analysis
            .diagnostics
            .iter()
            .map(|diagnostic| {
                let mut labels = diagnostic.labels.clone();
                if let Some(label) = labels.first_mut() {
                    *label = label.clone().with_data(data! {
                        message: long_label.clone(),
                    });
                }
                diagnostic.clone().with_data(data! { labels: labels })
            })
            .collect::<Vec<_>>();
        let rendered = render_diagnostics(&IndexedSource::borrowed(source), &diagnostics)
            .expect("diagnostics");
        assert!(
            rendered.is_excerpt,
            "the label was shortened for the message"
        );
        assert!(
            !rendered.shown.contains(&long_label),
            "the message keeps its bound"
        );
        assert!(
            rendered.complete.contains(&long_label),
            "the complete text keeps the whole label"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn long_lines_are_windowed_around_the_label() {
        let mut source = "a".repeat(200);
        source.push_str(" 'x");
        let analysis = analyze_vlasei_indexed(
            &jbotci_source::IndexedSource::borrowed(&source),
            None,
            None,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("analysis");
        let rendered = render_diagnostics(&IndexedSource::borrowed(&source), &analysis.diagnostics)
            .expect("diagnostics");
        let block = rendered.shown.split("```").nth(1).expect("code block");
        for line in block.lines() {
            assert!(
                utf16_len(line) <= MAX_EXCERPT_UNITS + 2 + MAX_MESSAGE_UNITS,
                "{line}"
            );
        }
        assert!(block.contains('…'), "{block}");
    }

    #[requires(true)]
    #[ensures(true)]
    fn excerpt_for_test(
        source: &IndexedSource<'_>,
        range: Range<usize>,
        width: Option<usize>,
    ) -> Option<(String, bool)> {
        let scope = TextScope::new(jbotci_output::budget::ByteLimit::new(usize::MAX).unwrap());
        let result = caret_excerpt_in_scope(
            source,
            range.start,
            range.end,
            "L",
            new!(ExcerptLimits {
                line_units: width,
                label_units: None
            }),
            &scope,
        );
        assert!(!scope.is_exceeded());
        result
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn caret_rows_keep_lf_boundaries_and_utf16_columns() {
        let cases = [
            ("", 0..0, "\n^ L"),
            ("\n", 0..0, "\n^ L"),
            ("\n", 1..1, "\n^ L"),
            ("a\n", 1..1, "a\n ^ L"),
            ("a\n", 2..2, "\n^ L"),
            ("a\r\nb", 1..1, "a\r\n ^ L"),
            ("a\r\nb", 2..2, "a\r\n  ^ L"),
            ("a\r\nb", 3..3, "b\n^ L"),
            ("a\r\nb", 4..4, "b\n ^ L"),
            ("a\r", 2..2, "a\r\n  ^ L"),
            ("a😀é\r\nb\rc\n", 11..12, "b\rc\n  ^ L"),
            ("a😀\tb", 1..5, "a😀 b\n ^^ L"),
            ("a\n\nb", 1..3, "a\n ^\n\n^ L"),
            (
                "zoi gy. one\ntwo\nthree",
                8..21,
                "zoi gy. one\n        ^^^\ntwo\n^^^\nthree\n^^^^^ L",
            ),
        ];
        for (source, range, expected) in cases.into_iter().rev() {
            let source = IndexedSource::borrowed(source);
            for width in [Some(MAX_EXCERPT_UNITS), None, Some(MAX_EXCERPT_UNITS)] {
                assert_eq!(
                    excerpt_for_test(&source, range.clone(), width),
                    Some((expected.to_owned(), false)),
                    "{:?}: {range:?}",
                    source.text(),
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn caret_windows_balance_context_and_mark_actual_gaps() {
        let source = IndexedSource::borrowed("abcdefghijkl");
        for (range, clipped, whole) in [
            (0..1, "abcdefg…\n^ L", "abcdefghijkl\n^ L"),
            (5..6, "…defghi…\n   ^ L", "abcdefghijkl\n     ^ L"),
            (
                11..12,
                "…fghijkl\n       ^ L",
                "abcdefghijkl\n           ^ L",
            ),
            (
                0..12,
                "abc…ijkl\n^^^ ^^^^ L",
                "abcdefghijkl\n^^^^^^^^^^^^ L",
            ),
        ] {
            assert_eq!(
                excerpt_for_test(&source, range.clone(), Some(8)),
                Some((clipped.to_owned(), true))
            );
            assert_eq!(
                excerpt_for_test(&source, range, Some(12)),
                Some((whole.to_owned(), false))
            );
        }
        let wide = IndexedSource::borrowed("a😀bcxfg😀h");
        assert_eq!(
            excerpt_for_test(&wide, 7..8, Some(9)),
            Some(("…bcxfg😀h\n   ^ L".to_owned(), true)),
        );
        let wide = IndexedSource::borrowed("ja😀bcxfg😀hij");
        assert_eq!(
            excerpt_for_test(&wide, 8..9, Some(9)),
            Some(("…bcxfg😀…\n   ^ L".to_owned(), true)),
        );
        let backslash = IndexedSource::borrowed("abcdef\\ghijk");
        assert_eq!(
            excerpt_for_test(&backslash, 0..1, Some(8)),
            Some(("abcdef\\…\n^ L".to_owned(), true)),
        );

        for (input_len, range, left_mark, right_mark, caret) in [
            (120, 0..1, false, true, 0),
            (200, 100..101, true, true, 47),
            (120, 119..120, true, false, 95),
        ] {
            let text = "a".repeat(input_len);
            let source = IndexedSource::borrowed(&text);
            let left = if left_mark { "…" } else { "" };
            let right = if right_mark { "…" } else { "" };
            let body = "a".repeat(96 - usize::from(left_mark) - usize::from(right_mark));
            let expected = format!("{left}{body}{right}\n{}^ L", " ".repeat(caret));
            assert_eq!(
                excerpt_for_test(&source, range, Some(96)),
                Some((expected, true))
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn native_invalid_ranges_omit_carets_and_keep_the_complete_message() {
        let source = IndexedSource::borrowed("a😀b");
        let compact: jbotci_source::SourceSpan = serde_json::from_str("[1,2]").unwrap();
        let native = source
            .span_from_scalars(
                None,
                jbotci_source::ScalarOffset(compact.char_start),
                jbotci_source::ScalarOffset(compact.char_end),
            )
            .unwrap();
        assert_eq!((native.byte_start, native.byte_end), (1, 5));
        for range in [2..3, 6..7, Range { start: 5, end: 1 }] {
            assert_eq!(excerpt_for_test(&source, range, None), None);
        }
        let malformed = jbotci_source::SourceSpan::new(None, 2, 3, 1, 2).unwrap();
        let diagnostic = Diagnostic::new(
            DiagnosticSeverity::Error,
            jbotci_diagnostics::DiagnosticPhase::Syntax,
            "sample".to_owned(),
            "error".to_owned(),
            vec![jbotci_diagnostics::DiagnosticLabel::new(
                malformed,
                "L".to_owned(),
                true,
            )],
            Vec::new(),
            None,
        );
        let rendered = render_diagnostics(&source, &[diagnostic]).unwrap();
        assert_eq!(rendered.shown, "**error** `sample`: error");
        assert_eq!(rendered.complete, "error sample: error\nL");
        assert!(rendered.is_excerpt);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stable_label_order_and_fences_survive_both_modes() {
        let source = IndexedSource::borrowed("a```b\\c");
        let labels = [
            (5, 6, "second", false),
            (1, 4, "first", true),
            (1, 4, "same", false),
            (0, 1, "earlier", false),
        ]
        .into_iter()
        .map(|(start, end, name, primary)| {
            jbotci_diagnostics::DiagnosticLabel::new(
                source
                    .span_from_bytes(None, ByteOffset(start), ByteOffset(end))
                    .unwrap(),
                name.to_owned(),
                primary,
            )
        })
        .collect();
        let diagnostic = Diagnostic::new(
            DiagnosticSeverity::Error,
            jbotci_diagnostics::DiagnosticPhase::Syntax,
            "sample".to_owned(),
            "error".to_owned(),
            labels,
            Vec::new(),
            None,
        );
        let rendered = render_diagnostics(&source, &[diagnostic]).unwrap();
        let fenced = "a``\u{200b}`b\\c";
        assert_eq!(
            rendered.shown,
            format!(
                "**error** `sample`: error\n```\n{fenced}\n ^^^ first\n```\n```\n{fenced}\n     ^ second\n```\n```\n{fenced}\n ^^^ same\n```\n```\n{fenced}\n^ earlier\n```"
            ),
        );
        assert_eq!(
            rendered.complete,
            "error sample: error\na```b\\c\n     ^ second\na```b\\c\n ^^^ first\na```b\\c\n ^^^ same\na```b\\c\n^ earlier",
        );
        assert!(!rendered.is_excerpt);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parser_zoi_error_renders_all_primary_rows_and_its_context() {
        let text = "zoi gy. one\ntwo\nthree";
        let source = IndexedSource::borrowed(text);
        let analysis = jbotci_web_core::analyze_vlasei_indexed(
            &source,
            None,
            None,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .unwrap();
        let scope = TextScope::new(jbotci_output::budget::ByteLimit::new(4096).unwrap());
        let rendered = render_diagnostics_in_scope(&source, &analysis.diagnostics, &scope).unwrap();
        assert_eq!(
            rendered.shown,
            "**error** `morphology.unterminated-zoi-quote`: unterminated ZOI quote\n```\nzoi gy. one\n        ^^^\ntwo\n^^^\nthree\n^^^^^ expected closing delimiter `gy`\n```\n```\nzoi gy. one\n   ^^^^^ while parsing ZOI quote\n```",
        );
        assert_eq!(
            rendered.complete,
            "error morphology.unterminated-zoi-quote: unterminated ZOI quote\nzoi gy. one\n        ^^^\ntwo\n^^^\nthree\n^^^^^ expected closing delimiter `gy`\nzoi gy. one\n   ^^^^^ while parsing ZOI quote",
        );
        assert!(!rendered.is_excerpt);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indexed_caret_work_is_bounded_by_intersected_rows() {
        use jbotci_source::measure_source_index_work;

        for hidden in [1_000, 100_000] {
            let row = "a".repeat(hidden);
            let text = format!("{row}z\ntwo\nthree");
            let source = IndexedSource::borrowed(&text);
            let (excerpt, work) = measure_source_index_work(|| {
                excerpt_for_test(&source, hidden..text.len(), Some(96)).unwrap()
            });
            assert_eq!(
                excerpt,
                (
                    format!(
                        "…{}z\n{}^\ntwo\n^^^\nthree\n^^^^^ L",
                        "a".repeat(94),
                        " ".repeat(95)
                    ),
                    true
                ),
            );
            assert_eq!((work.table_builds, work.indexed_scalars), (1, text.len()));
            // Each row uses bounded table lookups, even at either cut.
            assert!(work.coordinates <= 3 * 256, "{work:?}");

            let empty_source = IndexedSource::borrowed(&text);
            let limited = TextScope::new(jbotci_output::budget::ByteLimit::new(32).unwrap());
            let (result, work) = measure_source_index_work(|| {
                render_diagnostics_in_scope(&empty_source, &[], &limited)
            });
            assert!(result.is_none());
            assert!(!limited.is_exceeded());
            assert_eq!(
                (work.table_builds, work.indexed_scalars, work.coordinates),
                (0, 0, 0)
            );

            let mut output = limited.buffer();
            assert_eq!(
                append_caret_block(
                    &mut output,
                    &source,
                    hidden,
                    text.len(),
                    "L",
                    ExcerptLimits::complete()
                ),
                Some(false),
            );
            assert!(limited.is_exceeded());
            assert!(output.is_empty());
        }
    }
}
