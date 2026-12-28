use std::{
    cmp::Ordering,
    sync::Arc,
    time::{Duration, Instant},
};

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_invariant, invariant, new, requires};
use jbotci_diagnostics::{Diagnostic, DiagnosticLabel, DiagnosticPhase, DiagnosticSeverity};
use jbotci_interrupt::{CancellationToken, Interrupted};
use jbotci_morphology::{Selmaho, WordLike, map_word_like_spans};
use jbotci_source::SourceSpan;
use jbotci_syntax::{
    SyntaxParseEntry, SyntaxRecoveryParseData, SyntaxTextUnitGranularity, Token,
    partition_syntax_text_units, syntax_text_structure, syntax_tokens,
};
use jbotci_web_core::{
    GentufaMorphologyAnalysis, GentufaWebError, GentufaWebOptions,
    analyze_gentufa_indexed_syntax_diagnostics_for_words, analyze_gentufa_morphology_indexed,
    complete_gentufa_indexed_analysis,
};

use super::{DocumentSnapshot, ResolvedDiagnostic};
use crate::{LineIndex, PositionEncoding};

/// Why an edit did or did not qualify for diagnostics-only paragraph reparsing.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IncrementalDiagnosticGate {
    Passed,
    NoConfirmedParagraph,
    FlankMismatch,
    BoundaryStructureChanged,
    CrossParagraphDiagnostic,
    /// The paragraph parse has an error at its end of input, but the document continues after
    /// the paragraph.
    ParagraphEndError,
}

/// Wall-clock phase measurements for one prepared document generation.
#[invariant(*morphology <= *total)]
#[invariant(provisional.is_none_or(|duration| duration <= *total))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct IncrementalAnalysisTimings {
    pub morphology: Duration,
    pub provisional: Option<Duration>,
    pub total: Duration,
}

/// Immutable diagnostics-only view of one document version.
#[invariant(text.len() == line_index.byte_len())]
#[expensive_invariant(text.as_ref() == line_index.text())]
#[derive(Debug, Clone)]
pub struct DiagnosticSnapshot {
    pub text: Arc<str>,
    pub version: i64,
    pub line_index: LineIndex,
    pub diagnostics: Vec<Diagnostic>,
}

impl DiagnosticSnapshot {
    #[requires(true)]
    #[ensures(ret.version == snapshot.version)]
    #[ensures(ret.diagnostics == snapshot.diagnostics)]
    pub fn from_confirmed(snapshot: &DocumentSnapshot) -> Self {
        new!(DiagnosticSnapshot {
            text: Arc::clone(&snapshot.text),
            version: snapshot.version,
            line_index: snapshot.line_index.clone(),
            diagnostics: snapshot.diagnostics.clone(),
        })
    }

    #[requires(true)]
    #[ensures(ret.len() == self.diagnostics.len())]
    pub fn diagnostics(
        &self,
        encoding: PositionEncoding,
    ) -> impl ExactSizeIterator<Item = ResolvedDiagnostic<'_>> + '_ {
        self.diagnostics.iter().map(move |diagnostic| {
            new!(ResolvedDiagnostic {
                diagnostic,
                line_index: &self.line_index,
                encoding,
            })
        })
    }
}

/// Morphology plus an optional diagnostics-only optimistic result for one edit.
#[invariant(provisional.is_some() == (*gate == IncrementalDiagnosticGate::Passed))]
#[derive(Debug)]
pub struct PreparedDocumentAnalysis {
    line_index: LineIndex,
    version: i64,
    morphology: GentufaMorphologyAnalysis,
    provisional: Option<Arc<DiagnosticSnapshot>>,
    gate: IncrementalDiagnosticGate,
    timings: IncrementalAnalysisTimings,
}

impl PreparedDocumentAnalysis {
    /// Prepare morphology and provisional diagnostics for an existing document version.
    ///
    /// The morphology and the paragraph parse use `cancellation`.
    /// The result is `Interrupted` only when that flag is set.
    #[requires(confirmed.is_none_or(|snapshot| snapshot.version < version))]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|prepared| prepared.version == version))]
    pub fn prepare_indexed(
        confirmed: Option<&DocumentSnapshot>,
        line_index: LineIndex,
        version: i64,
        cancellation: &CancellationToken,
    ) -> Result<Self, Interrupted> {
        let started = Instant::now();
        let options = GentufaWebOptions::default();
        let morphology_started = Instant::now();
        let morphology = match analyze_gentufa_morphology_indexed(
            line_index.indexed_source(),
            &options,
            cancellation,
        ) {
            Ok(morphology) => morphology,
            Err(GentufaWebError::Interrupted) => return Err(Interrupted),
            Err(GentufaWebError::Dialect(error)) => {
                panic!("the built-in default dialect must always compile: {error}")
            }
        };
        let morphology_duration = morphology_started.elapsed();
        let (gate, provisional) = match confirmed {
            Some(confirmed) => {
                provisional_diagnostics(confirmed, &line_index, version, &morphology, cancellation)?
            }
            None => (IncrementalDiagnosticGate::NoConfirmedParagraph, None),
        };
        let total = started.elapsed();
        let provisional_duration = provisional.as_ref().map(|_| total);
        let timings = new!(IncrementalAnalysisTimings {
            morphology: morphology_duration,
            provisional: provisional_duration,
            total,
        });
        Ok(new!(PreparedDocumentAnalysis {
            line_index,
            version,
            morphology,
            provisional,
            gate,
            timings,
        }))
    }

    #[requires(true)]
    #[ensures(ret.is_some() == (self.gate == IncrementalDiagnosticGate::Passed))]
    pub fn provisional(&self) -> Option<Arc<DiagnosticSnapshot>> {
        self.provisional.as_ref().map(Arc::clone)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn gate(&self) -> IncrementalDiagnosticGate {
        self.gate
    }

    #[requires(true)]
    #[ensures(ret == self.timings)]
    pub fn timings(&self) -> IncrementalAnalysisTimings {
        self.timings
    }

    /// Complete the authoritative full syntax parse, consuming the morphology result.
    ///
    /// The full parse and the snapshot projections use `cancellation`.
    /// The result is `Interrupted` only when that flag is set.
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|snapshot| snapshot.version == old(self.version)))]
    pub fn confirm(
        self,
        cancellation: &CancellationToken,
    ) -> Result<DocumentSnapshot, Interrupted> {
        let data!(PreparedDocumentAnalysis {
            line_index,
            version,
            morphology,
            ..
        }) = self.into_data();
        let options = GentufaWebOptions::default();
        let analysis = complete_gentufa_indexed_analysis(
            line_index.indexed_source(),
            &options,
            morphology,
            cancellation,
        );
        DocumentSnapshot::from_analysis(line_index, version, analysis, cancellation)
    }
}

#[invariant(old_byte_start <= old_byte_end)]
#[invariant(new_byte_start <= new_byte_end)]
#[invariant(old_char_start <= old_char_end)]
#[invariant(new_char_start <= new_char_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct DocumentEdit {
    old_byte_start: usize,
    old_byte_end: usize,
    new_byte_start: usize,
    new_byte_end: usize,
    old_char_start: usize,
    old_char_end: usize,
    new_char_start: usize,
    new_char_end: usize,
}

#[invariant(token_start < token_end)]
#[invariant(byte_start < byte_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ConfirmedParagraph {
    token_start: usize,
    token_end: usize,
    byte_start: usize,
    byte_end: usize,
}

/// Where the paragraph parse starts: the grammar rule through which the document parse reaches
/// the paragraph, and the first byte of the tokens that this rule reads before the paragraph.
#[invariant(byte_start <= paragraph_byte_start)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ParagraphParseContext {
    entry: SyntaxParseEntry,
    byte_start: usize,
    paragraph_byte_start: usize,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DiagnosticParagraphSide {
    Before,
    Inside,
    After,
    CrossesBoundary,
}

/// Diagnostics for the edited paragraph, with the confirmed diagnostics around it.
///
/// The paragraph parse uses `cancellation`.
/// The result is `Interrupted` only when that flag is set.
#[requires(confirmed.version < version)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
#[ensures(ret.is_err() || ret.as_ref().is_ok_and(|(gate, provisional)| provisional.is_some() == (*gate == IncrementalDiagnosticGate::Passed)))]
fn provisional_diagnostics(
    confirmed: &DocumentSnapshot,
    line_index: &LineIndex,
    version: i64,
    morphology: &GentufaMorphologyAnalysis,
    cancellation: &CancellationToken,
) -> Result<(IncrementalDiagnosticGate, Option<Arc<DiagnosticSnapshot>>), Interrupted> {
    if cancellation.is_cancelled() {
        return Err(Interrupted);
    }
    let edit = document_edit(&confirmed.line_index, line_index);
    // Recovery can store skipped tokens before earlier source tokens in a field.
    // Partition the same token stream that the confirmed parse read.
    if !matches!(
        confirmed.parse.as_data(),
        SyntaxRecoveryParseData::Valid { .. } | SyntaxRecoveryParseData::Recovered { .. }
    ) {
        return Ok((IncrementalDiagnosticGate::NoConfirmedParagraph, None));
    }
    let old_tokens = syntax_tokens(&confirmed.words.words)
        .expect("RecoveredMorphologySegmentation words must have ordered source attribution");
    if cancellation.is_cancelled() {
        return Err(Interrupted);
    }
    let Some(paragraph) = confirmed_paragraph_covering_edit(&old_tokens, edit) else {
        return Ok((IncrementalDiagnosticGate::NoConfirmedParagraph, None));
    };
    let Some(old_word_range) = word_range_for_bytes(
        &confirmed.words.words,
        paragraph.byte_start,
        paragraph.byte_end,
    ) else {
        return Ok((IncrementalDiagnosticGate::NoConfirmedParagraph, None));
    };
    let Some(new_word_range) = exact_flank_gate(
        &confirmed.words.words,
        &morphology.morphology().words,
        old_word_range.clone(),
        edit,
    ) else {
        return Ok((IncrementalDiagnosticGate::FlankMismatch, None));
    };
    if cancellation.is_cancelled() {
        return Err(Interrupted);
    }
    let old_paragraph_tokens = &old_tokens[paragraph.token_start..paragraph.token_end];
    let new_paragraph_tokens =
        syntax_tokens(&morphology.morphology().words[new_word_range.clone()])
            .expect("RecoveredMorphologySegmentation words must have ordered source attribution");
    let old_structure = syntax_text_structure(old_paragraph_tokens)
        .expect("tokens from syntax_tokens must have ordered source attribution");
    let new_structure = syntax_text_structure(&new_paragraph_tokens)
        .expect("tokens from syntax_tokens must have ordered source attribution");
    if old_structure != new_structure {
        return Ok((IncrementalDiagnosticGate::BoundaryStructureChanged, None));
    }
    if cancellation.is_cancelled() {
        return Err(Interrupted);
    }

    // The paragraph parse starts from the grammar rule through which the document parse reaches
    // the paragraph. Then, at every position inside the paragraph, it tries the same
    // alternatives as the document parse, and an error there lists the same expectations.
    let Some(context) = paragraph_parse_context(&old_tokens, paragraph) else {
        return Ok((IncrementalDiagnosticGate::NoConfirmedParagraph, None));
    };
    let new_words = &morphology.morphology().words;
    // The words before the paragraph are the same in both versions (the flank gate), so the
    // context starts at the same word.
    let context_word_start = new_words.partition_point(|word| {
        word.byte_range()
            .is_none_or(|range| range.end <= context.byte_start)
    });
    let paragraph_is_last = paragraph.token_end == old_tokens.len();
    let Some(local_end) = new_words[new_word_range.end - 1]
        .byte_range()
        .map(|range| range.end)
    else {
        return Ok((IncrementalDiagnosticGate::FlankMismatch, None));
    };

    let word_delta = signed_delta(new_word_range.len(), old_word_range.len());
    let Some(word_delta) = word_delta else {
        return Ok((IncrementalDiagnosticGate::FlankMismatch, None));
    };
    let mut retained_syntax = Vec::new();
    let mut has_following_syntax_error = false;
    for diagnostic in confirmed
        .diagnostics
        .iter()
        .filter(|diagnostic| diagnostic.phase == DiagnosticPhase::Syntax)
    {
        if cancellation.is_cancelled() {
            return Err(Interrupted);
        }
        let side = diagnostic_side(diagnostic, paragraph.byte_start, paragraph.byte_end);
        // Multi-error recovery is a document-wide directive chain. A local
        // parse starts with an empty chain, so it cannot soundly reproduce a
        // paragraph reached through an earlier syntax error even when the
        // recovered tree exposes a precise paragraph boundary.
        if side == DiagnosticParagraphSide::Before
            && diagnostic.severity == DiagnosticSeverity::Error
        {
            return Ok((IncrementalDiagnosticGate::CrossParagraphDiagnostic, None));
        }
        if side == DiagnosticParagraphSide::Inside {
            continue;
        }
        if side == DiagnosticParagraphSide::CrossesBoundary {
            return Ok((IncrementalDiagnosticGate::CrossParagraphDiagnostic, None));
        }
        has_following_syntax_error |= side == DiagnosticParagraphSide::After
            && diagnostic.severity == DiagnosticSeverity::Error;
        let word_index_delta = (side == DiagnosticParagraphSide::After)
            .then_some(word_delta)
            .unwrap_or(0);
        let Some(shifted) = shift_diagnostic(diagnostic.clone(), edit, word_index_delta) else {
            return Ok((IncrementalDiagnosticGate::CrossParagraphDiagnostic, None));
        };
        retained_syntax.push(shifted);
    }

    let local_syntax = if morphology.morphology().errors.is_empty() {
        analyze_gentufa_indexed_syntax_diagnostics_for_words(
            context.entry,
            line_index.indexed_source(),
            &GentufaWebOptions::default(),
            morphology,
            &new_words[context_word_start..new_word_range.end],
            cancellation,
        )?
    } else {
        Vec::new()
    };
    // The context tokens before the paragraph lie outside the paragraph, where the confirmed
    // diagnostics are retained. The edit cannot change a diagnostic there, so the paragraph
    // parse must not report one.
    if local_syntax
        .iter()
        .any(|diagnostic| diagnostic.primary_label().span.byte_start < context.paragraph_byte_start)
    {
        return Ok((IncrementalDiagnosticGate::CrossParagraphDiagnostic, None));
    }
    // The paragraph parse ends where the paragraph ends. If the document continues, the
    // document parse finds the next NIhO there instead of the end of input. An error at the
    // end of the paragraph parse then has another found token and position in the document
    // parse, or none at all, because the next paragraph can complete what this one left
    // open. Only at the end of the document do both parses see the same end of input.
    if !paragraph_is_last
        && local_syntax.iter().any(|diagnostic| {
            diagnostic.severity == DiagnosticSeverity::Error
                && diagnostic.primary_label().span.byte_start >= local_end
        })
    {
        return Ok((IncrementalDiagnosticGate::ParagraphEndError, None));
    }
    // A later syntax error makes the document-wide parser switch to recovery
    // after this locally valid paragraph. Some strict-only warnings are not
    // present in that recovered result. A local parse cannot prove which
    // warning set the later recovery will preserve, so confirmation must own
    // the complete diagnostic set in this case.
    if has_following_syntax_error
        && local_syntax
            .iter()
            .any(|diagnostic| diagnostic.severity == DiagnosticSeverity::Warning)
    {
        return Ok((IncrementalDiagnosticGate::CrossParagraphDiagnostic, None));
    }
    let mut global_local_syntax = Vec::with_capacity(local_syntax.len());
    for diagnostic in local_syntax {
        let Some(word_index) = diagnostic.word_index else {
            global_local_syntax.push(diagnostic);
            continue;
        };
        let Some(global_word_index) = word_index.checked_add(context_word_start) else {
            return Ok((IncrementalDiagnosticGate::FlankMismatch, None));
        };
        global_local_syntax.push(diagnostic.with_data(data! {
            word_index: Some(global_word_index),
        }));
    }

    if cancellation.is_cancelled() {
        return Err(Interrupted);
    }
    let diagnostics = if morphology.morphology().errors.is_empty() {
        splice_diagnostics(
            retained_syntax,
            global_local_syntax,
            morphology.diagnostics().to_vec(),
        )
    } else {
        morphology.diagnostics().to_vec()
    };
    let provisional = Arc::new(new!(DiagnosticSnapshot {
        text: line_index.shared_text(),
        version,
        line_index: line_index.clone(),
        diagnostics,
    }));
    Ok((IncrementalDiagnosticGate::Passed, Some(provisional)))
}

#[requires(true)]
#[ensures(true)]
fn document_edit(old: &LineIndex, new: &LineIndex) -> DocumentEdit {
    let prefix_chars = old
        .text()
        .chars()
        .zip(new.text().chars())
        .take_while(|(left, right)| left == right)
        .count();
    let old_char_len = old.char_len();
    let new_char_len = new.char_len();
    let suffix_limit = old_char_len
        .saturating_sub(prefix_chars)
        .min(new_char_len.saturating_sub(prefix_chars));
    let suffix_chars = old
        .text()
        .chars()
        .rev()
        .zip(new.text().chars().rev())
        .take(suffix_limit)
        .take_while(|(left, right)| left == right)
        .count();
    let old_char_end = old_char_len - suffix_chars;
    let new_char_end = new_char_len - suffix_chars;
    new!(DocumentEdit {
        old_byte_start: old.offsets_for_char(prefix_chars).byte,
        old_byte_end: old.offsets_for_char(old_char_end).byte,
        new_byte_start: new.offsets_for_char(prefix_chars).byte,
        new_byte_end: new.offsets_for_char(new_char_end).byte,
        old_char_start: prefix_chars,
        old_char_end,
        new_char_start: prefix_chars,
        new_char_end,
    })
}

#[requires(true)]
#[ensures(true)]
fn confirmed_paragraph_covering_edit(
    tokens: &[Token],
    edit: DocumentEdit,
) -> Option<ConfirmedParagraph> {
    let mut matches = partition_syntax_text_units(tokens, SyntaxTextUnitGranularity::Paragraph)
        .expect("tokens from syntax_tokens must have ordered source attribution")
        .into_iter()
        .filter_map(|unit| {
            let first = tokens
                .get(unit.token_start)?
                .source_spans()
                .first()?
                .byte_start;
            let last = tokens
                .get(unit.token_end - 1)?
                .source_spans()
                .last()?
                .byte_end;
            let covers = if edit.old_byte_start == edit.old_byte_end {
                first <= edit.old_byte_start && edit.old_byte_start <= last
            } else {
                first <= edit.old_byte_start && edit.old_byte_end <= last
            };
            covers.then(|| {
                new!(ConfirmedParagraph {
                    token_start: unit.token_start,
                    token_end: unit.token_end,
                    byte_start: first,
                    byte_end: last,
                })
            })
        });
    let paragraph = matches.next()?;
    matches.next().is_none().then_some(paragraph)
}

/// The parse context of a paragraph from the lexical paragraph partition. A paragraph at the
/// start of the text, after at most a run of NIhO, is read by the text rule from the first
/// token. Any other paragraph follows a NIhO run outside a quoted or parenthesized text. The
/// text reads that run with `niho_paragraph`, inside the paragraph run
/// (`text_niho_paragraphs`, or the `additional_niho` of a first paragraph). The first-paragraph
/// form `i ni'o` (`i_niho_paragraph`) reads the same parts after its I as `niho_paragraph`,
/// and the same paragraph run follows it. So the paragraph parse from
/// `SyntaxParseEntry::NihoParagraphs` at the NIhO run tries the same alternatives as the
/// document parse in each case. The partition starts a later paragraph only after a NIhO, so
/// a paragraph without one before it has no known context.
#[requires(paragraph.token_end <= tokens.len())]
#[ensures(ret.is_none_or(|context| context.paragraph_byte_start == paragraph.byte_start))]
fn paragraph_parse_context(
    tokens: &[Token],
    paragraph: ConfirmedParagraph,
) -> Option<ParagraphParseContext> {
    let run_start = tokens[..paragraph.token_start]
        .iter()
        .rposition(|token| !token.is_selmaho(Selmaho::Niho))
        .map_or(0, |index| index + 1);
    let (entry, first_token) = if run_start == 0 {
        (SyntaxParseEntry::Text, tokens.first()?)
    } else if run_start < paragraph.token_start {
        (SyntaxParseEntry::NihoParagraphs, &tokens[run_start])
    } else {
        return None;
    };
    let byte_start = first_token.source_spans().first()?.byte_start;
    (byte_start <= paragraph.byte_start).then(|| {
        new!(ParagraphParseContext {
            entry,
            byte_start,
            paragraph_byte_start: paragraph.byte_start,
        })
    })
}

#[requires(byte_start < byte_end)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= words.len()))]
fn word_range_for_bytes(
    words: &[WordLike],
    byte_start: usize,
    byte_end: usize,
) -> Option<std::ops::Range<usize>> {
    let start = words.partition_point(|word| {
        word.byte_range()
            .is_none_or(|range| range.end <= byte_start)
    });
    let end = words.partition_point(|word| {
        word.byte_range()
            .is_some_and(|range| range.start < byte_end)
    });
    (start < end).then_some(start..end)
}

#[requires(old_range.start < old_range.end && old_range.end <= old_words.len())]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= new_words.len()))]
fn exact_flank_gate(
    old_words: &[WordLike],
    new_words: &[WordLike],
    old_range: std::ops::Range<usize>,
    edit: DocumentEdit,
) -> Option<std::ops::Range<usize>> {
    let suffix_len = old_words.len() - old_range.end;
    // Equal flanks can consume every word and leave an empty middle. The
    // caller indexes the last word of this range, so an empty middle is not a
    // passed edit.
    if new_words.len() <= old_range.start + suffix_len
        || old_words[..old_range.start] != new_words[..old_range.start]
    {
        return None;
    }
    let byte_delta = signed_delta(
        edit.new_byte_end - edit.new_byte_start,
        edit.old_byte_end - edit.old_byte_start,
    )?;
    let char_delta = signed_delta(
        edit.new_char_end - edit.new_char_start,
        edit.old_char_end - edit.old_char_start,
    )?;
    let new_suffix_start = new_words.len() - suffix_len;
    let shifted_suffix = old_words[old_range.end..]
        .iter()
        .cloned()
        .map(|word| map_word_like_spans(word, &|span| shift_span(span, byte_delta, char_delta)))
        .collect::<Result<Vec<_>, _>>()
        .ok()?;
    if shifted_suffix != new_words[new_suffix_start..] {
        return None;
    }
    Some(old_range.start..new_suffix_start)
}

#[requires(true)]
#[ensures(true)]
fn signed_delta(new: usize, old: usize) -> Option<isize> {
    if new >= old {
        isize::try_from(new - old).ok()
    } else {
        isize::try_from(old - new).ok()?.checked_neg()
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|shifted| shifted.byte_len() == span.byte_len() && shifted.char_len() == span.char_len()) || ret.is_err())]
fn shift_span(
    span: SourceSpan,
    byte_delta: isize,
    char_delta: isize,
) -> Result<SourceSpan, String> {
    SourceSpan::new(
        span.source_id.clone(),
        span.byte_start
            .checked_add_signed(byte_delta)
            .ok_or_else(|| "shifted byte start is out of range".to_owned())?,
        span.byte_end
            .checked_add_signed(byte_delta)
            .ok_or_else(|| "shifted byte end is out of range".to_owned())?,
        span.char_start
            .checked_add_signed(char_delta)
            .ok_or_else(|| "shifted character start is out of range".to_owned())?,
        span.char_end
            .checked_add_signed(char_delta)
            .ok_or_else(|| "shifted character end is out of range".to_owned())?,
    )
    .map_err(|error| error.to_string())
}

#[requires(byte_start < byte_end)]
#[ensures(true)]
fn diagnostic_side(
    diagnostic: &Diagnostic,
    byte_start: usize,
    byte_end: usize,
) -> DiagnosticParagraphSide {
    if diagnostic
        .labels
        .iter()
        .all(|label| byte_start <= label.span.byte_start && label.span.byte_end <= byte_end)
    {
        DiagnosticParagraphSide::Inside
    } else if diagnostic
        .labels
        .iter()
        .all(|label| label.span.byte_end <= byte_start)
    {
        DiagnosticParagraphSide::Before
    } else if diagnostic
        .labels
        .iter()
        .all(|label| byte_end <= label.span.byte_start)
    {
        DiagnosticParagraphSide::After
    } else {
        DiagnosticParagraphSide::CrossesBoundary
    }
}

#[requires(true)]
#[ensures(true)]
fn shift_diagnostic(
    diagnostic: Diagnostic,
    edit: DocumentEdit,
    word_index_delta: isize,
) -> Option<Diagnostic> {
    let byte_delta = signed_delta(
        edit.new_byte_end - edit.new_byte_start,
        edit.old_byte_end - edit.old_byte_start,
    )?;
    let char_delta = signed_delta(
        edit.new_char_end - edit.new_char_start,
        edit.old_char_end - edit.old_char_start,
    )?;
    let labels = diagnostic
        .labels
        .iter()
        .cloned()
        .map(|label| shift_label(label, edit, byte_delta, char_delta))
        .collect::<Option<Vec<_>>>()?;
    let word_index = match diagnostic.word_index {
        Some(index) => Some(index.checked_add_signed(word_index_delta)?),
        None => None,
    };
    Some(diagnostic.with_data(data! {
        labels: labels,
        word_index: word_index,
    }))
}

#[requires(true)]
#[ensures(true)]
fn shift_label(
    label: DiagnosticLabel,
    edit: DocumentEdit,
    byte_delta: isize,
    char_delta: isize,
) -> Option<DiagnosticLabel> {
    if label.span.byte_end <= edit.old_byte_start {
        return Some(label);
    }
    if edit.old_byte_end <= label.span.byte_start {
        let span = shift_span(label.span.clone(), byte_delta, char_delta).ok()?;
        return Some(label.with_data(data! { span: span }));
    }
    None
}

#[requires(morphology.iter().all(|diagnostic| diagnostic.phase == DiagnosticPhase::Morphology))]
#[ensures(ret.len() == old(retained.len()) + old(local.len()) + old(morphology.len()))]
fn splice_diagnostics(
    retained: Vec<Diagnostic>,
    local: Vec<Diagnostic>,
    morphology: Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    let (mut syntax_errors, mut syntax_warnings): (Vec<_>, Vec<_>) = retained
        .into_iter()
        .chain(local)
        .partition(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error);
    syntax_errors.sort_by(diagnostic_source_order);
    syntax_warnings.sort_by(diagnostic_source_order);
    syntax_errors.extend(morphology);
    syntax_errors.extend(syntax_warnings);
    syntax_errors
}

#[requires(true)]
#[ensures(true)]
fn diagnostic_source_order(left: &Diagnostic, right: &Diagnostic) -> Ordering {
    let left = left.primary_label();
    let right = right.primary_label();
    (left.span.byte_start, left.span.byte_end, &left.message).cmp(&(
        right.span.byte_start,
        right.span.byte_end,
        &right.message,
    ))
}

#[cfg(test)]
mod tests {
    use std::time::Instant;

    use super::*;
    use crate::PositionRange;

    /// Prepare with a token that no owner can set.
    #[requires(confirmed.is_none_or(|snapshot| snapshot.version < version))]
    #[ensures(ret.version == version)]
    fn prepare_uncancelled(
        confirmed: Option<&DocumentSnapshot>,
        line_index: LineIndex,
        version: i64,
    ) -> PreparedDocumentAnalysis {
        PreparedDocumentAnalysis::prepare_indexed(
            confirmed,
            line_index,
            version,
            &CancellationToken::never(),
        )
        .expect("a never token does not stop the preparation")
    }

    /// Confirm with a token that no owner can set.
    #[requires(true)]
    #[ensures(ret.version == old(prepared.version))]
    fn confirm_uncancelled(prepared: PreparedDocumentAnalysis) -> DocumentSnapshot {
        prepared
            .confirm(&CancellationToken::never())
            .expect("a never token does not stop the confirmation")
    }

    /// A token whose flag is already set.
    #[requires(true)]
    #[ensures(ret.is_cancelled_uninstrumented())]
    fn cancelled_token() -> CancellationToken {
        let source = jbotci_interrupt::CancellationSource::new();
        source.cancel();
        source.token()
    }

    const DOCUMENT_SCALE_RECOVERED_SOURCE: &str = concat!(
        "ni'o\n",
        ".i mi cusku lu do cusku lu mi klama li'u li'u\n",
        "ni'o\n",
        ".i do ku viska le mlatu\n",
        "ni'o\n",
        ".i mi tavla lu do klama li'u\n",
    );

    #[requires(old_source.matches(old_fragment).count() == 1)]
    #[ensures(ret.gate() == IncrementalDiagnosticGate::Passed -> ret.provisional().is_some())]
    fn prepare_replacement(
        old_source: &str,
        old_fragment: &str,
        new_fragment: &str,
    ) -> PreparedDocumentAnalysis {
        let confirmed = DocumentSnapshot::new(old_source.to_owned(), 1);
        let new_source = old_source.replacen(old_fragment, new_fragment, 1);
        prepare_uncancelled(Some(&confirmed), LineIndex::new(Arc::from(new_source)), 2)
    }

    #[requires(prepared.gate() == IncrementalDiagnosticGate::Passed)]
    #[ensures(true)]
    fn assert_provisional_matches_confirmation(prepared: PreparedDocumentAnalysis) {
        let provisional = prepared
            .provisional()
            .expect("the precondition requires a provisional diagnostic layer");
        let confirmed = confirm_uncancelled(prepared);
        assert_eq!(provisional.diagnostics, confirmed.diagnostics);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_set_flag_stops_preparation_and_confirmation() {
        let line_index = LineIndex::new(Arc::from("mi klama\nni'o\ndo cadzu"));
        assert_eq!(
            PreparedDocumentAnalysis::prepare_indexed(
                None,
                line_index.clone(),
                1,
                &cancelled_token()
            )
            .err(),
            Some(Interrupted),
            "the morphology must read the flag"
        );
        let prepared = prepare_uncancelled(None, line_index, 1);
        assert_eq!(
            prepared.confirm(&cancelled_token()).err(),
            Some(Interrupted),
            "the document parse must read the flag"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_set_flag_stops_the_paragraph_parse() {
        let old_source = "mi klama\nni'o\ndo cadzu\nni'o\nmi ku i do";
        let confirmed = DocumentSnapshot::new(old_source.to_owned(), 1);
        let line_index = LineIndex::new(Arc::from(old_source.replacen(
            "do cadzu",
            "do cadzu le zarci",
            1,
        )));
        let morphology = analyze_gentufa_morphology_indexed(
            line_index.indexed_source(),
            &GentufaWebOptions::default(),
            &CancellationToken::never(),
        )
        .expect("the default dialect compiles and a never token does not stop");
        let (gate, _) = provisional_diagnostics(
            &confirmed,
            &line_index,
            2,
            &morphology,
            &CancellationToken::never(),
        )
        .expect("a never token does not stop the paragraph parse");
        // The gate passes, so the edit reaches the paragraph parse.
        assert_eq!(gate, IncrementalDiagnosticGate::Passed);
        assert!(
            provisional_diagnostics(&confirmed, &line_index, 2, &morphology, &cancelled_token())
                .is_err(),
            "the paragraph parse must read the flag"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_matches_fresh_open(snapshot: &DocumentSnapshot) {
        let fresh = DocumentSnapshot::new(snapshot.text.to_string(), snapshot.version);
        assert_eq!(snapshot.text.as_ref(), fresh.text.as_ref());
        assert_eq!(snapshot.version, fresh.version);
        assert_eq!(snapshot.words, fresh.words);
        assert_eq!(snapshot.diagnostics, fresh.diagnostics);
        for encoding in [
            PositionEncoding::Utf8,
            PositionEncoding::Utf16,
            PositionEncoding::Utf32,
        ] {
            assert_eq!(
                label_positions(snapshot, encoding),
                label_positions(&fresh, encoding),
                "{encoding:?}"
            );
        }
        assert_eq!(
            snapshot.semantic_tokens().cloned().collect::<Vec<_>>(),
            fresh.semantic_tokens().cloned().collect::<Vec<_>>()
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn label_positions(
        snapshot: &DocumentSnapshot,
        encoding: PositionEncoding,
    ) -> Vec<PositionRange> {
        snapshot
            .diagnostics(encoding)
            .flat_map(|diagnostic| {
                diagnostic
                    .labels()
                    .map(|label| label.positions)
                    .collect::<Vec<_>>()
            })
            .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_replacements_fall_back_to_a_fresh_open() {
        let cases = [
            ("full-empty", "mi klama", "mi klama", "", ""),
            ("full-space", "mi klama", "mi klama", " ", " "),
            ("full-marks", "mi klama", "mi klama", "@@@", "@@@"),
            ("erasure", "mi", "mi", "mi si", "mi si"),
            (
                "drop-first-paragraph",
                "mi klama ni'o do cadzu",
                "mi klama",
                "",
                " ni'o do cadzu",
            ),
            (
                "drop-last-paragraph",
                "mi klama ni'o do cadzu",
                "do cadzu",
                "",
                "mi klama ni'o ",
            ),
            ("sentence-empty", "mi .i do", "mi .i do", "", ""),
        ];
        for (name, old_source, old_fragment, new_fragment, expected) in cases {
            let prepared = prepare_replacement(old_source, old_fragment, new_fragment);
            assert_eq!(
                prepared.gate(),
                IncrementalDiagnosticGate::FlankMismatch,
                "{name}"
            );
            assert!(prepared.provisional().is_none(), "{name}");
            let snapshot = confirm_uncancelled(prepared);
            assert_eq!(snapshot.text.as_ref(), expected, "{name}");
            assert_eq!(snapshot.version, 2, "{name}");
            assert_matches_fresh_open(&snapshot);
        }
        let prepared = prepare_replacement(
            "mi klama\nni'o\ndo cadzu\nni'o\nmi ku i do",
            "do cadzu",
            "do cadzu le zarci",
        );
        assert_eq!(prepared.gate(), IncrementalDiagnosticGate::Passed);
        assert_provisional_matches_confirmation(prepared);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ordinary_paragraph_edit_passes_and_matches_confirmation() {
        let prepared = prepare_replacement(
            "mi klama\nni'o\ndo cadzu\nni'o\nmi ku i do",
            "do cadzu",
            "do cadzu le zarci",
        );
        assert_eq!(prepared.gate(), IncrementalDiagnosticGate::Passed);
        assert_provisional_matches_confirmation(prepared);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn assumption_breaking_edits_fail_the_gate() {
        let cases = [
            (
                "typing-niho",
                "mi klama i do cadzu",
                "do cadzu",
                "ni'o do cadzu",
                IncrementalDiagnosticGate::BoundaryStructureChanged,
            ),
            (
                "deleting-lihu",
                "mi cusku lu do cadzu li'u i mi klama",
                " li'u",
                " ",
                IncrementalDiagnosticGate::BoundaryStructureChanged,
            ),
            (
                "prefixing-zo",
                "mi klama i do cadzu",
                " i ",
                " zo i ",
                IncrementalDiagnosticGate::BoundaryStructureChanged,
            ),
            (
                "su-erasure",
                "mi klama ni'o do cadzu ni'o mi tavla",
                " ni'o do",
                " su ni'o do",
                IncrementalDiagnosticGate::FlankMismatch,
            ),
            (
                // The confirmed text has no syntax error, so no diagnostic crosses the
                // paragraph. The edited middle paragraph ends before its required sumti, so
                // its parse fails at its end of input, where the document has the next NIhO.
                // The edit changes `brode`, so that it lies inside the paragraph: an edit that
                // only appends ` .e` starts after the last byte of the paragraph, and no
                // confirmed paragraph covers it.
                "paragraph-end-error",
                "mi klama ni'o mi brode ni'o do cadzu",
                "mi brode",
                "mi broda .e",
                IncrementalDiagnosticGate::ParagraphEndError,
            ),
        ];
        for (name, old_source, old_fragment, new_fragment, expected) in cases {
            let prepared = prepare_replacement(old_source, old_fragment, new_fragment);
            if name == "su-erasure" {
                assert_ne!(prepared.gate(), IncrementalDiagnosticGate::Passed, "{name}");
            } else {
                assert_eq!(prepared.gate(), expected, "{name}");
            }
            assert!(prepared.provisional().is_none(), "{name}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_single_skipped_run_still_finds_paragraph_anchor() {
        let prepared = prepare_replacement(
            DOCUMENT_SCALE_RECOVERED_SOURCE,
            "do ku viska le mlatu",
            "do ku viska le mlatu ui",
        );
        assert_eq!(
            prepared.gate(),
            IncrementalDiagnosticGate::CrossParagraphDiagnostic
        );
        assert!(prepared.provisional().is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_only_local_warning_before_following_recovery_error_fails_the_gate() {
        // The paragraph's own parse carries a local experimental-fa-as-tag warning, which the
        // confirmed analysis of the whole document does not report, so the gate must refuse.
        // The FA tag chain parses since #969, so the paragraph puts the chain after BE, where
        // no linked-argument rule takes it.
        let prepared = prepare_replacement(
            "mi klama\nni'o\nmi broda be fa je fe ko'a\nni'o\nmi ku i do",
            "mi broda be fa je fe ko'a",
            "mi broda be fa je fe ko'a ui",
        );
        assert_eq!(
            prepared.gate(),
            IncrementalDiagnosticGate::CrossParagraphDiagnostic,
        );
        assert!(prepared.provisional().is_none());
        let confirmed = confirm_uncancelled(prepared);
        assert!(
            confirmed
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.code != "syntax.warning.experimental-fa-as-tag")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn retained_multibyte_diagnostic_spans_match_in_all_encodings() {
        let prepared = prepare_replacement(
            "mi klama\nni'o\ndo cadzu\nni'o\nmi ku i do",
            "do cadzu",
            "do cádzu le zarci",
        );
        assert_eq!(prepared.gate(), IncrementalDiagnosticGate::Passed);
        let provisional = prepared
            .provisional()
            .expect("ordinary paragraph edit has a provisional layer");
        let confirmed = confirm_uncancelled(prepared);
        for encoding in [
            PositionEncoding::Utf8,
            PositionEncoding::Utf16,
            PositionEncoding::Utf32,
        ] {
            let provisional_positions = provisional
                .diagnostics(encoding)
                .flat_map(|diagnostic| {
                    diagnostic
                        .labels()
                        .map(|label| label.positions)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            let confirmed_positions = confirmed
                .diagnostics(encoding)
                .flat_map(|diagnostic| {
                    diagnostic
                        .labels()
                        .map(|label| label.positions)
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            assert_eq!(provisional_positions, confirmed_positions, "{encoding:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fixture_sample_gate_passes_match_the_reviewed_set_and_imply_confirmation_equivalence() {
        // These paragraph samples test the gate. Some fail to parse in the default dialect.
        // Others carry a local experimental warning.
        const SAMPLES: [(&str, &str); 18] = [
            ("bare-mex-fragment", "su'i re"),
            (
                "i-connected-relative-body",
                "mi poi broda i je do brode kuho cu klama",
            ),
            ("ke-bridi-tail", "ke broda gi'e brode ke'e mi"),
            (
                "nary-forethought-statement",
                "ga broda gi brode gi brodi gi'i",
            ),
            (
                "i-connected-abstraction-body",
                "lo nu mi broda i je do brode kei cu fasnu",
            ),
            (
                "trailing-operator-mex-quantifier",
                "pa su'i re mai mi broda",
            ),
            ("xi-mex-free-with-statement-terms", "xi pa su'i re mi broda"),
            (
                "nary-gek-termset",
                "ge ko'a ko'e gi ko'i gi ko'u gi'i broda",
            ),
            ("connectorless-bo-term", "pu ko'a bo ca ko'e broda"),
            ("connectorless-bo-sumti", "ko'a bo ko'e broda"),
            ("connectorless-bo-sumti-tagged", "ko'a ba bo ko'e broda"),
            ("jai-term-explicit-ku", "jai pu ku broda"),
            ("jai-selbri-not-term", "mi jai pu broda"),
            ("fa-joik-chained-place-tag", "fa je fe ko'a broda"),
            ("cehe-stays-a-cehe-termset", "ko'a ce'e ko'e broda"),
            (
                "error-after-leading-free-modifier",
                "sei mi broda se'u su'i re",
            ),
            ("error-at-last-token", "mi klama ku"),
            ("error-at-paragraph-end", "mi broda .e"),
        ];
        let mut passed_ids = Vec::new();
        let mut gates = Vec::new();
        for (id, sample) in SAMPLES {
            let old_source = format!("mi klama\nni'o\n{sample}\nni'o\nmi ku i do");
            let new_source = format!("mi klama\nni'o\n{sample} ui\nni'o\nmi ku i do");
            let confirmed = DocumentSnapshot::new(old_source, 1);
            let prepared =
                prepare_uncancelled(Some(&confirmed), LineIndex::new(Arc::from(new_source)), 2);
            gates.push((id, prepared.gate()));
            if prepared.gate() == IncrementalDiagnosticGate::Passed {
                passed_ids.push(id);
                assert_provisional_matches_confirmation(prepared);
            }
        }
        // A sample passes when its diagnostics stay inside its paragraph, it carries no local
        // experimental warning, and the paragraph parse has no error at its end. Each sample is
        // the second paragraph, so the paragraph parse starts at its NIhO, from the rule that
        // the text uses for NIhO-led paragraphs. An error at any position inside the paragraph,
        // also at its last token (`error-at-last-token`), then lists the same expectations as
        // in the document parse.
        //
        // Seven samples do not pass. `fa-joik-chained-place-tag` takes the FA tag chain with its
        // local `experimental-fa-as-tag` warning before a later error, and the gate must be
        // conservative about it. `error-at-paragraph-end` ends before its required sumti, so the
        // document parse fails at the next NIhO, and the paragraph parse at its end of input.
        // Since the recovery frame ranks of #979, five more do not pass. The document recovery
        // of `bare-mex-fragment` and `error-after-leading-free-modifier` reports a second error
        // at the next NIhO. The document recovery of `xi-mex-free-with-statement-terms`
        // (`experimental-vuhu-connective`), `connectorless-bo-term` and
        // `connectorless-bo-sumti-tagged` (`experimental-term-bo-connection`) takes an
        // experimental construct, whose warning the gate refuses before a later error.
        assert_eq!(
            passed_ids,
            [
                "i-connected-relative-body",
                "ke-bridi-tail",
                "nary-forethought-statement",
                "i-connected-abstraction-body",
                "trailing-operator-mex-quantifier",
                "nary-gek-termset",
                "connectorless-bo-sumti",
                "jai-term-explicit-ku",
                "jai-selbri-not-term",
                "cehe-stays-a-cehe-termset",
                "error-at-last-token",
            ]
        );
        // The document error of `error-at-paragraph-end` is at the next NIhO, and its context
        // label starts inside the paragraph, so the cross-paragraph condition fails the gate
        // before the paragraph parse runs. Without that label, the end-of-input error of the
        // paragraph parse fails it (`ParagraphEndError`).
        assert!(
            gates.contains(&(
                "error-at-paragraph-end",
                IncrementalDiagnosticGate::CrossParagraphDiagnostic
            )),
            "{gates:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn paragraph_parse_contexts_match_confirmation() {
        // Each case edits a paragraph with an error at its first token. The paragraph parse
        // starts from the text rule for the first paragraph (also when the text starts with
        // NIhO), and from the NIhO run otherwise (also after `.i`).
        //
        // The paragraph is `ku mi`. With `su'i re`, recovery of the first case reports a second
        // error at the next NIhO since #979, so the gate refuses it.
        let cases = [
            ("first-paragraph", "ku mi\nni'o\nmi klama"),
            ("text-starts-with-niho", "ni'o ku mi\nni'o\nmi klama"),
            ("niho-after-i", "mi klama .i ni'o ku mi\nni'o\nmi klama"),
        ];
        for (name, old_source) in cases {
            let prepared = prepare_replacement(old_source, "ku mi", "ku mi ui");
            assert_eq!(prepared.gate(), IncrementalDiagnosticGate::Passed, "{name}");
            assert_provisional_matches_confirmation(prepared);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_provisional_work() {
        let old_source = format!(
            "{}do cadzu\nni'o\nmi ku i do",
            "mi klama\nni'o\n".repeat(20),
        );
        // The confirmed document recorded 1 trial, 16,316 recovery stores, and 52,055 syntax stores.
        // The trial cap is 2 times that count, which is 2.
        // One extra trial fails a correct recovery that adds a trial.
        // The store caps are 3 times those counts, which are 48,948 and 156,165.
        // The caps are installed before this parse.
        // The charge panics inside the walk when a count passes its cap.
        let snapshot_run = jbotci_syntax::with_parser_work_budget(
            jbotci_syntax::ParserWorkBudget {
                trials: Some(2),
                recovery_memo_stores: Some(48_948),
                syntax_memo_stores: Some(156_165),
            },
            || DocumentSnapshot::new(old_source.clone(), 1),
        );
        let jbotci_syntax::ParserWorkRun {
            result: confirmed,
            work: snapshot_work,
        } = snapshot_run;
        assert!(
            snapshot_work.trials > 0,
            "the confirmed snapshot recorded no trials"
        );
        assert!(
            snapshot_work.recovery_memo_stores > 0,
            "the confirmed snapshot recorded no recovery stores"
        );
        assert!(
            snapshot_work.syntax_memo_stores > 0,
            "the confirmed snapshot recorded no syntax stores"
        );
        let new_source = old_source.replacen("do cadzu", "do cadzu le zarci", 1);
        // This edit recorded no recovery trials and no recovery stores.
        // A cap of 0 fails a correct parse that adds one trial.
        // Those two counters stay uncapped.
        // The syntax cap is installed before the paragraph parse.
        // The charge panics inside the walk when the store count passes it.
        let prepare_run = jbotci_syntax::with_parser_work_budget(
            jbotci_syntax::ParserWorkBudget {
                trials: None,
                recovery_memo_stores: None,
                syntax_memo_stores: Some(3_441),
            },
            || prepare_uncancelled(Some(&confirmed), LineIndex::new(Arc::from(new_source)), 2),
        );
        let jbotci_syntax::ParserWorkRun {
            result: prepared,
            work,
        } = prepare_run;
        // This edit recorded 1,147 syntax memo stores.
        // Two times that paragraph count is 2,294.
        // A strict parse of the same edited document recorded 17,066 syntax stores.
        // That parse stops at the first error.
        // The cap is 3 times the paragraph count, which is 3,441.
        // 3,441 is above 2,294 and below 17,066.
        // A parse of the whole word list from this paragraph rule recorded 4 stores.
        // The floor is 100. That is above that failed parse.
        // These checks run before the gate, so the wrong slice fails here.
        assert!(
            work.syntax_memo_stores >= 100,
            "provisional syntax stores {} are under the floor of 100",
            work.syntax_memo_stores
        );
        assert_eq!(
            prepared.gate(),
            IncrementalDiagnosticGate::Passed,
            "syntax memo stores {}",
            work.syntax_memo_stores
        );
        // The confirmation parse recorded 1 trial, 16,682 recovery stores, and 53,198 syntax stores.
        // The trial cap is 2 times that count, which is 2.
        // The store caps are 3 times those counts, which are 50,046 and 159,594.
        // The caps are installed before this parse.
        let confirm_run = jbotci_syntax::with_parser_work_budget(
            jbotci_syntax::ParserWorkBudget {
                trials: Some(2),
                recovery_memo_stores: Some(50_046),
                syntax_memo_stores: Some(159_594),
            },
            || assert_provisional_matches_confirmation(prepared),
        );
        let jbotci_syntax::ParserWorkRun {
            result: _confirmed_match,
            work: confirm_work,
        } = confirm_run;
        assert!(
            confirm_work.trials > 0,
            "the confirmation parse recorded no trials"
        );
        assert!(
            confirm_work.recovery_memo_stores > 0,
            "the confirmation parse recorded no recovery stores"
        );
        assert!(
            confirm_work.syntax_memo_stores > 0,
            "the confirmation parse recorded no syntax stores"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn provisional_diagnostics_stay_within_work_budget() {
        assert_provisional_work();
    }

    #[test]
    #[ignore = "requires an external reference document and explicit edit fragments"]
    #[requires(true)]
    #[ensures(true)]
    fn report_external_reference_document_timings() {
        let path = std::env::var("JBOTCI_INCREMENTAL_REFERENCE_DOCUMENT")
            .expect("set JBOTCI_INCREMENTAL_REFERENCE_DOCUMENT");
        let old_fragment = std::env::var("JBOTCI_INCREMENTAL_REFERENCE_OLD")
            .expect("set JBOTCI_INCREMENTAL_REFERENCE_OLD");
        let new_fragment = std::env::var("JBOTCI_INCREMENTAL_REFERENCE_NEW")
            .expect("set JBOTCI_INCREMENTAL_REFERENCE_NEW");
        let source = std::fs::read_to_string(path).expect("read external reference document");
        assert_eq!(
            source.matches(&old_fragment).count(),
            1,
            "the measured edit must identify exactly one source fragment",
        );

        let first_open_started = Instant::now();
        let confirmed = DocumentSnapshot::new(source.clone(), 1);
        let first_open = first_open_started.elapsed();
        let edited = source.replacen(&old_fragment, &new_fragment, 1);
        let prepared = prepare_uncancelled(Some(&confirmed), LineIndex::new(Arc::from(edited)), 2);
        let timings = prepared.timings();
        assert_eq!(prepared.gate(), IncrementalDiagnosticGate::Passed);
        // The reference document is supplied by the caller.
        // This probe prints the time. It does not fail on a fixed ceiling.
        // The synthetic document above carries the work budget.
        let confirmation_started = Instant::now();
        assert_provisional_matches_confirmation(prepared);
        let confirmation = confirmation_started.elapsed();

        eprintln!(
            "reference-bytes={} morphology={:?} edit-to-provisional={:?} confirmation={:?} first-open={:?}",
            source.len(),
            timings.morphology,
            timings
                .provisional
                .expect("gate pass records provisional time"),
            confirmation,
            first_open,
        );
    }
}
