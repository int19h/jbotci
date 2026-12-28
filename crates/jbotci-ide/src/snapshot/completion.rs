use std::{
    collections::{BTreeMap, BTreeSet},
    ops::{Range, RangeInclusive},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, expensive_invariant, invariant, new, requires};
use jbotci_dictionary::{Dictionary, LookupKey, LookupPrefix, WordType, normalize_lookup_query};
use jbotci_morphology::{
    Cmavo, LexicalAttempt, LexicalAttemptQuote, MorphologyError, NodeRef as MorphologyNodeRef,
    Selmaho, TreeNode as MorphologyTreeNode, ValsiAnalysisStatus, ValsiCategory,
    ValsiClassification, ValsiUnit, ValsiUnitData, Word, WordKind, WordLike, WordLikeData,
    analyze_valsi, awaits_next_unit, display_source_at, is_digit_sequence_point,
    is_separator_character, is_word_forming_character, segment_words_with_modifiers_recovered,
};
use jbotci_output::render_vlacku_cards_markdown;
use jbotci_search::vlacku::dictionary_entry_card;
use jbotci_source::SourceSpan;
use jbotci_syntax::{
    ContinuationError, ParseOptions, SyntaxExpectation, SyntaxExpectationReason,
    SyntaxExpectationReasonData, SyntaxExpectedToken, SyntaxExpectedTokenData, SyntaxWordCategory,
    expected_continuations, expected_continuations_with_time_limit,
};
use jbotci_tree::TreeVisitor;

use super::DocumentSnapshot;
use crate::line_index::TextOffsets;

mod tree_context;

use tree_context::{OpenConstructCandidate, TreeCompletionContext};

/// Transport-neutral completion classification.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionKind {
    Brivla,
    ProSumti,
    LetterWord,
    Cmavo,
    Cmevla,
    Terminator,
}

/// Which cursor interpretation produced a completion candidate.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionInterpretation {
    Continue,
    Extend,
}

/// Grammar source that produced a candidate.
///
/// This remains part of the result even when multiple expectations expand to
/// the same spelling. For example, `i` is both a BY letter word and the I
/// statement separator; callers must be able to distinguish those meanings.
#[invariant(::Expected { token } => !token.summary_text().is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
pub enum CompletionProvenance {
    Expected { token: SyntaxExpectedToken },
    GrammarUnavailable,
    UnfilteredQuote,
}

// Timeout results retain morphology candidates and explicitly report incomplete grammar.
pub const COMPLETION_GRAMMAR_TIME_LIMIT: Duration = Duration::from_secs(1);

/// Why a completion list cannot claim complete grammar filtering.
#[invariant(::Grammar => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CompletionIncompleteReason {
    Grammar { cause: ContinuationError },
    Cancelled,
}

/// Callers must handle completeness before they can consume the candidates.
/// No iterator or list conversion discards that distinction.
#[invariant(::Complete { items } => items.windows(2).all(|pair| completion_sort_key(&pair[0]) <= completion_sort_key(&pair[1])) && items.iter().all(|item| !matches!(item.provenance.as_data(), data!(CompletionProvenance::GrammarUnavailable))))]
#[invariant(::Incomplete { items, reason } => items.windows(2).all(|pair| completion_sort_key(&pair[0]) <= completion_sort_key(&pair[1])) && (*reason != CompletionIncompleteReason::Cancelled || items.is_empty()))]
#[must_use]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionResult {
    Complete {
        items: Vec<CompletionItem>,
    },
    Incomplete {
        items: Vec<CompletionItem>,
        reason: CompletionIncompleteReason,
    },
}

#[requires(true)]
#[ensures(matches!(ret.as_data(), data!(CompletionResult::Incomplete { items, reason }) if items.is_empty() && *reason == CompletionIncompleteReason::Cancelled))]
fn cancelled_completion() -> CompletionResult {
    new!(CompletionResult::Incomplete {
        items: Vec::new(),
        reason: CompletionIncompleteReason::Cancelled,
    })
}

/// Cooperative cancellation shared with a completion worker.
#[invariant(true)]
#[derive(Debug, Clone, Default)]
pub struct CompletionCancellationToken {
    cancelled: Arc<AtomicBool>,
}

impl CompletionCancellationToken {
    /// Create a live completion cancellation token.
    #[requires(true)]
    #[ensures(!ret.is_cancelled())]
    pub fn new() -> Self {
        Self::default()
    }

    /// Request cancellation of every completion sharing this token.
    #[requires(true)]
    #[ensures(self.is_cancelled())]
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Return whether cancellation has been requested.
    #[requires(true)]
    #[ensures(true)]
    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Relaxed)
    }
}

impl CompletionInterpretation {
    #[requires(true)]
    #[ensures(ret <= 1)]
    pub const fn sort_rank(self) -> u8 {
        match self {
            Self::Continue => 0,
            Self::Extend => 1,
        }
    }
}

/// Opaque dictionary/morphology key retained for lazy documentation resolution.
#[invariant(!word.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionDocumentationHandle {
    word: String,
}

impl CompletionDocumentationHandle {
    #[requires(!word.is_empty())]
    #[ensures(true)]
    pub fn new(word: String) -> Self {
        new!(CompletionDocumentationHandle { word })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn word(&self) -> &str {
        &self.word
    }
}

/// One completion candidate in document source coordinates.
#[invariant(!label.is_empty())]
#[invariant(!replacement_text.is_empty())]
#[invariant(replacement_text == label || replacement_text.strip_prefix(' ').is_some_and(|text| text == label.as_str()))]
#[invariant(replacement_span.byte_start <= replacement_span.byte_end)]
#[invariant(replacement_span.char_start <= replacement_span.char_end)]
#[expensive_invariant(*lookup_key == LookupKey::from_stored(label), "the key is the stored-text key of the label")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    pub label: String,
    pub replacement_text: String,
    pub kind: CompletionKind,
    pub interpretation: CompletionInterpretation,
    pub provenance: CompletionProvenance,
    pub reason: SyntaxExpectationReason,
    pub replacement_span: SourceSpan,
    pub short_gloss: Option<String>,
    pub documentation: CompletionDocumentationHandle,
    pub document_local: bool,
    pub preselect: bool,
    suffix_consistent: bool,
    /// The stored-text key of `label`, made once when the item is added, so
    /// the gloss lookup and the preselect test do not key the label again.
    lookup_key: LookupKey,
}

impl CompletionItem {
    #[requires(true)]
    #[ensures(ret <= 2)]
    pub fn reason_sort_rank(&self) -> u8 {
        reason_sort_rank(&self.reason)
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CursorCompletionContext {
    Grammar,
    UnfilteredQuotedWord,
    UnfilteredQuotedWords,
}

/// One place where completion may edit the document.
///
/// The prefix is the text from the start of the target through the cursor.
/// A Continue insertion has an empty prefix and a zero-length span.
#[invariant(span.byte_start <= *prefix_byte_end && *prefix_byte_end <= span.byte_end)]
#[invariant(span.char_start <= *prefix_char_end && *prefix_char_end <= span.char_end)]
#[invariant(*interpretation != CompletionInterpretation::Continue || (*prefix_byte_end == span.byte_start && *prefix_char_end == span.char_start))]
#[invariant(span.byte_start != span.byte_end || (span.char_start == span.char_end && *interpretation == CompletionInterpretation::Continue))]
#[invariant(!*after_word || (*interpretation == CompletionInterpretation::Continue && span.byte_start == span.byte_end && span.char_start == span.char_end))]
#[invariant(current_word.as_ref().is_none_or(|word| !word.is_empty() && span.byte_start < span.byte_end))]
#[derive(Debug, Clone)]
struct CompletionCut {
    interpretation: CompletionInterpretation,
    span: SourceSpan,
    prefix_byte_end: usize,
    prefix_char_end: usize,
    /// True only for the insertion after a finished word, including a digit.
    after_word: bool,
    context: CursorCompletionContext,
    current_word: Option<String>,
}

/// One morphology word inside a separator-bounded completion run.
#[invariant(!canonical.is_empty())]
#[invariant(byte_start < byte_end && char_start < char_end)]
#[derive(Debug, Clone)]
struct CompletionRunUnit {
    canonical: String,
    byte_start: usize,
    byte_end: usize,
    char_start: usize,
    char_end: usize,
}

/// The separator-bounded source run that an edit can touch.
///
/// A comma is not a break, so it stays inside the run with the words around it.
/// `lexical` is true after a successful lexical read. A failed read leaves `units` empty.
#[invariant(byte_start <= byte_end && char_start <= char_end)]
#[invariant(self.lexical || self.units.is_empty())]
#[expensive_invariant(units.windows(2).all(|pair| pair[0].byte_end <= pair[1].byte_start))]
#[expensive_invariant(self.units.iter().all(|unit| {
    self.byte_start <= unit.byte_start
        && unit.byte_end <= self.byte_end
        && self.char_start <= unit.char_start
        && unit.char_end <= self.char_end
}))]
#[derive(Debug, Clone)]
struct CompletionRun {
    byte_start: usize,
    byte_end: usize,
    char_start: usize,
    char_end: usize,
    lexical: bool,
    units: Vec<CompletionRunUnit>,
}

// This short-lived context captures the immutable facts shared by one
// cursor interpretation. Candidate accumulation remains an explicit mutable
// parameter, so the validated wrapper never needs interior mutation.
#[invariant(replacement_span.byte_end <= snapshot.text.len())]
#[invariant(replacement_span.char_end <= snapshot.line_index.char_len())]
#[invariant(run.byte_start <= replacement_span.byte_start && replacement_span.byte_end <= run.byte_end)]
#[invariant(run.char_start <= replacement_span.char_start && replacement_span.char_end <= run.char_end)]
#[invariant(run.byte_end <= snapshot.text.len())]
#[invariant(run.char_end <= snapshot.line_index.char_len())]
#[invariant(!*insert_leading_space || (*interpretation == CompletionInterpretation::Continue && replacement_span.byte_start == replacement_span.byte_end && replacement_span.char_start == replacement_span.char_end))]
struct CompletionContext<'snapshot, 'dictionary, 'entries, 'cancellation> {
    snapshot: &'snapshot DocumentSnapshot,
    dictionary: &'dictionary Dictionary<'entries>,
    document_cmevla: &'snapshot BTreeSet<String>,
    document_words: &'snapshot BTreeSet<String>,
    cancellation: &'cancellation CompletionCancellationToken,
    interpretation: CompletionInterpretation,
    replacement_span: SourceSpan,
    /// Morphology words in the separator-bounded run that contains the edit.
    /// Commas stay inside the run. The candidate filter reads this once.
    run: CompletionRun,
    insert_leading_space: bool,
    /// The prefix key of the text before the cursor, or `None` when the
    /// prefix has a character that a lookup rejects, so that no dictionary
    /// word starts with it. A last unit that still waits for a partner, such
    /// as a bare U+ED8B, does not make the prefix invalid.
    normalized_prefix: Option<LookupPrefix>,
    suffix_consistent_labels: BTreeSet<String>,
}

#[invariant(true)]
struct CompletionDocumentWords {
    words: BTreeSet<String>,
    names: BTreeSet<String>,
}

impl<'tree> TreeVisitor<'tree> for CompletionDocumentWords {
    type Node = MorphologyNodeRef<'tree>;
    type Atom = jbotci_morphology::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(self.words.len() >= old(self.words.len()) && self.names.len() >= old(self.names.len()))]
    fn enter_node(&mut self, node: Self::Node) {
        match node {
            MorphologyNodeRef::WordCmevla(word) => {
                let canonical = word.canonical_phonemes();
                self.names.insert(canonical.clone());
                self.words.insert(canonical);
            }
            MorphologyNodeRef::WordCmavo(word)
            | MorphologyNodeRef::WordGismu(word)
            | MorphologyNodeRef::WordLujvo(word)
            | MorphologyNodeRef::WordFuhivla(word) => {
                self.words.insert(word.canonical_phonemes());
            }
            _ => {}
        }
    }
}

#[invariant(true)]
struct CompletionWordCollector<'tree> {
    cursor: usize,
    best: Option<&'tree Word>,
    starts_word: bool,
    hidden: bool,
    hidden_gap: bool,
    quoted_word: Option<&'tree SourceSpan>,
    quoted_word_gap: bool,
    quoted_words: Option<RangeInclusive<usize>>,
}

impl<'tree> TreeVisitor<'tree> for CompletionWordCollector<'tree> {
    type Node = MorphologyNodeRef<'tree>;
    type Atom = jbotci_morphology::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(!old(self.starts_word) || self.starts_word)]
    fn enter_node(&mut self, node: Self::Node) {
        match node {
            MorphologyNodeRef::WordCmavo(word)
            | MorphologyNodeRef::WordGismu(word)
            | MorphologyNodeRef::WordLujvo(word)
            | MorphologyNodeRef::WordFuhivla(word)
            | MorphologyNodeRef::WordCmevla(word) => self.record_word(word),
            MorphologyNodeRef::WordLikeDelimitedNonLojbanQuote(word) => {
                if let data!(WordLike::DelimitedNonLojbanQuote {
                    opening_delimiter,
                    quoted_text,
                    closing_delimiter,
                    ..
                }) = word.as_data()
                {
                    let payload = &quoted_text.span;
                    self.hidden |= (opening_delimiter.span().char_end
                        ..closing_delimiter.span().char_start)
                        .contains(&self.cursor)
                        || (payload.char_start..=payload.char_end).contains(&self.cursor);
                }
            }
            MorphologyNodeRef::WordLikeDelimitedWordQuote(word) => {
                if let data!(WordLike::DelimitedWordQuote {
                    marker,
                    quoted_text
                }) = word.as_data()
                {
                    let payload = &quoted_text.span;
                    self.hidden |= (payload.char_start..=payload.char_end).contains(&self.cursor);
                    self.hidden_gap |=
                        (marker.span().char_end..payload.char_start).contains(&self.cursor);
                }
            }
            MorphologyNodeRef::WordLikeQuotedWord(quote)
            | MorphologyNodeRef::WordLikeSelmahoQuotedWord(quote) => {
                if let data!(WordLike::QuotedWord { zo: marker, word })
                | data!(WordLike::SelmahoQuotedWord {
                    mahoi: marker,
                    word
                }) = quote.as_data()
                {
                    let quoted = word.span();
                    if (quoted.char_start..=quoted.char_end).contains(&self.cursor) {
                        self.quoted_word = Some(quoted);
                    }
                    self.quoted_word_gap |=
                        (marker.span().char_end..=quoted.char_start).contains(&self.cursor);
                }
            }
            MorphologyNodeRef::WordLikeQuotedWords(word) => {
                if let data!(WordLike::QuotedWords { lohu, lehu, .. }) = word.as_data() {
                    self.record_quoted_words(lohu.span().char_end..=lehu.span().char_start);
                }
            }
            MorphologyNodeRef::WordLikeReplacementQuote(word) => {
                if let data!(WordLike::ReplacementQuote { runs, lehai }) = word.as_data()
                    && let Some(run) = runs.first()
                {
                    self.record_quoted_words(run.marker.span().char_end..=lehai.span().char_start);
                }
            }
            _ => {}
        }
    }
}

impl<'tree> CompletionWordCollector<'tree> {
    #[requires(true)]
    #[ensures(ret.cursor == cursor)]
    fn read(words: &'tree [WordLike], cursor: usize) -> Self {
        let mut source = Self {
            cursor,
            best: None,
            starts_word: false,
            hidden: false,
            hidden_gap: false,
            quoted_word: None,
            quoted_word_gap: false,
            quoted_words: None,
        };
        for word in words {
            word.visit_in_order(&mut source);
        }
        source
    }

    #[requires(true)]
    #[ensures(!old(self.starts_word) || self.starts_word)]
    fn record_word(&mut self, word: &'tree Word) {
        let span = word.span();
        self.starts_word |= span.char_start == self.cursor;
        if (span.char_start..=span.char_end).contains(&self.cursor)
            && self.best.is_none_or(|best| {
                touching_word_rank(span, self.cursor) < touching_word_rank(best.span(), self.cursor)
            })
        {
            self.best = Some(word);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn record_quoted_words(&mut self, range: RangeInclusive<usize>) {
        if range.contains(&self.cursor) {
            self.quoted_words = Some(range);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn context_for(&self, span: &SourceSpan) -> CursorCompletionContext {
        let empty = span.char_start == span.char_end;
        if (empty && self.quoted_word_gap)
            || (!empty
                && self.quoted_word.is_some_and(|word| {
                    word.char_start <= span.char_start && span.char_end <= word.char_end
                }))
        {
            CursorCompletionContext::UnfilteredQuotedWord
        } else if self
            .quoted_words
            .as_ref()
            .is_some_and(|range| range.contains(&span.char_start) && range.contains(&span.char_end))
        {
            CursorCompletionContext::UnfilteredQuotedWords
        } else {
            CursorCompletionContext::Grammar
        }
    }
}

/// Prefer the interior of a word, then the end, then the start.
#[requires(span.char_start <= cursor && cursor <= span.char_end)]
#[ensures(true)]
fn touching_word_rank(span: &SourceSpan, cursor: usize) -> (bool, bool, usize) {
    (
        span.char_start == cursor,
        span.char_end == cursor,
        span.byte_len(),
    )
}

#[invariant(true)]
struct CompletionEvidence {
    target: Option<CompletionCut>,
    position_known: bool,
    starts_word: bool,
    hidden: bool,
    hidden_gap: bool,
    gap_context: CursorCompletionContext,
}

impl CompletionEvidence {
    #[requires(candidate.span.byte_len() > 0)]
    #[requires(self.target.as_ref().is_none_or(|cut| cut.prefix_char_end == candidate.prefix_char_end))]
    #[ensures(self.target.is_some())]
    fn consider(&mut self, candidate: CompletionCut) {
        let cursor = candidate.prefix_char_end;
        if self.target.as_ref().is_none_or(|best| {
            touching_word_rank(&candidate.span, cursor) < touching_word_rank(&best.span, cursor)
        }) {
            self.target = Some(candidate);
        }
    }

    #[requires(span.byte_start < span.byte_end && span.byte_start <= cursor.byte && cursor.byte <= span.byte_end)]
    #[requires(span.char_start < span.char_end && span.char_start <= cursor.char && cursor.char <= span.char_end)]
    #[requires(span.byte_end <= snapshot.text.len() && span.char_end <= snapshot.line_index.char_len())]
    #[requires((span.byte_start == cursor.byte) == (span.char_start == cursor.char))]
    #[requires(!spelling.is_empty())]
    #[ensures(self.target.is_some())]
    #[ensures(!old(self.starts_word) || self.starts_word)]
    fn consider_word(
        &mut self,
        snapshot: &DocumentSnapshot,
        cursor: TextOffsets,
        span: SourceSpan,
        context: CursorCompletionContext,
        spelling: String,
    ) {
        let candidate = if span.char_start == cursor.char {
            self.starts_word = true;
            snapshot.continue_cut(span, false, context, Some(spelling))
        } else {
            snapshot.extend_cut(span, cursor, context, Some(spelling))
        };
        self.consider(candidate);
    }

    #[requires(source.cursor == cursor.char && gap.char_start == cursor.char && gap.char_end == cursor.char)]
    #[ensures(!old(self.starts_word) || self.starts_word)]
    fn observe(
        &mut self,
        snapshot: &DocumentSnapshot,
        cursor: TextOffsets,
        gap: &SourceSpan,
        source: &CompletionWordCollector<'_>,
    ) {
        self.position_known |= source.quoted_word_gap || source.quoted_words.is_some();
        self.hidden |= source.hidden;
        self.hidden_gap |= source.hidden_gap;
        self.starts_word |= source.starts_word;
        if self.gap_context == CursorCompletionContext::Grammar {
            self.gap_context = source.context_for(gap);
        }
        if let Some(word) = source.best {
            self.consider_word(
                snapshot,
                cursor,
                word.span().clone(),
                source.context_for(word.span()),
                word.canonical_phonemes(),
            );
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn append_word_unit(word: &Word, units: &mut Vec<CompletionRunUnit>) {
    let span = word.span();
    units.push(new!(CompletionRunUnit {
        canonical: word.canonical_phonemes(),
        byte_start: span.byte_start,
        byte_end: span.byte_end,
        char_start: span.char_start,
        char_end: span.char_end,
    }));
}

/// A Y letter word is the letter `y` and the cmavo `bu`.
/// The join compares those two spans.
#[requires(true)]
#[ensures(units.len() >= old(units.len()))]
fn append_flattened_unit(unit: &ValsiUnit, units: &mut Vec<CompletionRunUnit>) {
    match unit.as_data() {
        data!(ValsiUnit::PlainWord(word)) => append_word_unit(word, units),
        data!(ValsiUnit::Hesitation { phonemes, span }) => {
            units.push(new!(CompletionRunUnit {
                canonical: phonemes.as_str().to_owned(),
                byte_start: span.byte_start,
                byte_end: span.byte_end,
                char_start: span.char_start,
                char_end: span.char_end,
            }));
        }
        data!(ValsiUnit::YLetterWord { word, .. }) => {
            let data!(WordLike::LerfuWord { base, bu }) = word.as_data() else {
                unreachable!("a Y letter word carries a lerfu word");
            };
            let y = base.bare_word().expect("a Y letter word has a bare base");
            append_word_unit(y, units);
            append_word_unit(&bu, units);
        }
    }
}

/// Read one slice before word operations.
/// `None` means the read failed. An empty list is a successful read with no words.
#[requires(true)]
#[ensures(true)]
fn lexical_completion_units(slice: &str) -> Option<Vec<CompletionRunUnit>> {
    let analysis = analyze_valsi(slice);
    match analysis.result.status {
        ValsiAnalysisStatus::Invalid | ValsiAnalysisStatus::Interrupted => None,
        ValsiAnalysisStatus::Valid => {
            let unit = analysis
                .result
                .word
                .as_ref()
                .expect("a valid analysis has one unit");
            let mut units = Vec::new();
            append_flattened_unit(unit, &mut units);
            Some(units)
        }
        ValsiAnalysisStatus::NotSingleWord => {
            let mut units = Vec::new();
            for unit in &analysis.result.words {
                append_flattened_unit(unit, &mut units);
            }
            Some(units)
        }
    }
}

/// The label is one lexical unit that covers the whole label.
/// A Y letter word then splits into `y` and `bu`.
#[requires(!label.is_empty())]
#[ensures(true)]
fn label_completion_units(label: &str) -> Option<Vec<CompletionRunUnit>> {
    let analysis = analyze_valsi(label);
    if !analysis.result.is_valid() {
        return None;
    }
    let unit = analysis
        .result
        .word
        .as_ref()
        .expect("a valid analysis has one unit");
    let span = unit.span();
    if span.byte_start != 0
        || span.byte_end != label.len()
        || span.char_start != 0
        || span.char_end != label.chars().count()
    {
        return None;
    }
    let mut units = Vec::new();
    append_flattened_unit(unit, &mut units);
    if units.is_empty() {
        return None;
    }
    Some(units)
}

#[requires(true)]
#[ensures(true)]
fn offset_run_unit(
    unit: &CompletionRunUnit,
    byte_delta: isize,
    char_delta: isize,
) -> Option<CompletionRunUnit> {
    let byte_start = usize::try_from(unit.byte_start as isize + byte_delta).ok()?;
    let byte_end = usize::try_from(unit.byte_end as isize + byte_delta).ok()?;
    let char_start = usize::try_from(unit.char_start as isize + char_delta).ok()?;
    let char_end = usize::try_from(unit.char_end as isize + char_delta).ok()?;
    if byte_start >= byte_end || char_start >= char_end {
        return None;
    }
    Some(new!(CompletionRunUnit {
        canonical: unit.canonical.clone(),
        byte_start,
        byte_end,
        char_start,
        char_end,
    }))
}

impl DocumentSnapshot {
    /// Return grammar- and morphology-filtered completions at `char_offset`.
    ///
    /// The line index maps the cursor. The edit replaces the morphology word
    /// at the cursor, or it inserts at a gap. A finished word before a break
    /// also offers a new word after one space.
    #[requires(true)]
    #[ensures(true)]
    pub fn completions(&self, char_offset: usize) -> CompletionResult {
        self.completions_cancellable(char_offset, &CompletionCancellationToken::new())
    }

    /// Return completions while cooperatively observing `cancellation`.
    #[requires(true)]
    #[ensures(true)]
    pub fn completions_cancellable(
        &self,
        char_offset: usize,
        cancellation: &CompletionCancellationToken,
    ) -> CompletionResult {
        self.completions_with_grammar_time_limit_and_cancellation(
            char_offset,
            Some(COMPLETION_GRAMMAR_TIME_LIMIT),
            cancellation,
        )
    }

    /// Use `None` for an untimed query and `Some(Duration::ZERO)` for immediate timeout.
    #[requires(true)]
    #[ensures(true)]
    pub fn completions_with_grammar_time_limit(
        &self,
        char_offset: usize,
        grammar_time_limit: Option<Duration>,
    ) -> CompletionResult {
        self.completions_with_grammar_time_limit_and_cancellation(
            char_offset,
            grammar_time_limit,
            &CompletionCancellationToken::new(),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn completions_with_grammar_time_limit_and_cancellation(
        &self,
        char_offset: usize,
        grammar_time_limit: Option<Duration>,
        cancellation: &CompletionCancellationToken,
    ) -> CompletionResult {
        if cancellation.is_cancelled() {
            return cancelled_completion();
        }
        let cursor = self.line_index.offsets_for_char(char_offset);
        let cuts = self.completion_cuts(cursor);
        if cuts.is_empty() {
            return new!(CompletionResult::Complete { items: Vec::new() });
        }
        let preselect = &cuts[0];
        let document = self.completion_document_words();
        let dictionary = jbotci_dictionary_data::english();
        let mut items = BTreeMap::new();
        let mut incomplete = None;

        for cut in &cuts {
            if cancellation.is_cancelled() {
                return cancelled_completion();
            }
            let unavailable = self.add_completion_interpretation(
                dictionary,
                &document.names,
                &document.words,
                cut,
                grammar_time_limit,
                cancellation,
                &mut items,
            );
            incomplete = incomplete.or(unavailable);
        }

        if cancellation.is_cancelled() {
            return cancelled_completion();
        }

        let short_glosses = {
            // The labels are dictionary words and cmavo, which use the
            // stored-text key that `add_candidate` made.
            let labels = items
                .values()
                .map(|item| &item.lookup_key)
                .collect::<Vec<_>>();
            dictionary.first_gloss_keywords_for_words(&labels)
        };
        if cancellation.is_cancelled() {
            return cancelled_completion();
        }
        let mut result = items
            .into_values()
            .zip(short_glosses)
            .map(|(item, short_gloss)| {
                item.with_data(data! {
                    short_gloss: short_gloss.map(str::to_owned),
                })
            })
            .collect::<Vec<_>>();
        result.sort_by(|left, right| completion_sort_key(left).cmp(&completion_sort_key(right)));
        let mut preselected = false;
        let items = result
            .into_iter()
            .map(|item| {
                let should_preselect = !preselected
                    && item.replacement_span == preselect.span
                    && preselect
                        .current_word
                        .as_ref()
                        .is_some_and(|current| item.lookup_key.as_str() == current.as_str());
                if should_preselect {
                    preselected = true;
                    item.with_data(data! { preselect: true })
                } else {
                    item
                }
            })
            .collect();
        match incomplete {
            None => new!(CompletionResult::Complete { items }),
            Some(cause) => new!(CompletionResult::Incomplete {
                items,
                reason: CompletionIncompleteReason::Grammar { cause },
            }),
        }
    }

    #[requires(true)]
    #[expensive_ensures(ret.names.is_subset(&ret.words) && ret.words.iter().all(|word| !word.is_empty()))]
    fn completion_document_words(&self) -> CompletionDocumentWords {
        let mut collector = CompletionDocumentWords {
            words: BTreeSet::new(),
            names: BTreeSet::new(),
        };
        for word in &self.words.words {
            word.visit_in_order(&mut collector);
        }
        collector
    }

    #[requires(span.byte_start <= cursor.byte && cursor.byte <= span.byte_end)]
    #[requires(span.char_start <= cursor.char && cursor.char <= span.char_end)]
    #[ensures(ret.prefix_byte_end == cursor.byte && ret.prefix_char_end == cursor.char)]
    #[ensures(ret.interpretation == CompletionInterpretation::Extend && !ret.after_word)]
    fn extend_cut(
        &self,
        span: SourceSpan,
        cursor: TextOffsets,
        context: CursorCompletionContext,
        current_word: Option<String>,
    ) -> CompletionCut {
        new!(CompletionCut {
            interpretation: CompletionInterpretation::Extend,
            span,
            prefix_byte_end: cursor.byte,
            prefix_char_end: cursor.char,
            after_word: false,
            context,
            current_word,
        })
    }

    #[requires(span.byte_end <= self.text.len() && span.char_end <= self.line_index.char_len())]
    #[requires(!after_word || span.byte_start == span.byte_end)]
    #[ensures(ret.prefix_byte_end == ret.span.byte_start && ret.prefix_char_end == ret.span.char_start)]
    #[ensures(ret.interpretation == CompletionInterpretation::Continue && ret.after_word == after_word)]
    fn continue_cut(
        &self,
        span: SourceSpan,
        after_word: bool,
        context: CursorCompletionContext,
        current_word: Option<String>,
    ) -> CompletionCut {
        let prefix_byte_end = span.byte_start;
        let prefix_char_end = span.char_start;
        new!(CompletionCut {
            interpretation: CompletionInterpretation::Continue,
            span,
            prefix_byte_end,
            prefix_char_end,
            after_word,
            context,
            current_word,
        })
    }

    #[requires(cursor.byte <= self.text.len() && cursor.char <= self.line_index.char_len())]
    #[ensures(ret.byte_start == cursor.byte && ret.byte_end == cursor.byte)]
    #[ensures(ret.char_start == cursor.char && ret.char_end == cursor.char)]
    fn cursor_span(&self, cursor: TextOffsets) -> SourceSpan {
        SourceSpan::new(None, cursor.byte, cursor.byte, cursor.char, cursor.char)
            .expect("a cursor span is empty")
    }

    #[requires(cursor.byte <= self.text.len() && cursor.char <= self.line_index.char_len())]
    #[ensures(ret.iter().all(|cut| cut.prefix_byte_end == cursor.byte && cut.prefix_char_end == cursor.char))]
    #[ensures(ret.iter().all(|cut| cut.span.char_end <= self.line_index.char_len()
        && self.text.is_char_boundary(cut.span.byte_start) && self.text.is_char_boundary(cut.span.byte_end)))]
    #[expensive_ensures(ret.iter().all(|cut| {
        self.line_index.offsets_for_char(cut.span.char_start).byte == cut.span.byte_start
            && self.line_index.offsets_for_char(cut.span.char_end).byte == cut.span.byte_end
    }))]
    fn completion_cuts(&self, cursor: TextOffsets) -> Vec<CompletionCut> {
        if errors_hide_cursor(&self.words.errors, cursor.char) {
            return Vec::new();
        }
        let gap = self.cursor_span(cursor);
        let before_break = self.text[..cursor.byte]
            .char_indices()
            .next_back()
            .is_none_or(|(offset, value)| self.is_run_break(offset, value));
        let next = self.text[cursor.byte..].chars().next();
        let after_break = next.is_none_or(|value| self.is_run_break(cursor.byte, value));
        let following_separator = next.is_none_or(is_separator_character);

        let surviving = CompletionWordCollector::read(&self.words.words, cursor.char);
        if surviving.hidden {
            return Vec::new();
        }
        let display_needed = match surviving.best.map(Word::span) {
            Some(span) if span.char_start == cursor.char => !before_break,
            Some(span) if span.char_end == cursor.char => !after_break && !surviving.starts_word,
            Some(_) => false,
            None => true,
        };
        let mut evidence = CompletionEvidence {
            target: None,
            position_known: false,
            starts_word: false,
            hidden: false,
            hidden_gap: false,
            gap_context: CursorCompletionContext::Grammar,
        };
        evidence.observe(self, cursor, &gap, &surviving);

        // Recovery skips text that is joined to a failed word. The display read
        // covers that text, with its own failed spellings.
        let display = display_needed
            .then(|| display_source_at(&self.text, cursor.char).ok())
            .flatten();
        let skipped_attempts = display.iter().flat_map(|display| &display.lexical_attempts);

        let mut failed_spelling = false;
        let mut failed_target = None;
        for attempt in self.words.lexical_attempts.iter().chain(skipped_attempts) {
            let span = &attempt.span;
            let marker = attempt.components.first().and_then(WordLike::bare_word);
            let start = marker.map_or(span.char_start, |word| word.span().char_start);
            if !(start..=span.char_end).contains(&cursor.char) {
                continue;
            }
            failed_spelling |= span.char_start < span.char_end
                && (span.char_start..=span.char_end).contains(&cursor.char);
            failed_target = failed_target.or_else(|| self.failed_spelling_cut(attempt, cursor));
            let mut source = CompletionWordCollector::read(&attempt.components, cursor.char);
            if let Some(marker) = marker {
                // An unterminated ZOI quote retains its opening delimiter.
                // The interval before the operand ends at that word.
                let operand_start = if marker.is_selmaho(Selmaho::Zoi) {
                    attempt
                        .components
                        .get(1)
                        .and_then(WordLike::bare_word)
                        .map_or(span.char_start, |word| word.span().char_start)
                } else {
                    span.char_start
                };
                let operand = marker.span().char_end..=operand_start;
                let before_operand = operand.contains(&cursor.char);
                evidence.position_known |= before_operand;
                match attempt.quote {
                    LexicalAttemptQuote::UnfilteredWord => {
                        source.quoted_word_gap |= before_operand;
                    }
                    LexicalAttemptQuote::UnfilteredWords => source.record_quoted_words(operand),
                    LexicalAttemptQuote::ForeignWord => {
                        source.hidden_gap |= before_operand;
                    }
                    LexicalAttemptQuote::None => {}
                }
            }
            evidence.observe(self, cursor, &gap, &source);
        }

        if let Some(display) = &display {
            evidence.position_known |= display.reached_cursor;
            let source = CompletionWordCollector::read(&display.words, cursor.char);
            evidence.observe(self, cursor, &gap, &source);
        }
        if evidence.hidden {
            return Vec::new();
        }

        // The display read can skip a hesitation. A decimal point can
        // also belong to the word on the right. Read the run when the
        // source readers leave either question open.
        let missing_left = !before_break
            && evidence
                .target
                .as_ref()
                .is_none_or(|cut| cut.span.char_start == cursor.char);
        let missing_target = evidence.target.is_none() && !after_break;
        let missing_right = following_separator && !after_break && !evidence.starts_word;
        let mut left_known = before_break;
        let mut right_known = after_break;
        let can_use_gap = evidence.position_known && !evidence.hidden_gap && !failed_spelling;
        if can_use_gap && (missing_left || missing_target || missing_right) {
            let window = self.completion_run_bytes(&gap);
            if let Some(units) = lexical_completion_units(&self.text[window.clone()]) {
                left_known = true;
                right_known = true;
                let offset = cursor.byte - window.start;
                let char_start = self.line_index.offsets_for_byte(window.start).char;
                for unit in units {
                    if !(unit.byte_start..=unit.byte_end).contains(&offset) {
                        continue;
                    }
                    let unit = unit.into_data();
                    let span = SourceSpan::new(
                        None,
                        window.start + unit.byte_start,
                        window.start + unit.byte_end,
                        char_start + unit.char_start,
                        char_start + unit.char_end,
                    )
                    .expect("a lexical word has ordered bounds");
                    evidence.consider_word(
                        self,
                        cursor,
                        span,
                        evidence.gap_context,
                        unit.canonical,
                    );
                }
            }
        }

        // A word that starts at an unresolved edge is not a target. A failed
        // spelling proves its own bounds, so it can still be the target.
        if let Some(target) = evidence.target.filter(|target| {
            target.interpretation != CompletionInterpretation::Continue
                || (left_known && !failed_spelling)
        }) {
            let after_word = target.current_word.is_some()
                && target.span.char_end == cursor.char
                && following_separator
                && right_known
                && !evidence.starts_word
                && !evidence.hidden_gap;
            let mut cuts = vec![target];
            if after_word {
                cuts.push(self.continue_cut(gap, true, evidence.gap_context, None));
            }
            return cuts;
        }
        if let Some(target) = failed_target {
            return vec![target];
        }
        if can_use_gap && left_known && right_known {
            return vec![self.continue_cut(gap, false, evidence.gap_context, None)];
        }
        Vec::new()
    }

    /// Replace the spelling of one failed read.
    ///
    /// At the end of the spelling, the cursor marks where the typed text stops.
    /// At the start and inside, the spelling must fill its run, because a
    /// neighbor could own the rest. A shorthand mark before the cursor still
    /// waits for its payload, so only the payload U+EDA2 can follow the cursor.
    /// When a suffix stays unread, `single_spelling` is false.
    #[requires(cursor.byte <= self.text.len())]
    #[requires(cursor.char <= self.line_index.char_len())]
    #[ensures(ret.as_ref().is_none_or(|cut| {
        cut.span == attempt.span
            && (cut.interpretation == CompletionInterpretation::Continue)
                == (cursor.char == attempt.span.char_start)
            && !cut.after_word
            && cut.current_word.is_none()
            && cut.prefix_byte_end == cursor.byte
            && cut.prefix_char_end == cursor.char
    }))]
    fn failed_spelling_cut(
        &self,
        attempt: &LexicalAttempt,
        cursor: TextOffsets,
    ) -> Option<CompletionCut> {
        let span = &attempt.span;
        if !attempt.single_spelling
            || span.byte_len() == 0
            || !(span.byte_start..=span.byte_end).contains(&cursor.byte)
            || !(span.char_start..=span.char_end).contains(&cursor.char)
        {
            return None;
        }
        let spelling = &self.text[span.byte_start..span.byte_end];
        let prefix = &self.text[span.byte_start..cursor.byte];
        let extent_proven = cursor.byte == span.byte_end
            || if prefix.ends_with(awaits_next_unit) {
                self.shorthand_rest(span, cursor)
            } else {
                self.fills_run(span)
            };
        if !extent_proven
            || spelling.chars().any(is_separator_character)
            || LookupPrefix::from_typed(prefix).is_err()
        {
            return None;
        }
        let context = attempt_quote_context(attempt.quote);
        Some(if cursor.char == span.char_start {
            self.continue_cut(span.clone(), false, context, None)
        } else {
            self.extend_cut(span.clone(), cursor, context, None)
        })
    }

    /// Whether this spelling is all of its run, apart from outer commas.
    ///
    /// A digit or an unsupported character in the run can belong to another
    /// word, so it leaves the spelling without a proven extent.
    #[requires(span.byte_end <= self.text.len())]
    #[ensures(true)]
    fn fills_run(&self, span: &SourceSpan) -> bool {
        let spelling = &self.text[span.byte_start..span.byte_end];
        self.text[self.completion_run_bytes(span)].trim_matches(',') == spelling
            && spelling
                .chars()
                .all(|value| value == ',' || is_word_forming_character(value))
    }

    /// A pending shorthand mark can replace its second character too.
    #[requires(cursor.byte <= span.byte_end && span.byte_end <= self.text.len())]
    #[ensures(true)]
    fn shorthand_rest(&self, span: &SourceSpan, cursor: TextOffsets) -> bool {
        self.text[..cursor.byte]
            .char_indices()
            .next_back()
            .is_some_and(|(at, mark)| {
                at == span.byte_start
                    && awaits_next_unit(mark)
                    && &self.text[cursor.byte..span.byte_end] == "\u{eda2}"
            })
    }

    /// A period that the digit reader consumes stays inside the window.
    #[requires(self.text.get(byte_index..).is_some_and(|tail| tail.starts_with(value)))]
    #[ensures(true)]
    fn is_run_break(&self, byte_index: usize, value: char) -> bool {
        is_separator_character(value)
            && !is_digit_sequence_point(
                self.text[..byte_index].chars().next_back(),
                value,
                self.text[byte_index + value.len_utf8()..].chars().next(),
            )
    }

    #[requires(replacement_span.byte_end <= self.text.len())]
    #[ensures(ret.start <= replacement_span.byte_start && replacement_span.byte_end <= ret.end)]
    fn completion_run_bytes(&self, replacement_span: &SourceSpan) -> Range<usize> {
        let mut byte_start = replacement_span.byte_start;
        for (offset, value) in self.text[..byte_start].char_indices().rev() {
            if self.is_run_break(offset, value) {
                break;
            }
            byte_start = offset;
        }
        let mut byte_end = replacement_span.byte_end;
        while byte_end < self.text.len() {
            let value = self.text[byte_end..]
                .chars()
                .next()
                .expect("the run end is on a character boundary");
            if self.is_run_break(byte_end, value) {
                break;
            }
            byte_end += value.len_utf8();
        }
        byte_start..byte_end
    }

    #[requires(replacement_span.byte_end <= self.text.len())]
    #[requires(replacement_span.char_end <= self.line_index.char_len())]
    #[ensures(ret.byte_start <= replacement_span.byte_start && replacement_span.byte_end <= ret.byte_end)]
    #[ensures(ret.char_start <= replacement_span.char_start && replacement_span.char_end <= ret.char_end)]
    fn completion_run(&self, replacement_span: &SourceSpan) -> CompletionRun {
        let Range {
            start: byte_start,
            end: byte_end,
        } = self.completion_run_bytes(replacement_span);
        let char_start = replacement_span.char_start
            - self.text[byte_start..replacement_span.byte_start]
                .chars()
                .count();
        let char_end = replacement_span.char_end
            + self.text[replacement_span.byte_end..byte_end]
                .chars()
                .count();
        let slice = &self.text[byte_start..byte_end];
        // The whole run is one read.
        // If that read fails, each side of the edit is a separate read.
        // A failed spelling in the middle does not reject a valid neighbor.
        let (lexical, units) = if let Some(units) = lexical_completion_units(slice) {
            (
                true,
                units
                    .into_iter()
                    .map(|unit| {
                        offset_run_unit(&unit, byte_start as isize, char_start as isize)
                            .expect("a lexical unit stays inside the run")
                    })
                    .collect(),
            )
        } else {
            let left = &self.text[byte_start..replacement_span.byte_start];
            let right = &self.text[replacement_span.byte_end..byte_end];
            match (
                lexical_completion_units(left),
                lexical_completion_units(right),
            ) {
                (Some(left_units), Some(right_units)) => {
                    let mut units = Vec::new();
                    for unit in left_units {
                        units.push(
                            offset_run_unit(&unit, byte_start as isize, char_start as isize)
                                .expect("a lexical unit stays inside the run"),
                        );
                    }
                    for unit in right_units {
                        units.push(
                            offset_run_unit(
                                &unit,
                                replacement_span.byte_end as isize,
                                replacement_span.char_end as isize,
                            )
                            .expect("a lexical unit stays inside the run"),
                        );
                    }
                    (true, units)
                }
                _ => (false, Vec::new()),
            }
        };
        new!(CompletionRun {
            byte_start,
            byte_end,
            char_start,
            char_end,
            lexical,
            units,
        })
    }

    #[allow(clippy::too_many_arguments)]
    #[requires(cut.span.byte_end <= self.text.len() && cut.span.char_end <= self.line_index.char_len())]
    #[ensures(true)]
    fn add_completion_interpretation<'dictionary, 'entries>(
        &self,
        dictionary: &'dictionary Dictionary<'entries>,
        document_cmevla: &BTreeSet<String>,
        document_words: &BTreeSet<String>,
        cut: &CompletionCut,
        grammar_time_limit: Option<Duration>,
        cancellation: &CompletionCancellationToken,
        items: &mut BTreeMap<(u8, String, CompletionProvenance), CompletionItem>,
    ) -> Option<ContinuationError> {
        if cancellation.is_cancelled() {
            return None;
        }
        let replacement_span = cut.span.clone();
        let prefix = &self.text[replacement_span.byte_start..cut.prefix_byte_end];
        let tree_context = TreeCompletionContext::from_parse(
            &self.parse,
            replacement_span.byte_start,
            self.text.len(),
        );
        let suffix_consistent_labels = tree_context
            .suffix_consistent_cmavo
            .iter()
            .copied()
            .chain(
                tree_context
                    .open_constructs
                    .iter()
                    .map(|candidate| candidate.cmavo),
            )
            .map(|cmavo| normalize_lookup_query(cmavo.canonical_text()))
            .collect();
        let insert_leading_space = cut.after_word;
        let run = self.completion_run(&replacement_span);
        let completion_context = new!(CompletionContext {
            snapshot: self,
            dictionary,
            document_cmevla,
            document_words,
            cancellation,
            interpretation: cut.interpretation,
            replacement_span,
            run,
            insert_leading_space,
            normalized_prefix: match LookupPrefix::from_typed(prefix) {
                Ok(prefix) => Some(prefix),
                // A prefix with no key character, such as `,`, keys as the
                // empty prefix.
                Err(error) if error.invalid_character().is_none() => {
                    Some(LookupPrefix::from_typed("").expect("the empty prefix"))
                }
                Err(_) => None,
            },
            suffix_consistent_labels,
        });
        match cut.context {
            CursorCompletionContext::UnfilteredQuotedWord => completion_context
                .add_unfiltered_candidates(
                    new!(SyntaxExpectationReason::ContinueCurrent {
                        construct: "quoted word".to_owned(),
                    }),
                    new!(CompletionProvenance::UnfilteredQuote),
                    items,
                ),
            CursorCompletionContext::UnfilteredQuotedWords => completion_context
                .add_unfiltered_candidates(
                    new!(SyntaxExpectationReason::ContinueCurrent {
                        construct: "LOhU quote".to_owned(),
                    }),
                    new!(CompletionProvenance::UnfilteredQuote),
                    items,
                ),
            CursorCompletionContext::Grammar => {
                if cancellation.is_cancelled() {
                    return None;
                }
                // Keep the original offsets when reading the grammar prefix.
                let preceding =
                    segment_words_with_modifiers_recovered(&self.text[..cut.span.byte_start]);
                if cancellation.is_cancelled() {
                    return None;
                }
                let statement_words =
                    statement_local_words(&preceding.words, tree_context.restart_byte);
                let expectations = match grammar_time_limit {
                    Some(limit) => expected_continuations_with_time_limit(
                        statement_words,
                        &ParseOptions::default(),
                        limit,
                    ),
                    None => expected_continuations(statement_words, &ParseOptions::default()),
                };
                if cancellation.is_cancelled() {
                    return None;
                }
                let unavailable = expectations.as_ref().err().copied();
                if completion_context
                    .add_grammar_candidates(expectations.as_deref().map_err(|cause| *cause), items)
                {
                    completion_context
                        .add_open_construct_candidates(&tree_context.open_constructs, items);
                }
                return unavailable;
            }
        }
        None
    }

    #[requires(!label.is_empty())]
    #[requires(replacement_span.byte_end <= self.text.len())]
    #[requires(replacement_span.char_end <= self.line_index.char_len())]
    #[requires(run.byte_start <= replacement_span.byte_start && replacement_span.byte_end <= run.byte_end)]
    #[requires(run.byte_end <= self.text.len())]
    #[requires(!insert_leading_space || (replacement_span.byte_start == replacement_span.byte_end && replacement_span.char_start == replacement_span.char_end))]
    #[ensures(!insert_leading_space || ret)]
    #[ensures(!(run.byte_start == replacement_span.byte_start && run.byte_end == replacement_span.byte_end) || ret)]
    #[expensive_ensures(
        !ret
            || insert_leading_space
            || (run.byte_start == replacement_span.byte_start && run.byte_end == replacement_span.byte_end)
            || self.joined_edit_keeps_neighbors(label, replacement_span, run),
        "an accepted join keeps every neighboring word"
    )]
    fn completion_candidate_surfaces(
        &self,
        label: &str,
        replacement_span: &SourceSpan,
        insert_leading_space: bool,
        run: &CompletionRun,
    ) -> bool {
        // A leading ASCII space separates the inserted word from the word on
        // the left. The right side is already a break, so the edit cannot
        // merge two words.
        if insert_leading_space {
            return true;
        }
        // Separators already bound the edit. No neighbor can change.
        if run.byte_start == replacement_span.byte_start
            && run.byte_end == replacement_span.byte_end
            && run.char_start == replacement_span.char_start
            && run.char_end == replacement_span.char_end
        {
            return true;
        }
        self.joined_edit_keeps_neighbors(label, replacement_span, run)
    }

    #[requires(!label.is_empty())]
    #[requires(run.byte_start <= replacement_span.byte_start && replacement_span.byte_end <= run.byte_end)]
    #[requires(run.byte_end <= self.text.len())]
    #[ensures(true)]
    fn joined_edit_keeps_neighbors(
        &self,
        label: &str,
        replacement_span: &SourceSpan,
        run: &CompletionRun,
    ) -> bool {
        if !run.lexical {
            return false;
        }
        let Some(label_units) = label_completion_units(label) else {
            return false;
        };
        let left = &self.text[run.byte_start..replacement_span.byte_start];
        let right = &self.text[replacement_span.byte_end..run.byte_end];
        let mut updated = String::with_capacity(left.len() + label.len() + right.len());
        updated.push_str(left);
        updated.push_str(label);
        updated.push_str(right);
        let Some(updated_units) = lexical_completion_units(&updated) else {
            return false;
        };
        let label_byte_start = left.len() as isize;
        let label_char_start = left.chars().count() as isize;
        let replaced_bytes = replacement_span.byte_end - replacement_span.byte_start;
        let replaced_chars = replacement_span.char_end - replacement_span.char_start;
        let delta_bytes = label.len() as isize - replaced_bytes as isize;
        let delta_chars = label.chars().count() as isize - replaced_chars as isize;
        let run_byte = run.byte_start as isize;
        let run_char = run.char_start as isize;
        let mut expected = Vec::new();
        for unit in &run.units {
            if unit.byte_end <= replacement_span.byte_start {
                let Some(shifted) = offset_run_unit(unit, -run_byte, -run_char) else {
                    return false;
                };
                expected.push(shifted);
            }
        }
        for unit in &label_units {
            let Some(shifted) = offset_run_unit(unit, label_byte_start, label_char_start) else {
                return false;
            };
            expected.push(shifted);
        }
        for unit in &run.units {
            if unit.byte_start >= replacement_span.byte_end {
                let Some(shifted) =
                    offset_run_unit(unit, -run_byte + delta_bytes, -run_char + delta_chars)
                else {
                    return false;
                };
                expected.push(shifted);
            }
        }
        updated_units.len() == expected.len()
            && updated_units.iter().zip(expected).all(|(word, expected)| {
                word.canonical == expected.canonical
                    && word.byte_start == expected.byte_start
                    && word.byte_end == expected.byte_end
                    && word.char_start == expected.char_start
                    && word.char_end == expected.char_end
            })
    }
}

impl CompletionContext<'_, '_, '_, '_> {
    #[requires(true)]
    #[ensures(!ret || expectations.is_ok_and(|items| !items.is_empty()))]
    fn add_grammar_candidates(
        &self,
        expectations: Result<&[SyntaxExpectation], ContinuationError>,
        items: &mut BTreeMap<(u8, String, CompletionProvenance), CompletionItem>,
    ) -> bool {
        if self.cancellation.is_cancelled() {
            return false;
        }
        let expectations = match expectations {
            Ok(expectations) => expectations,
            Err(ContinuationError::InvalidPreparedTokenOrder(error)) => panic!(
                "RecoveredMorphologySegmentation words must have ordered source attribution: {error}"
            ),
            Err(_) => {
                self.add_unfiltered_candidates(
                    new!(SyntaxExpectationReason::ContinueCurrent {
                        construct: "word".to_owned(),
                    }),
                    new!(CompletionProvenance::GrammarUnavailable),
                    items,
                );
                return false;
            }
        };
        if expectations.is_empty() {
            return false;
        }
        let mut tokens = BTreeMap::<SyntaxExpectedToken, SyntaxExpectationReason>::new();
        for expectation in expectations {
            if self.cancellation.is_cancelled() {
                return false;
            }
            for token in &expectation.tokens {
                match tokens.entry(token.clone()) {
                    std::collections::btree_map::Entry::Vacant(entry) => {
                        entry.insert(expectation.reason.clone());
                    }
                    std::collections::btree_map::Entry::Occupied(mut entry)
                        if expectation.reason < *entry.get() =>
                    {
                        entry.insert(expectation.reason.clone());
                    }
                    _ => {}
                }
            }
        }
        for (token, reason) in tokens {
            if self.cancellation.is_cancelled() {
                return false;
            }
            self.add_expected_token(&token, &reason, items);
        }
        true
    }

    #[requires(candidates.iter().all(|candidate| !candidate.construct.is_empty()))]
    #[ensures(true)]
    fn add_open_construct_candidates(
        &self,
        candidates: &[OpenConstructCandidate],
        items: &mut BTreeMap<(u8, String, CompletionProvenance), CompletionItem>,
    ) {
        for candidate in candidates {
            if self.cancellation.is_cancelled() {
                break;
            }
            self.add_expected_token(
                &new!(SyntaxExpectedToken::Cmavo(candidate.cmavo)),
                &new!(SyntaxExpectationReason::ContinueCurrent {
                    construct: candidate.construct.clone(),
                }),
                items,
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_expected_token(
        &self,
        token: &SyntaxExpectedToken,
        reason: &SyntaxExpectationReason,
        items: &mut BTreeMap<(u8, String, CompletionProvenance), CompletionItem>,
    ) {
        if self.cancellation.is_cancelled() {
            return;
        }
        let provenance = new!(CompletionProvenance::Expected {
            token: token.clone(),
        });
        match token.as_data() {
            data!(SyntaxExpectedToken::Cmavo(cmavo)) => {
                self.add_cmavo(*cmavo, CompletionKind::Cmavo, reason, &provenance, items);
            }
            data!(SyntaxExpectedToken::Selmaho(selmaho)) => {
                self.add_selmaho(*selmaho, reason, &provenance, items);
            }
            data!(SyntaxExpectedToken::WordCategory(category)) => match category {
                SyntaxWordCategory::Brivla | SyntaxWordCategory::SelbriWord => {
                    self.add_dictionary_brivla(reason, &provenance, items);
                }
                SyntaxWordCategory::ProSumti => {
                    self.add_selmaho(Selmaho::Koha, reason, &provenance, items)
                }
                SyntaxWordCategory::LetterWord => {
                    self.add_selmaho(Selmaho::By, reason, &provenance, items)
                }
                SyntaxWordCategory::Cmevla => self.add_document_cmevla(reason, &provenance, items),
                SyntaxWordCategory::ReplacementQuote => {
                    self.add_selmaho(Selmaho::Lohai, reason, &provenance, items);
                    self.add_selmaho(Selmaho::Lehai, reason, &provenance, items);
                }
                SyntaxWordCategory::Quote => {
                    for cmavo in Cmavo::ALL.iter().copied().filter(|cmavo| {
                        cmavo.is_quote_opener()
                            && !cmavo.is_selmaho(Selmaho::Lohai)
                            && !cmavo.is_selmaho(Selmaho::Lehai)
                    }) {
                        if self.cancellation.is_cancelled() {
                            break;
                        }
                        self.add_cmavo(cmavo, CompletionKind::Cmavo, reason, &provenance, items);
                    }
                }
            },
            data!(SyntaxExpectedToken::EndOfInput) | data!(SyntaxExpectedToken::Named(_)) => {}
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_unfiltered_candidates(
        &self,
        reason: SyntaxExpectationReason,
        provenance: CompletionProvenance,
        items: &mut BTreeMap<(u8, String, CompletionProvenance), CompletionItem>,
    ) {
        for cmavo in Cmavo::ALL {
            if self.cancellation.is_cancelled() {
                return;
            }
            self.add_cmavo(*cmavo, CompletionKind::Cmavo, &reason, &provenance, items);
        }
        self.add_dictionary_brivla(&reason, &provenance, items);
        self.add_document_cmevla(&reason, &provenance, items);
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_selmaho(
        &self,
        selmaho: Selmaho,
        reason: &SyntaxExpectationReason,
        provenance: &CompletionProvenance,
        items: &mut BTreeMap<(u8, String, CompletionProvenance), CompletionItem>,
    ) {
        let kind = match selmaho {
            Selmaho::Koha => CompletionKind::ProSumti,
            Selmaho::By => CompletionKind::LetterWord,
            _ => CompletionKind::Cmavo,
        };
        for cmavo in Cmavo::ALL
            .iter()
            .copied()
            .filter(|cmavo| selmaho.contains(*cmavo))
        {
            if self.cancellation.is_cancelled() {
                break;
            }
            self.add_cmavo(cmavo, kind, reason, provenance, items);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_cmavo(
        &self,
        cmavo: Cmavo,
        expected_kind: CompletionKind,
        reason: &SyntaxExpectationReason,
        provenance: &CompletionProvenance,
        items: &mut BTreeMap<(u8, String, CompletionProvenance), CompletionItem>,
    ) {
        let kind = if is_elidable_terminator(cmavo) {
            CompletionKind::Terminator
        } else {
            expected_kind
        };
        self.add_candidate(cmavo.canonical_text(), kind, reason, provenance, items);
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_dictionary_brivla(
        &self,
        reason: &SyntaxExpectationReason,
        provenance: &CompletionProvenance,
        items: &mut BTreeMap<(u8, String, CompletionProvenance), CompletionItem>,
    ) {
        let dictionary = self.dictionary;
        let Some(prefix) = &self.normalized_prefix else {
            return;
        };
        for entry in dictionary
            .entries_by_word_prefix(prefix)
            .filter(|entry| is_completion_brivla_type(entry.word_type))
        {
            if self.cancellation.is_cancelled() {
                break;
            }
            self.add_candidate(
                entry.word,
                CompletionKind::Brivla,
                reason,
                provenance,
                items,
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_document_cmevla(
        &self,
        reason: &SyntaxExpectationReason,
        provenance: &CompletionProvenance,
        items: &mut BTreeMap<(u8, String, CompletionProvenance), CompletionItem>,
    ) {
        for word in self.document_cmevla {
            if self.cancellation.is_cancelled() {
                break;
            }
            self.add_candidate(word, CompletionKind::Cmevla, reason, provenance, items);
        }
    }

    #[requires(!label.is_empty())]
    #[ensures(true)]
    fn add_candidate(
        &self,
        label: &str,
        kind: CompletionKind,
        reason: &SyntaxExpectationReason,
        provenance: &CompletionProvenance,
        items: &mut BTreeMap<(u8, String, CompletionProvenance), CompletionItem>,
    ) {
        if self.cancellation.is_cancelled() {
            return;
        }
        // The label is keyed once, here.
        let lookup_key = LookupKey::from_stored(label);
        let normalized_label = lookup_key.as_str().to_owned();
        if normalized_label.is_empty()
            || !self
                .normalized_prefix
                .as_ref()
                .is_some_and(|prefix| prefix.matches(&normalized_label))
            || !self.snapshot.completion_candidate_surfaces(
                label,
                &self.replacement_span,
                self.insert_leading_space,
                &self.run,
            )
        {
            return;
        }

        let suffix_consistent = self.suffix_consistent_labels.contains(&normalized_label);
        let replacement_text = if self.insert_leading_space {
            let mut text = String::with_capacity(label.len() + 1);
            text.push(' ');
            text.push_str(label);
            text
        } else {
            label.to_owned()
        };
        let document_local = self.document_words.contains(&normalized_label);
        let key = (
            self.interpretation.sort_rank(),
            normalized_label,
            provenance.clone(),
        );
        if let Some(existing) = items.get(&key) {
            if existing.suffix_consistent && !suffix_consistent {
                return;
            }
            if existing.suffix_consistent == suffix_consistent && existing.reason <= *reason {
                return;
            }
        }
        items.insert(
            key,
            new!(CompletionItem {
                label: label.to_owned(),
                replacement_text,
                kind,
                interpretation: self.interpretation,
                provenance: provenance.clone(),
                reason: reason.clone(),
                replacement_span: self.replacement_span.clone(),
                short_gloss: None,
                documentation: CompletionDocumentationHandle::new(label.to_owned()),
                document_local,
                preselect: false,
                suffix_consistent,
                lookup_key,
            }),
        );
    }
}

/// Resolve a completion documentation key into shared-renderer Markdown.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn completion_documentation_markdown(handle: &CompletionDocumentationHandle) -> String {
    let dictionary = jbotci_dictionary_data::english();
    let cards = dictionary
        .lookup_words(&LookupKey::from_stored(handle.word()))
        .map(|entry| dictionary_entry_card(dictionary, entry, None, true))
        .collect::<Vec<_>>();
    if !cards.is_empty() {
        return render_vlacku_cards_markdown(&cards);
    }

    let analysis = analyze_valsi(handle.word());
    let category = analysis
        .result
        .classification
        .as_ref()
        .map(ValsiClassification::category);
    match category {
        Some(ValsiCategory::PlainWord(WordKind::Cmevla)) => {
            "**Word type:** name word (cmevla)".to_owned()
        }
        Some(category) => format!("**Word type:** {}", category.label()),
        None => format!("**Lojban word:** `{}`", handle.word()),
    }
}

#[requires(true)]
#[ensures(ret <= 2)]
fn reason_sort_rank(reason: &SyntaxExpectationReason) -> u8 {
    match reason.as_data() {
        data!(SyntaxExpectationReason::ContinueCurrent { .. }) => 0,
        data!(SyntaxExpectationReason::StartNested { .. }) => 1,
        data!(SyntaxExpectationReason::EndThenStart { .. }) => 2,
    }
}

#[requires(true)]
#[ensures(true)]
fn completion_sort_key(item: &CompletionItem) -> (u8, &str, u8, u8, u8, &CompletionProvenance) {
    (
        u8::from(!item.document_local),
        item.label.as_str(),
        item.interpretation.sort_rank(),
        u8::from(!item.suffix_consistent),
        item.reason_sort_rank(),
        &item.provenance,
    )
}

#[requires(true)]
#[ensures(ret.len() <= words.len())]
fn statement_local_words(words: &[WordLike], restart_byte: usize) -> &[WordLike] {
    let start = words.partition_point(|word| {
        word.byte_range()
            .is_none_or(|range| range.end <= restart_byte)
    });
    &words[start..]
}

#[requires(true)]
#[ensures(true)]
fn errors_hide_cursor(errors: &[MorphologyError], cursor_char: usize) -> bool {
    errors.iter().any(|error| {
        matches!(
            error,
            MorphologyError::UnterminatedZoiQuote { char_offset, .. }
                if *char_offset <= cursor_char
        )
    })
}

/// The operand quote does not apply to the marker component.
#[requires(true)]
#[ensures(true)]
fn attempt_quote_context(quote: LexicalAttemptQuote) -> CursorCompletionContext {
    match quote {
        LexicalAttemptQuote::UnfilteredWord => CursorCompletionContext::UnfilteredQuotedWord,
        LexicalAttemptQuote::UnfilteredWords => CursorCompletionContext::UnfilteredQuotedWords,
        LexicalAttemptQuote::None | LexicalAttemptQuote::ForeignWord => {
            CursorCompletionContext::Grammar
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn is_completion_brivla_type(word_type: WordType) -> bool {
    matches!(
        word_type,
        WordType::Gismu
            | WordType::ExperimentalGismu
            | WordType::Lujvo
            | WordType::Fuivla
            | WordType::ObsoleteFuivla
    )
}

#[requires(true)]
#[ensures(true)]
fn is_elidable_terminator(cmavo: Cmavo) -> bool {
    jbotci_syntax::generated_model::GENERATED_MODEL_ELIDABLE_TERMINATORS
        .iter()
        .any(|terminator| terminator.cmavo == cmavo)
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use jbotci_syntax::{ContinuationTestClock, ParserWork, ParserWorkBudget, ParserWorkRun};

    use super::*;

    #[requires(true)]
    #[ensures(true)]
    fn grammar_timed_out(result: &CompletionResult) -> bool {
        let data!(CompletionResult::Incomplete { reason, .. }) = result.as_data() else {
            return false;
        };
        *reason
            == CompletionIncompleteReason::Grammar {
                cause: ContinuationError::TimedOut,
            }
    }

    /// The completion value and the work each stage recorded.
    #[invariant(true)]
    #[derive(Debug)]
    struct SeparateBudgetCompletion {
        result: CompletionResult,
        snapshot_work: ParserWork,
        completion_work: ParserWork,
    }

    /// Parse the snapshot, then ask for completions, each under its own budget.
    ///
    /// One shared budget lets the completion step spend the snapshot's leftover
    /// room. A statement-local completion then has room to parse the whole prefix.
    #[requires(true)]
    #[ensures(snapshot_budget.trials.is_none_or(|cap| ret.snapshot_work.trials <= cap))]
    #[ensures(
        snapshot_budget
            .recovery_memo_stores
            .is_none_or(|cap| ret.snapshot_work.recovery_memo_stores <= cap)
    )]
    #[ensures(
        snapshot_budget
            .syntax_memo_stores
            .is_none_or(|cap| ret.snapshot_work.syntax_memo_stores <= cap)
    )]
    #[ensures(completion_budget.trials.is_none_or(|cap| ret.completion_work.trials <= cap))]
    #[ensures(
        completion_budget
            .recovery_memo_stores
            .is_none_or(|cap| ret.completion_work.recovery_memo_stores <= cap)
    )]
    #[ensures(
        completion_budget
            .syntax_memo_stores
            .is_none_or(|cap| ret.completion_work.syntax_memo_stores <= cap)
    )]
    fn completion_under_separate_budgets(
        text: String,
        cursor: usize,
        snapshot_budget: ParserWorkBudget,
        completion_budget: ParserWorkBudget,
    ) -> SeparateBudgetCompletion {
        let snapshot_run = jbotci_syntax::with_parser_work_budget(snapshot_budget, || {
            DocumentSnapshot::new(text, 1)
        });
        let ParserWorkRun {
            result: snapshot,
            work: snapshot_work,
        } = snapshot_run;
        let completion_run = jbotci_syntax::with_parser_work_budget(completion_budget, || {
            let _clock = ContinuationTestClock::elapsed(Duration::ZERO);
            snapshot.completions(cursor)
        });
        let ParserWorkRun {
            result,
            work: completion_work,
        } = completion_run;
        SeparateBudgetCompletion {
            result,
            snapshot_work,
            completion_work,
        }
    }

    #[invariant(!name.is_empty())]
    #[invariant(marked_source.matches('|').count() == 1)]
    #[invariant(expected_replacement.is_none_or(|replacement| !replacement.is_empty()))]
    #[invariant(!expected_label.is_empty())]
    struct BoundaryCompletionCase {
        name: &'static str,
        marked_source: &'static str,
        expected_replacement: Option<&'static str>,
        expected_label: &'static str,
    }

    #[requires(source.matches('|').count() == 1)]
    #[ensures(true)]
    fn completions_at_marker(source: &str) -> Vec<CompletionItem> {
        let marker_byte = source
            .find('|')
            .expect("precondition requires a cursor marker");
        let cursor = source[..marker_byte].chars().count();
        let text = source.replacen('|', "", 1);
        complete_items(
            DocumentSnapshot::new(text, 1).completions_with_grammar_time_limit(cursor, None),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn has_label(items: &[CompletionItem], label: &str) -> bool {
        items.iter().any(|item| item.label == label)
    }

    #[requires(true)]
    #[ensures(ret <= items.len())]
    fn preselected_count(items: &[CompletionItem]) -> usize {
        items.iter().filter(|item| item.preselect).count()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_treats_canonically_equivalent_spellings_alike() {
        // A breve after a vowel and a Zbalermorna shorthand mark take part in
        // the word, so completion replaces the whole word in each spelling.
        #[requires(true)]
        #[ensures(true)]
        fn replaced_words(source: &str) -> Vec<(String, usize, usize)> {
            let mut items = completions_at_marker(source)
                .into_iter()
                .map(|item| {
                    (
                        item.label.clone(),
                        item.replacement_span.char_start,
                        item.replacement_span.char_end,
                    )
                })
                .collect::<Vec<_>>();
            items.sort();
            items
        }

        let composed = replaced_words("coĭ|");
        assert!(!composed.is_empty());
        assert!(
            composed
                .iter()
                .any(|(_, start, end)| (*start, *end) == (0, 3))
        );
        let decomposed = replaced_words("coi\u{0306}|");
        assert!(
            decomposed
                .iter()
                .any(|(_, start, end)| (*start, *end) == (0, 4)),
            "{decomposed:?}"
        );
        assert_eq!(
            composed.iter().map(|(label, ..)| label).collect::<Vec<_>>(),
            decomposed
                .iter()
                .map(|(label, ..)| label)
                .collect::<Vec<_>>()
        );
        let cyrillic = replaced_words("шои\u{0306}|");
        assert!(
            cyrillic
                .iter()
                .any(|(_, start, end)| (*start, *end) == (0, 4)),
            "{cyrillic:?}"
        );
        // Inside `\u{ed8b}\u{eda2}` the replacement covers the shorthand mark too.
        // A bare shorthand mark waits for its payload, so the prefix is not
        // invalid, and completion still offers words.
        let shorthand = replaced_words("\u{ed8b}|\u{eda2}");
        assert!(!shorthand.is_empty(), "a bare U+ED8B keeps its completions");
        assert!(
            shorthand.iter().all(|(_, start, _)| *start == 0),
            "{shorthand:?}"
        );
        let bare = replaced_words("\u{ed8b}|");
        assert!(
            !bare.is_empty(),
            "a bare U+ED8B at the end keeps its completions"
        );
        // A Cyrillic vowel before its breve has two readings, so `шои`
        // offers `co'i` and `coi`, which `шои` + U+0306 spells, and nothing
        // that continues neither reading, such as `cortu`. `шои` is also a
        // whole word, so the list also holds next words inserted at the
        // cursor (span 3..3). Only the replacements of `шои` (span 0..3) use
        // the prefix.
        let before_breve = replaced_words("шои|")
            .into_iter()
            .filter(|(_, start, end)| (*start, *end) == (0, 3))
            .map(|(label, ..)| label)
            .collect::<Vec<_>>();
        assert!(
            before_breve.iter().any(|label| label == "coi"),
            "{before_breve:?}"
        );
        assert!(
            before_breve.iter().any(|label| label == "co'i"),
            "{before_breve:?}"
        );
        assert!(
            before_breve
                .iter()
                .all(|label| label.starts_with("coi") || label.starts_with("co'i")),
            "{before_breve:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cmevla_seed_completion_returns_barda() {
        // Regression for #1089: the seed segments as a complete Cmevla, so
        // the Continue interpretation queries continuations over words that
        // include it, and recovery over that failure must see the same
        // exact-site checkpoints as a plain parse.
        for source in ["mí klama le bar|", "mi klama le bar|"] {
            let items = completions_at_marker(source);
            assert!(has_label(&items, "barda"), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn current_canonical_word_is_the_only_preselected_candidate() {
        let mid_word = completions_at_marker("mi klama le zar|ci");
        assert_eq!(preselected_count(&mid_word), 1);
        assert!(
            mid_word
                .iter()
                .any(|item| item.label == "zarci" && item.preselect)
        );

        let word_start = completions_at_marker("mi klama le |zarci");
        assert_eq!(preselected_count(&word_start), 1);
        assert!(
            word_start
                .iter()
                .any(|item| item.label == "zarci" && item.preselect)
        );

        // zo'oi is expected both as its own quote marker and as a member of the quote word
        // category, so the same canonical word arrives with two provenances.
        let duplicate_provenances = completions_at_marker("mi klama zo'oi| do cadzu");
        let matching = duplicate_provenances
            .iter()
            .filter(|item| item.label == "zo'oi" && item.replacement_span.byte_len() == 5)
            .collect::<Vec<_>>();
        assert!(
            matching.len() > 1,
            "fixture must exercise duplicate provenances"
        );
        assert!(matching[0].preselect);
        assert!(matching[1..].iter().all(|item| !item.preselect));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_documentation_snapshots_unicode_place_variables() {
        let handle = CompletionDocumentationHandle::new("klama".to_owned());

        assert_eq!(
            completion_documentation_markdown(&handle),
            concat!(
                "### `klama` — *gismu*\n\n",
                "𝑥₁ comes/goes to destination 𝑥₂ from origin 𝑥₃ via route 𝑥₄ ",
                "using means/vehicle 𝑥₅.\n\n",
                "**Glosses:** `come`\n\n",
                "**Rafsi:** `kla`",
            ),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn absent_or_position_invalid_current_word_is_not_preselected() {
        let items = completions_at_marker("la .alis. cu klama .i mi klama le |alis");
        assert_eq!(preselected_count(&items), 0);
        assert!(!items.iter().any(|item| item.label == "alis"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_order_is_document_local_block_then_alphabetical_remainder() {
        let items = completions_at_marker("mi barda gi'e cadzu le |");
        assert!(items.iter().any(|item| item.document_local));
        assert!(items.iter().any(|item| !item.document_local));
        assert!(
            items
                .windows(2)
                .all(|pair| pair[0].document_local || !pair[1].document_local)
        );
        for block in [true, false] {
            let labels = items
                .iter()
                .filter(|item| item.document_local == block)
                .map(|item| item.label.as_str())
                .collect::<Vec<_>>();
            assert!(
                labels.windows(2).all(|pair| pair[0] <= pair[1]),
                "block {block} is not alphabetical: {labels:?}",
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn document_locality_uses_canonical_words_after_validity_filtering() {
        let invalid = completions_at_marker("mi barda i zoi gy non|Lojban gy");
        assert!(
            invalid.is_empty(),
            "document-local barda must not bypass non-Lojban quote suppression",
        );

        for spelling in ["bar,da", "BArda"] {
            let items = completions_at_marker(&format!("mi {spelling} le |"));
            let barda = items
                .iter()
                .find(|item| item.label == "barda")
                .expect("dictionary barda is valid after le");
            assert!(barda.document_local, "canonical variant {spelling}");
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn uses_degraded_grammar_fallback(item: &CompletionItem) -> bool {
        matches!(
            item.provenance.as_data(),
            data!(CompletionProvenance::GrammarUnavailable)
        )
    }

    #[requires(source.matches('|').count() == 1)]
    #[ensures(ret.cut_byte == source.find('|').expect("precondition requires a marker"))]
    fn tree_context_at_marker(source: &str) -> TreeCompletionContext {
        let marker_byte = source
            .find('|')
            .expect("precondition requires a cursor marker");
        let text = source.replacen('|', "", 1);
        let snapshot = DocumentSnapshot::new(text, 1);
        TreeCompletionContext::from_parse(&snapshot.parse, marker_byte, snapshot.text.len())
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_statement_separator_i(item: &CompletionItem) -> bool {
        if item.label != "i" {
            return false;
        }
        let data!(CompletionProvenance::Expected { token }) = item.provenance.as_data() else {
            return false;
        };
        matches!(
            token.as_data(),
            data!(SyntaxExpectedToken::Cmavo(Cmavo::I))
                | data!(SyntaxExpectedToken::Selmaho(Selmaho::I))
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_boundary_completion_cases() {
        let cases = [
            new!(BoundaryCompletionCase {
                name: "word start after a space",
                marked_source: "mi klama le |zarci",
                expected_replacement: Some("zarci"),
                expected_label: "barda",
            }),
            new!(BoundaryCompletionCase {
                name: "word start after a pause period",
                marked_source: "mi tavla .|alis.",
                expected_replacement: Some("alis"),
                expected_label: "do",
            }),
            new!(BoundaryCompletionCase {
                name: "first word of a statement",
                marked_source: "mi klama .i |sruma",
                expected_replacement: Some("sruma"),
                expected_label: "sruma",
            }),
            new!(BoundaryCompletionCase {
                name: "document offset zero",
                marked_source: "|sruma",
                expected_replacement: Some("sruma"),
                expected_label: "sruma",
            }),
            new!(BoundaryCompletionCase {
                name: "document end",
                marked_source: "mi klama |",
                expected_replacement: None,
                expected_label: "i",
            }),
            new!(BoundaryCompletionCase {
                name: "owner zvati position",
                marked_source: "ne'i zo'e le mamta ku |zvati",
                expected_replacement: Some("zvati"),
                expected_label: "zvati",
            }),
            new!(BoundaryCompletionCase {
                name: "owner sruma position",
                marked_source: ".i la prux. ba'o |sruma lo du'u le ckule cipra ku frili ra",
                expected_replacement: Some("sruma"),
                expected_label: "sruma",
            }),
        ];

        for case in cases {
            let marker_byte = case
                .marked_source
                .find('|')
                .expect("every boundary case contains a cursor marker");
            let cursor = case.marked_source[..marker_byte].chars().count();
            let text = case.marked_source.replacen('|', "", 1);
            let snapshot = DocumentSnapshot::new(text.clone(), 1);
            // The test clock keeps the product deadline from firing here.
            // Deadline behavior is tested directly in the deadline test.
            let result = {
                let _clock = ContinuationTestClock::elapsed(Duration::ZERO);
                snapshot.completions(cursor)
            };
            let items = complete_items(result);

            assert!(
                has_label(&items, case.expected_label),
                "{} must offer {:?}: {items:#?}",
                case.name,
                case.expected_label,
            );
            let (expected_start, expected_end) = match case.expected_replacement {
                Some(replacement) => {
                    let byte_start = text
                        .find(replacement)
                        .expect("the expected replacement occurs in the boundary case");
                    (
                        text[..byte_start].chars().count(),
                        text[..byte_start + replacement.len()].chars().count(),
                    )
                }
                None => (cursor, cursor),
            };
            assert!(
                items.iter().all(|item| {
                    item.replacement_span.char_start == expected_start
                        && item.replacement_span.char_end == expected_end
                }),
                "{} must replace the current word (or insert at document end): expected {expected_start}..{expected_end}, first item {:#?}",
                case.name,
                items.first(),
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_after_explicit_ku_of_tag_offers_elided_sumti_ku() {
        // Byte 12 is the start of the present `ku`. The tree lookup for a
        // present token and for an absent field must give the same closer.
        let items = completions_at_marker("mi klama ba |ku");
        assert!(
            items.iter().any(|item| {
                item.label == "ku"
                    && matches!(
                        item.reason.as_data(),
                        data!(SyntaxExpectationReason::ContinueCurrent { construct })
                            if construct == "elided sumti"
                    )
            }),
            "a present ku after a bare tag must stay an elided sumti closer: {items:#?}",
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn has_elided_sumti_ku(items: &[CompletionItem]) -> bool {
        items.iter().any(|item| {
            item.label == "ku"
                && matches!(
                    item.reason.as_data(),
                    data!(SyntaxExpectationReason::ContinueCurrent { construct })
                        if construct == "elided sumti"
                )
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_after_incomplete_tag_offers_no_elided_sumti_ku() {
        // Each tag still waits for a required part. The elided sumti node
        // in the recovered tree holds no token, and its position comes
        // from a recovery item, so no ku closer is open at the cut.
        for marked in [
            "mi klama fe'e|",
            "mi klama fi'o|",
            "mi klama na'e|",
            "mi klama fa je|",
        ] {
            let items = completions_at_marker(marked);
            assert!(
                !has_label(&items, "ku"),
                "{marked} must not offer ku at all: {items:#?}",
            );
            assert!(
                !has_elided_sumti_ku(&items),
                "{marked} must not offer ku as an elided sumti closer: {items:#?}",
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn written_closer_with_indicator_offers_no_second_closer() {
        // A written closer closes its construct. An indicator after the
        // closer belongs to the closer token and does not reopen the
        // construct. The replacement of the written word stays, and an
        // enclosing construct keeps its own closer.
        for (marked, closer) in [
            ("mi klama ba ku| .ui", "ku"),
            ("lo gerku ku| .ui cu bajra", "ku"),
            ("mi klama vau| .ui", "vau"),
            ("mi klama ba ku| sai", "ku"),
        ] {
            let items = completions_at_marker(marked);
            assert!(
                !items.iter().any(|item| {
                    item.label == closer
                        && item.interpretation == CompletionInterpretation::Continue
                        && item.replacement_span.byte_start == item.replacement_span.byte_end
                }),
                "{marked} must not insert a second {closer}: {items:#?}",
            );
            assert!(
                items.iter().any(|item| {
                    item.label == closer && item.interpretation == CompletionInterpretation::Extend
                }),
                "{marked} must keep the replacement of the written {closer}: {items:#?}",
            );
        }
        // At this cut the current word is the indicator, so the test
        // checks the second closer alone.
        let items = completions_at_marker("mi klama ba ku .ui| nai");
        assert!(
            !items.iter().any(|item| {
                item.label == "ku"
                    && item.interpretation == CompletionInterpretation::Continue
                    && item.replacement_span.byte_start == item.replacement_span.byte_end
            }),
            "a cut after the indicator must not insert a second ku: {items:#?}",
        );
        let items = completions_at_marker("lo gerku ku| .ui cu bajra");
        assert!(
            items.iter().any(|item| {
                item.label == "vau" && item.interpretation == CompletionInterpretation::Continue
            }),
            "the enclosing bridi must keep its vau closer: {items:#?}",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_after_bare_tag_with_indicators_offers_elided_sumti_ku() {
        // An indicator and its nai belong to the tag token. The cut can
        // sit before the indicator, after it, after a chain of
        // indicators, or after a final nai. Each cut keeps the specific
        // reason for the ku closer.
        for marked in [
            "mi klama ba| .ui",
            "mi klama ba .ui|",
            "mi klama ba .ui |ku",
            "mi klama ba .ui nai|",
            "mi klama ba .ui nai |ku",
            "mi klama ba .ui .a'o|",
            "mi klama ba sai|",
        ] {
            let items = completions_at_marker(marked);
            assert!(
                has_elided_sumti_ku(&items),
                "{marked} must offer ku as an elided sumti closer: {items:#?}",
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_at_bare_tag_end_after_first_sentence_offers_elided_sumti_ku() {
        let items = completions_at_marker("mi ku .i do klama ba|");
        assert!(
            has_elided_sumti_ku(&items),
            "a bare tag at the end must offer ku as an elided sumti closer: {items:#?}",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_at_end_after_bare_tag_offers_elided_sumti_ku() {
        let items = completions_at_marker("mi klama ba|");
        assert!(
            items.iter().any(|item| {
                item.label == "ku"
                    && matches!(
                        item.reason.as_data(),
                        data!(SyntaxExpectationReason::ContinueCurrent { construct })
                            if construct == "elided sumti"
                    )
            }),
            "an absent ku after a bare tag must be an elided sumti closer: {items:#?}",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn incomplete_description_is_grammar_filtered_to_sumti_tail() {
        let items = completions_at_marker("mi klama le |");

        assert!(
            items.iter().any(|item| item.kind == CompletionKind::Brivla),
            "the description requires a brivla-capable sumti tail",
        );
        assert!(has_label(&items, "barda"));
        assert!(
            !items.iter().any(is_statement_separator_i),
            "statement I must not leak through the incomplete description: {:#?}",
            items
                .iter()
                .filter(|item| item.label == "i")
                .collect::<Vec<_>>(),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn complete_text_offers_sentence_continuation() {
        let items = completions_at_marker("mi klama |");
        let i = items
            .iter()
            .find(|item| is_statement_separator_i(item))
            .expect("a complete text can continue with .i");

        assert_eq!(i.interpretation, CompletionInterpretation::Continue);
        assert_eq!(i.replacement_span.char_start, i.replacement_span.char_end);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn complete_seed_offers_continue_before_extend() {
        let items = completions_at_marker("ba|");

        assert!(
            items.iter().any(|item| {
                item.label == "barda" && item.interpretation == CompletionInterpretation::Extend
            }),
            "barda candidates: {:#?}",
            items
                .iter()
                .filter(|item| item.label == "barda")
                .collect::<Vec<_>>()
        );
        assert!(
            items
                .iter()
                .any(|item| item.interpretation == CompletionInterpretation::Continue),
            "ba is also a complete cmavo, so next-word candidates are required",
        );
        assert_eq!(
            items.first().map(|item| item.interpretation),
            Some(CompletionInterpretation::Continue),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_sruma_end_of_word_completion() {
        let marked = ".i la prux. ba'o sruma| lo du'u le ckule cipra ku frili ra";
        let marker_byte = marked.find('|').expect("fixture contains a cursor marker");
        let cursor = marked[..marker_byte].chars().count();
        let text = marked.replacen('|', "", 1);
        let snapshot = DocumentSnapshot::new(text, 1);
        // The test clock keeps the product deadline from firing here.
        // Deadline behavior is tested directly in the deadline test.
        let result = {
            let _clock = ContinuationTestClock::elapsed(Duration::ZERO);
            snapshot.completions(cursor)
        };
        let items = complete_items(result);

        let sruma_start = marked
            .find("sruma")
            .expect("fixture contains the completed word");
        let sruma_start = marked[..sruma_start].chars().count();
        assert!(
            items.iter().any(|item| {
                item.label == "sruma"
                    && item.interpretation == CompletionInterpretation::Extend
                    && item.replacement_span.char_start == sruma_start
                    && item.replacement_span.char_end == cursor
            }),
            "the completed word itself must remain available as Extend: {items:#?}",
        );

        let control = completions_at_marker(".i la prux. ba'o sruma |");
        let continuation_signatures = |candidates: &[CompletionItem]| {
            candidates
                .iter()
                .filter(|item| item.interpretation == CompletionInterpretation::Continue)
                .map(|item| (item.label.clone(), item.provenance.clone()))
                .collect::<BTreeSet<_>>()
        };
        let actual_continuations = continuation_signatures(&items);
        let control_continuations = continuation_signatures(&control);
        assert!(
            control_continuations.is_subset(&actual_continuations),
            "the adjacent completed-word cut must offer the full grammar Continue set from the equivalent separated cut: missing={:?}",
            control_continuations
                .difference(&actual_continuations)
                .take(20)
                .collect::<Vec<_>>(),
        );
        assert!(
            items.iter().any(|item| {
                item.interpretation == CompletionInterpretation::Continue
                    && item.kind == CompletionKind::Brivla
                    && item.replacement_text.starts_with(' ')
            }),
            "the Continue leg must include usable, separated content-word edits",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sruma_end_of_word_offers_extend_and_full_continue() {
        assert_sruma_end_of_word_completion();
    }

    #[cfg(not(feature = "expensive_contracts"))]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sruma_end_of_word_obeys_grammar_deadline() {
        // The product deadline stays active in debug and release builds.
        // The test clock replaces elapsed time to test open and expired states.
        let marked = ".i la prux. ba'o sruma| lo du'u le ckule cipra ku frili ra";
        let marker_byte = marked.find('|').expect("fixture contains a cursor marker");
        let cursor = marked[..marker_byte].chars().count();
        let text = marked.replacen('|', "", 1);
        let snapshot = DocumentSnapshot::new(text, 1);
        let open = {
            let _clock = ContinuationTestClock::elapsed(Duration::ZERO);
            snapshot.completions(cursor)
        };
        assert!(
            !grammar_timed_out(&open),
            "a frozen clock leaves the product deadline open"
        );
        let closed = {
            let _clock = ContinuationTestClock::elapsed(COMPLETION_GRAMMAR_TIME_LIMIT);
            snapshot.completions(cursor)
        };
        assert!(
            grammar_timed_out(&closed),
            "the product deadline reports a grammar timeout"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bahe_prefixed_partial_word_offers_brivla() {
        let items = completions_at_marker(
            ".i mi pensi .ibo li'adai lo nu ba'e f|anmo ciska le valsi kei narmipri se mukti .i da na nonseljmi",
        );

        assert!(
            items.iter().any(|item| {
                item.label == "fanmo"
                    && item.kind == CompletionKind::Brivla
                    && item.interpretation == CompletionInterpretation::Extend
            }),
            "the parser-accepted brivla after BAhE must be offered: {items:#?}",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mid_word_seed_only_extends_the_current_word() {
        let items = completions_at_marker("mi klama l|o nu");

        assert!(has_label(&items, "lo"));
        assert!(
            items.iter().all(|item| {
                item.interpretation == CompletionInterpretation::Extend
                    && item.replacement_span.char_end == "mi klama lo".chars().count()
            }),
            "mid-word completion must replace the current word without a second insertion interpretation",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn earlier_recovered_error_does_not_disable_contextual_completion() {
        let items = completions_at_marker("mi ku .i do klama le |");

        assert!(has_label(&items, "barda"));
        assert!(
            !items.iter().any(is_statement_separator_i),
            "unexpected .i candidates: {:#?}",
            items
                .iter()
                .filter(|item| item.label == "i")
                .collect::<Vec<_>>(),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_statement_restart_comes_from_the_nested_snapshot_tree() {
        for (marked, opener) in [
            ("mi cusku lu .i ni'o mi cusku zo ni'o zo .i d|o li'u", "lu"),
            ("tu'e .i ni'o mi cusku zo ni'o zo .i d|o tu'u", "tu'e"),
        ] {
            let source = marked.replacen('|', "", 1);
            let actual_i = source
                .find(".i ni'o")
                .expect("fixture contains the real nested statement/paragraph separator");
            let expected_restart = DocumentSnapshot::new(source, 1)
                .word_at(actual_i + 1)
                .expect("the real separator has a morphology span")
                .span
                .byte_start;

            let context = tree_context_at_marker(marked);

            assert_eq!(context.restart_byte, expected_restart, "{marked}");
            assert!(
                context.restart_byte
                    > marked
                        .find(opener)
                        .expect("fixture contains the nested text opener"),
                "the nested text must own its own statement restart: {marked}",
            );
            assert!(
                context.restart_byte
                    < marked
                        .find("zo ni'o")
                        .expect("fixture contains the quoted NIhO spelling"),
                "quoted NIhO and .i tokens must not become statement restarts: {marked}",
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn elided_recovered_text_group_keeps_following_paragraph_restart() {
        let marked = "tu'e mi ku .i ni'o mi cusku zo ni'o zo .i d|o tu'u";
        let source = marked.replacen('|', "", 1);
        // The recovered tree closes TUhE before KU. The following NIhO starts
        // an outer paragraph. Its preceding I ends the earlier paragraph.
        let niho = source.find("ni'o mi cusku").expect("real paragraph marker");
        let snapshot = DocumentSnapshot::new(source, 1);
        assert!(matches!(
            snapshot.parse.as_data(),
            jbotci_syntax::SyntaxRecoveryParseData::Recovered { .. }
        ));
        let expected_restart = snapshot
            .word_at(niho + 1)
            .expect("NIhO word span")
            .span
            .byte_start;
        let context = tree_context_at_marker(marked);
        assert_eq!(context.restart_byte, expected_restart);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn open_nested_construct_closers_remain_signaled_without_sort_promotion() {
        let items = completions_at_marker("mi cusku lu mi djica lo nu do| ");
        let continuation = items
            .iter()
            .filter(|item| item.interpretation == CompletionInterpretation::Continue)
            .collect::<Vec<_>>();

        for closer in ["kei", "ku", "li'u"] {
            assert!(
                continuation
                    .iter()
                    .any(|item| item.label == closer && item.suffix_consistent),
                "tree covering-chain closer {closer} must retain its suffix signal: {continuation:#?}",
            );
        }
        let closer_index = continuation
            .iter()
            .position(|item| item.label == "kei")
            .expect("KEI closer is present");
        let local_index = continuation
            .iter()
            .position(|item| item.label == "barda")
            .expect("the local prefix parse offers a selbri word");
        assert!(
            local_index < closer_index,
            "labels are alphabetically ordered"
        );
        assert!(!continuation[local_index].suffix_consistent);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn suffix_consistency_ranks_without_filtering_transitional_edits() {
        // Replacing LO with LA leaves the following NU invalid because LA
        // requires a cmevla. The edit is nevertheless prefix-valid while the
        // user is transitioning the suffix, so it must remain available.
        let items = completions_at_marker("mi djica l|o nu do klama");
        let lo_index = items
            .iter()
            .position(|item| item.label == "lo")
            .expect("the committed-tree LO reading remains available");
        let la_index = items
            .iter()
            .position(|item| item.label == "la")
            .expect("prefix-valid LA must not be hard-filtered by the NU suffix");

        assert!(items[lo_index].suffix_consistent);
        assert!(!items[la_index].suffix_consistent);
        assert!(lo_index < la_index);
    }

    /// One morphology word and the source text it covers.
    #[invariant(byte_start < byte_end && char_start < char_end)]
    #[derive(Debug, Clone, PartialEq, Eq)]
    struct LeafWord {
        text: String,
        byte_start: usize,
        byte_end: usize,
        char_start: usize,
        char_end: usize,
    }

    #[invariant(true)]
    struct LeafWordCollector<'tree> {
        words: Vec<&'tree Word>,
    }

    impl<'tree> TreeVisitor<'tree> for LeafWordCollector<'tree> {
        type Node = MorphologyNodeRef<'tree>;
        type Atom = jbotci_morphology::AtomRef<'tree>;

        #[requires(true)]
        #[ensures(self.words.len() >= old(self.words.len()))]
        fn enter_node(&mut self, node: Self::Node) {
            match node {
                MorphologyNodeRef::WordCmavo(word)
                | MorphologyNodeRef::WordGismu(word)
                | MorphologyNodeRef::WordLujvo(word)
                | MorphologyNodeRef::WordFuhivla(word)
                | MorphologyNodeRef::WordCmevla(word) => self.words.push(word),
                _ => {}
            }
        }
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|word| word.text.len() == word.byte_end - word.byte_start))]
    fn leaf_words(snapshot: &DocumentSnapshot) -> Vec<LeafWord> {
        let mut collector = LeafWordCollector { words: Vec::new() };
        for word in &snapshot.words.words {
            word.visit_in_order(&mut collector);
        }
        collector
            .words
            .into_iter()
            .map(|word| {
                let span = word.span();
                new!(LeafWord {
                    text: snapshot.text[span.byte_start..span.byte_end].to_owned(),
                    byte_start: span.byte_start,
                    byte_end: span.byte_end,
                    char_start: span.char_start,
                    char_end: span.char_end,
                })
            })
            .collect()
    }

    /// `^` is the cursor. The returned text has that mark removed.
    #[requires(source.matches('^').count() == 1)]
    #[ensures(ret.0.matches('^').count() == 0)]
    #[ensures(ret.1 <= ret.0.chars().count())]
    fn source_at_caret(source: &str) -> (String, usize) {
        let marker = source.find('^').expect("the source has one caret");
        let cursor = source[..marker].chars().count();
        (source.replacen('^', "", 1), cursor)
    }

    #[requires(source.matches('^').count() == 1)]
    #[ensures(true)]
    fn result_at(source: &str, limit: Option<Duration>) -> CompletionResult {
        let (text, cursor) = source_at_caret(source);
        DocumentSnapshot::new(text, 1).completions_with_grammar_time_limit(cursor, limit)
    }

    #[requires(true)]
    #[ensures(true)]
    fn result_items(result: &CompletionResult) -> &[CompletionItem] {
        match result.as_data() {
            data!(CompletionResult::Complete { items }) => items,
            data!(CompletionResult::Incomplete { items, .. }) => items,
        }
    }

    #[requires(source.matches('^').count() == 1)]
    #[ensures(true)]
    fn assert_shared_span(
        source: &str,
        items: &[CompletionItem],
        byte_start: usize,
        byte_end: usize,
        char_start: usize,
        char_end: usize,
    ) {
        assert!(!items.is_empty(), "{source} has no completion");
        for item in items {
            assert_eq!(
                (
                    item.replacement_span.byte_start,
                    item.replacement_span.byte_end,
                    item.replacement_span.char_start,
                    item.replacement_span.char_end,
                ),
                (byte_start, byte_end, char_start, char_end),
                "{source} item {} uses another span",
                item.label
            );
        }
    }

    /// Apply `label` and return the morphology words of the edited text.
    #[requires(source.matches('^').count() == 1)]
    #[ensures(true)]
    fn words_after_label(source: &str, items: &[CompletionItem], label: &str) -> Vec<LeafWord> {
        let item = items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("{source} has no item {label}"));
        assert_eq!(item.replacement_text, label, "{source} changes {label}");
        let (text, _) = source_at_caret(source);
        let mut edited = String::new();
        edited.push_str(&text[..item.replacement_span.byte_start]);
        edited.push_str(&item.replacement_text);
        edited.push_str(&text[item.replacement_span.byte_end..]);
        leaf_words(&DocumentSnapshot::new(edited, 1))
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_complete_empty(source: &str) {
        let result = result_at(source, None);
        let data!(CompletionResult::Complete { items }) = result.as_data() else {
            panic!("{source} is incomplete");
        };
        assert!(items.is_empty(), "{source} offers {items:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_replaces_one_word_inside_a_spaceless_run() {
        for source in ["m^iklama", "mi^klama", "^miklama"] {
            let result = result_at(source, None);
            let data!(CompletionResult::Complete { items }) = result.as_data() else {
                panic!("{source} is incomplete");
            };
            assert_shared_span(source, items, 0, 2, 0, 2);
            let words = words_after_label(source, items, "mi");
            assert_eq!(words[0].text, "mi");
            assert_eq!((words[0].byte_start, words[0].byte_end), (0, 2));
            assert_eq!(words[1].text, "klama");
            assert_eq!((words[1].byte_start, words[1].byte_end), (2, 7));
        }

        let mido = result_at("m^ido", None);
        let data!(CompletionResult::Complete { items }) = mido.as_data() else {
            panic!("mido is incomplete");
        };
        assert_shared_span("m^ido", items, 0, 2, 0, 2);
        let words = words_after_label("m^ido", items, "mi");
        assert_eq!(words[0].text, "mi");
        assert_eq!(words[1].text, "do");
        assert_eq!((words[1].byte_start, words[1].byte_end), (2, 4));

        let comma = result_at("m^i,do", None);
        let data!(CompletionResult::Complete { items }) = comma.as_data() else {
            panic!("mi,do is incomplete");
        };
        assert_shared_span("m^i,do", items, 0, 2, 0, 2);
        let words = words_after_label("m^i,do", items, "mi");
        assert_eq!(words[0].text, "mi");
        assert_eq!(words[1].text, "do");
        assert_eq!((words[1].byte_start, words[1].byte_end), (3, 5));
        let (text, _) = source_at_caret("m^i,do");
        assert_eq!(text.as_bytes()[2], b',');
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_keeps_both_flanks_of_the_word_at_the_cursor() {
        let open = result_at("mikl^ama", None);
        let data!(CompletionResult::Complete { items }) = open.as_data() else {
            panic!("an untimed query is incomplete");
        };
        assert_shared_span("mikl^ama", items, 2, 7, 2, 7);
        let words = words_after_label("mikl^ama", items, "klama");
        assert_eq!(words[0].text, "mi");
        assert_eq!((words[0].byte_start, words[0].byte_end), (0, 2));
        assert_eq!(words[1].text, "klama");
        assert_eq!((words[1].byte_start, words[1].byte_end), (2, 7));

        let timed = result_at("mikl^ama", Some(Duration::ZERO));
        assert!(grammar_timed_out(&timed));
        let timed_items = result_items(&timed);
        assert_shared_span("mikl^ama", timed_items, 2, 7, 2, 7);
        assert!(timed_items.iter().any(|item| item.label == "klama"));

        let open_ba = result_at("mib^ado", None);
        let data!(CompletionResult::Complete { items: ba_items }) = open_ba.as_data() else {
            panic!("an untimed query is incomplete");
        };
        assert_shared_span("mib^ado", ba_items, 2, 4, 2, 4);
        let words = words_after_label("mib^ado", ba_items, "ba");
        assert_eq!(
            words
                .iter()
                .map(|word| (word.text.as_str(), word.byte_start, word.byte_end))
                .collect::<Vec<_>>(),
            vec![("mi", 0, 2), ("ba", 2, 4), ("do", 4, 6)]
        );

        let timed_ba = result_at("mib^ado", Some(Duration::ZERO));
        assert!(grammar_timed_out(&timed_ba));
        let timed_ba_items = result_items(&timed_ba);
        assert_shared_span("mib^ado", timed_ba_items, 2, 4, 2, 4);
        assert!(timed_ba_items.iter().any(|item| item.label == "ba"));
        let timed_words = words_after_label("mikl^ama", timed_items, "klama");
        assert_eq!(
            timed_words
                .iter()
                .map(|word| (word.text.as_str(), word.byte_start, word.byte_end))
                .collect::<Vec<_>>(),
            vec![("mi", 0, 2), ("klama", 2, 7)]
        );
        let timed_ba_words = words_after_label("mib^ado", timed_ba_items, "ba");
        assert_eq!(
            timed_ba_words
                .iter()
                .map(|word| (word.text.as_str(), word.byte_start, word.byte_end))
                .collect::<Vec<_>>(),
            vec![("mi", 0, 2), ("ba", 2, 4), ("do", 4, 6)]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stressed_cluster_completion_replaces_only_the_stressed_word() {
        let source = "m^\u{ed}klama";
        let result = result_at(source, None);
        let data!(CompletionResult::Complete { items }) = result.as_data() else {
            panic!("stressed cluster is incomplete");
        };
        assert_shared_span(source, items, 0, 6, 0, 5);
        let (text, _) = source_at_caret(source);
        let utf16_units = text[..6].encode_utf16().count();
        assert_eq!(utf16_units, 5);
        let words = words_after_label(source, items, "mi");
        assert_eq!(
            words
                .iter()
                .map(|word| (word.text.as_str(), word.byte_start, word.byte_end))
                .collect::<Vec<_>>(),
            vec![("mi", 0, 2), ("ma", 2, 4)]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_omits_a_name_that_would_join_the_next_word() {
        let source = "la .djan. cu klama .i la d^omi";
        let result = result_at(source, None);
        let data!(CompletionResult::Complete { items }) = result.as_data() else {
            panic!("name query is incomplete");
        };
        assert_shared_span(source, items, 25, 27, 25, 27);
        assert!(items.iter().all(|item| item.label != "djan"));
        let words = words_after_label(source, items, "do");
        assert!(
            words
                .iter()
                .any(|word| { word.text == "do" && word.byte_start == 25 && word.byte_end == 27 })
        );
        assert!(
            words
                .iter()
                .any(|word| { word.text == "mi" && word.byte_start == 27 && word.byte_end == 29 })
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn partial_spelling_completes_only_at_the_end_of_one_spelling() {
        let kla = result_at("mi kla^", None);
        let data!(CompletionResult::Complete { items }) = kla.as_data() else {
            panic!("kla is incomplete");
        };
        assert_shared_span("mi kla^", items, 3, 6, 3, 6);
        assert!(items.iter().any(|item| item.label == "klama"));
        let kla_words = words_after_label("mi kla^", items, "klama");
        assert_eq!(
            kla_words
                .iter()
                .map(|word| (word.text.as_str(), word.byte_start, word.byte_end))
                .collect::<Vec<_>>(),
            vec![("mi", 0, 2), ("klama", 3, 8)]
        );

        let gaurki = result_at("mi gaurki'^", None);
        let data!(CompletionResult::Complete { items }) = gaurki.as_data() else {
            panic!("gaurki is incomplete");
        };
        assert_shared_span("mi gaurki'^", items, 3, 10, 3, 10);
        assert!(items.iter().any(|item| item.label == "gaurki'u"));
        let gaurki_words = words_after_label("mi gaurki'^", items, "gaurki'u");
        assert_eq!(
            gaurki_words
                .iter()
                .map(|word| (word.text.as_str(), word.byte_start, word.byte_end))
                .collect::<Vec<_>>(),
            vec![("mi", 0, 2), ("gaurki'u", 3, 11)]
        );

        assert_complete_empty("mi klam^a@@@do");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn quote_and_compound_completion_replaces_one_component() {
        let zo_mi = result_at("zo m^iklama", None);
        let data!(CompletionResult::Complete { items }) = zo_mi.as_data() else {
            panic!("zo query is incomplete");
        };
        assert_shared_span("zo m^iklama", items, 3, 5, 3, 5);
        assert!(items.iter().any(|item| {
            item.label == "mi"
                && matches!(
                    item.provenance.as_data(),
                    data!(CompletionProvenance::UnfilteredQuote)
                )
        }));
        let words = words_after_label("zo m^iklama", items, "mi");
        assert!(
            words
                .iter()
                .any(|word| word.text == "klama" && word.byte_start == 5 && word.byte_end == 10)
        );

        let bu = result_at("mi kl^ama bu", None);
        let data!(CompletionResult::Complete { items }) = bu.as_data() else {
            panic!("bu query is incomplete");
        };
        assert_shared_span("mi kl^ama bu", items, 3, 8, 3, 8);
        let words = words_after_label("mi kl^ama bu", items, "klama");
        assert!(
            words
                .iter()
                .any(|word| word.text == "bu" && word.byte_start == 9 && word.byte_end == 11)
        );

        let zei = result_at("mi zei kl^ama", None);
        let data!(CompletionResult::Complete { items }) = zei.as_data() else {
            panic!("zei query is incomplete");
        };
        assert_shared_span("mi zei kl^ama", items, 7, 12, 7, 12);
        let words = words_after_label("mi zei kl^ama", items, "klama");
        assert!(
            words
                .iter()
                .any(|word| word.text == "mi" && word.byte_start == 0 && word.byte_end == 2)
        );

        let zo_empty = result_at("zo ^", None);
        let data!(CompletionResult::Complete { items }) = zo_empty.as_data() else {
            panic!("zo gap is incomplete");
        };
        assert_shared_span("zo ^", items, 3, 3, 3, 3);
        assert!(items.iter().any(|item| {
            item.label == "ku"
                && matches!(
                    item.provenance.as_data(),
                    data!(CompletionProvenance::UnfilteredQuote)
                )
        }));
        let words = words_after_label("zo ^", items, "ku");
        assert!(
            words
                .iter()
                .any(|word| word.text == "ku" && word.byte_start == 3 && word.byte_end == 5)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn delimited_quotes_offer_no_completion() {
        for source in [
            "zoi gy. kl^ama .gy.",
            "zoi gy. kl^ama",
            "zoi gy. kl^ama .gyy.",
            "la'o gy. klama^",
            "zoi gy. ^ .gy.",
            "zoi gy. klama^ .gy.",
            "zo'oi kl^ama",
            "zoi gy. kl^ama .gy. bu",
            "zoi gy. kl^ama .gy. zei broda",
            "zoi gy. kl^ama .gy. si",
            "zoi gy. ^ .gy. si",
        ] {
            assert_complete_empty(source);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_leading_comma_still_offers_klama() {
        // A comma is not a word break.
        // The edit replaces `kla` and leaves the comma in place.
        let result = result_at(",kla^", None);
        let data!(CompletionResult::Complete { items }) = result.as_data() else {
            panic!("a leading comma is incomplete");
        };
        let item = items
            .iter()
            .find(|item| item.label == "klama")
            .expect("klama is offered");
        assert_eq!(
            (
                item.replacement_span.byte_start,
                item.replacement_span.byte_end
            ),
            (1, 4)
        );
        let words = words_after_label(",kla^", items, "klama");
        assert!(
            words
                .iter()
                .any(|word| word.text == "klama" && word.byte_start == 1)
        );
        let (text, _) = source_at_caret(",kla^");
        assert_eq!(text.as_bytes()[0], b',');
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_trailing_comma_after_kla_still_offers_klama() {
        let result = result_at("mi kla^,", None);
        let data!(CompletionResult::Complete { items }) = result.as_data() else {
            panic!("a trailing comma is incomplete");
        };
        let item = items
            .iter()
            .find(|item| item.label == "klama")
            .expect("klama is offered");
        assert_eq!(
            (
                item.replacement_span.byte_start,
                item.replacement_span.byte_end
            ),
            (3, 6)
        );
        let words = words_after_label("mi kla^,", items, "klama");
        assert!(
            words
                .iter()
                .any(|word| word.text == "mi" && word.byte_start == 0 && word.byte_end == 2)
        );
        let (text, _) = source_at_caret("mi kla^,");
        assert_eq!(text.as_bytes()[6], b',');
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_trailing_comma_after_gaurki_still_offers_the_word() {
        let source = "mi gaurki'^,";
        let result = result_at(source, None);
        let data!(CompletionResult::Complete { items }) = result.as_data() else {
            panic!("a trailing comma is incomplete");
        };
        let item = items
            .iter()
            .find(|item| item.label == "gaurki'u")
            .expect("gaurki'u is offered");
        assert_eq!(
            (
                item.replacement_span.byte_start,
                item.replacement_span.byte_end
            ),
            (3, 10)
        );
        let words = words_after_label(source, items, "gaurki'u");
        assert!(
            words
                .iter()
                .any(|word| word.text == "mi" && word.byte_start == 0 && word.byte_end == 2)
        );
        let (text, _) = source_at_caret(source);
        assert_eq!(text.as_bytes()[10], b',');
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_shorthand_mark_before_a_comma_replaces_only_the_mark() {
        let source = "\u{ed8b}^,";
        let result = result_at(source, None);
        let data!(CompletionResult::Complete { items }) = result.as_data() else {
            panic!("a shorthand mark is incomplete");
        };
        assert!(!items.is_empty(), "{source} offers nothing");
        let (text, _) = source_at_caret(source);
        assert_eq!(text.as_bytes()[3], b',');
        for item in items {
            assert_eq!(
                (
                    item.replacement_span.byte_start,
                    item.replacement_span.byte_end
                ),
                (0, 3),
                "{source} {}",
                item.label
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_shorthand_pair_before_a_comma_replaces_only_the_pair() {
        let source = "\u{ed8b}^\u{eda2},";
        let result = result_at(source, None);
        let data!(CompletionResult::Complete { items }) = result.as_data() else {
            panic!("a shorthand pair is incomplete");
        };
        assert!(!items.is_empty(), "{source} offers nothing");
        let (text, _) = source_at_caret(source);
        assert_eq!(text.as_bytes()[6], b',');
        for item in items {
            assert_eq!(
                (
                    item.replacement_span.byte_start,
                    item.replacement_span.byte_end
                ),
                (0, 6),
                "{source} {}",
                item.label
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shorthand_with_an_unparsed_suffix_offers_nothing() {
        // A later word is not part of the shorthand spelling.
        for source in [
            "\u{ed8b}^klama",
            "mi\u{ed8b}^klama",
            "\u{ed8b}^\u{eda2}klama",
        ] {
            let result = result_at(source, None);
            let data!(CompletionResult::Complete { items }) = result.as_data() else {
                panic!("{source} is incomplete");
            };
            assert!(items.is_empty(), "{source} offers an item");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn quote_completion_keeps_the_following_word() {
        // After `mi`, the grammar does not expect `zei` or `bu`.
        // Inside `lo'u`, the query offers every cmavo.
        // The join keeps that cmavo and the following `do`.
        let zei = result_at("lo'u z^eido le'u", None);
        let zei_items = result_items(&zei);
        assert!(zei_items.iter().any(|item| item.label == "zei"));
        let zei_words = words_after_label("lo'u z^eido le'u", zei_items, "zei");
        assert!(zei_words.iter().any(|word| word.text == "do"));

        let bu = result_at("lo'u b^udo le'u", None);
        let bu_items = result_items(&bu);
        assert!(bu_items.iter().any(|item| item.label == "bu"));
        let bu_words = words_after_label("lo'u b^udo le'u", bu_items, "bu");
        assert!(bu_words.iter().any(|word| word.text == "do"));

        // On `mi z^eido` the grammar offers `zoi`.
        // The edit replaces `zei` only, so `do` stays in the source.
        let zoi = result_at("mi z^eido", None);
        let zoi_items = result_items(&zoi);
        let zoi_item = zoi_items
            .iter()
            .find(|item| item.label == "zoi")
            .expect("zoi is offered");
        assert_eq!(
            (
                zoi_item.replacement_span.byte_start,
                zoi_item.replacement_span.byte_end
            ),
            (3, 6)
        );

        let quoted = result_at("^mido", None);
        let quoted_items = result_items(&quoted);
        for label in ["zoi", "la'o", "zo'oi", "lo'u"] {
            let item = quoted_items
                .iter()
                .find(|item| item.label == label)
                .unwrap_or_else(|| panic!("{label} is missing"));
            assert!(item.replacement_span.byte_end <= 2, "{label} erases do");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn magic_quote_contexts_suppress_or_unfilter_as_modeled_by_morphology() {
        let after_zo = completions_at_marker("zo |");
        assert!(
            has_label(&after_zo, "ku"),
            "the word quoted by zo is not grammar-filtered",
        );

        let inside_lohu = completions_at_marker("lo'u | klama le'u");
        assert!(
            has_label(&inside_lohu, "ku"),
            "words inside lo'u…le'u are not grammar-filtered",
        );

        let inside_zoi = completions_at_marker("zoi gy non|Lojban payload gy");
        assert!(
            inside_zoi.is_empty(),
            "non-Lojban delimited quote payloads have no completion",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cmevla_candidates_are_harvested_from_the_current_document() {
        let items = completions_at_marker("la .xunreblab. cu klama .i la |");
        let name = items
            .iter()
            .find(|item| item.label == "xunreblab")
            .expect("the earlier document cmevla is reusable after la");

        assert_eq!(name.kind, CompletionKind::Cmevla);
        assert_eq!(
            completion_documentation_markdown(&name.documentation),
            "**Word type:** name word (cmevla)",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn adjacent_continue_inserts_a_separator_and_preserves_the_full_set() {
        let separated = completions_at_marker("mi |")
            .into_iter()
            .filter(|item| item.interpretation == CompletionInterpretation::Continue)
            .map(|item| item.label.clone())
            .collect::<BTreeSet<_>>();
        let attached_items = completions_at_marker("mi|");
        let attached = attached_items
            .iter()
            .filter(|item| item.interpretation == CompletionInterpretation::Continue)
            .map(|item| item.label.clone())
            .collect::<BTreeSet<_>>();

        assert_eq!(
            attached, separated,
            "the adjacent cut must preserve the separated cut's full Continue set",
        );
        assert!(
            attached_items
                .iter()
                .filter(|item| item.interpretation == CompletionInterpretation::Continue)
                .all(|item| item.replacement_text == format!(" {}", item.label)),
            "every adjacent Continue edit must insert its own separator",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_on_two_hundred_word_document_is_complete() {
        let text = "mi klama .i ".repeat(67);
        let snapshot = DocumentSnapshot::new(text.clone(), 1);
        let items = complete_items(
            snapshot.completions_with_grammar_time_limit(text.chars().count(), None),
        );
        assert!(!items.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn two_hundred_word_document_completion_stays_within_work_budget() {
        let text = "mi klama .i ".repeat(67);
        let cursor = text.chars().count();
        // The snapshot and the completion step have separate budgets.
        // A moved counter uses the integer midpoint of the normal count and the
        // regression count. A counter the regression leaves unchanged stays open.
        // The snapshot records 0 trials, 0 recovery stores, and 58,231 syntax stores.
        // Commit db0af62b1c (Ref #467) does not move that parse.
        // The syntax ceiling is 3 times 58,231. A parse that does not reuse the
        // syntax memo passes 174,693 stores.
        // The completion step records 0 trials, 0 recovery stores, and 494 syntax stores.
        // Parsing the whole preceding word list records 58,231 syntax stores.
        // The syntax cap is the midpoint, 29,362.
        let SeparateBudgetCompletion {
            result,
            snapshot_work,
            completion_work,
        } = completion_under_separate_budgets(
            text,
            cursor,
            ParserWorkBudget {
                trials: None,
                recovery_memo_stores: None,
                syntax_memo_stores: Some(174_693),
            },
            ParserWorkBudget {
                trials: None,
                recovery_memo_stores: None,
                syntax_memo_stores: Some(29_362),
            },
        );
        assert!(
            !grammar_timed_out(&result),
            "the frozen clock leaves the product deadline open"
        );
        let items = complete_items(result);
        assert!(
            snapshot_work.syntax_memo_stores > 0,
            "the snapshot syntax memo counter recorded no stores"
        );
        assert!(
            completion_work.syntax_memo_stores > 0,
            "the completion syntax memo counter recorded no stores"
        );
        assert!(!items.is_empty(), "the completion returns items");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unavailable_grammar_adds_morphology_but_complete_empty_does_not() {
        let text = "la .xunreblab. cu klama .i  mukti lo nu".to_owned();
        let phrase_start = text
            .find("mukti lo nu")
            .expect("fixture contains the completion phrase");
        let cursor = phrase_start - 1;
        let snapshot = DocumentSnapshot::new(text, 1);
        let dictionary = jbotci_dictionary_data::english();
        let document = snapshot.completion_document_words();
        let cancellation = CompletionCancellationToken::new();
        let replacement_span = SourceSpan::new(None, cursor, cursor, cursor, cursor)
            .expect("the cursor is an ordered empty span");
        let run = new!(CompletionRun {
            byte_start: replacement_span.byte_start,
            byte_end: replacement_span.byte_end,
            char_start: replacement_span.char_start,
            char_end: replacement_span.char_end,
            lexical: true,
            units: Vec::new(),
        });
        let context = new!(CompletionContext {
            snapshot: &snapshot,
            dictionary,
            document_cmevla: &document.names,
            document_words: &document.words,
            cancellation: &cancellation,
            interpretation: CompletionInterpretation::Continue,
            replacement_span,
            run,
            insert_leading_space: false,
            normalized_prefix: Some(LookupPrefix::from_typed("").expect("the empty prefix")),
            suffix_consistent_labels: BTreeSet::new(),
        });
        let mut items = BTreeMap::new();
        context.add_grammar_candidates(Ok(&[]), &mut items);
        assert!(
            items.is_empty(),
            "a complete empty result must not add fallback candidates"
        );
        context.add_grammar_candidates(Err(ContinuationError::TimedOut), &mut items);

        for label in ["ku", "barda", "xunreblab"] {
            assert!(
                items.values().any(|item| {
                    item.label == label
                        && matches!(
                            item.provenance.as_data(),
                            data!(CompletionProvenance::GrammarUnavailable)
                        )
                }),
                "degraded completion must include {label}",
            );
        }

        let mid_word_cursor = phrase_start + "mukti l".len();
        let replacement_span = SourceSpan::new(
            None,
            mid_word_cursor - 1,
            mid_word_cursor + 1,
            mid_word_cursor - 1,
            mid_word_cursor + 1,
        )
        .expect("lo is an ordered span");
        let run = new!(CompletionRun {
            byte_start: replacement_span.byte_start,
            byte_end: replacement_span.byte_end,
            char_start: replacement_span.char_start,
            char_end: replacement_span.char_end,
            lexical: true,
            units: Vec::new(),
        });
        let context = new!(CompletionContext {
            snapshot: &snapshot,
            dictionary,
            document_cmevla: &document.names,
            document_words: &document.words,
            cancellation: &cancellation,
            interpretation: CompletionInterpretation::Extend,
            replacement_span,
            run,
            insert_leading_space: false,
            normalized_prefix: Some(LookupPrefix::from_typed("l").expect("prefix")),
            suffix_consistent_labels: BTreeSet::new(),
        });
        let mut items = BTreeMap::new();
        context.add_grammar_candidates(Ok(&[]), &mut items);
        assert!(
            items.is_empty(),
            "a complete empty result must not add fallback candidates"
        );
        context.add_grammar_candidates(Err(ContinuationError::TimedOut), &mut items);
        let lo = items
            .values()
            .find(|item| item.label == "lo")
            .expect("degraded mid-word completion includes cmavo matching prefix l");
        assert_eq!(lo.replacement_span.char_end, mid_word_cursor + 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn statement_local_error_heavy_completion_is_grammar_filtered() {
        let marked = format!("{}mukti l|o nu", "mi ku .i ".repeat(14));
        let items = completions_at_marker(&marked);
        assert!(has_label(&items, "lo"));
        assert!(!items.iter().any(uses_degraded_grammar_fallback));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn memoized_mid_size_recovery_remains_grammar_filtered() {
        let marked = format!("mi ku .i {}mukti l|o nu", "do klama .i ".repeat(250));
        let items = completions_at_marker(&marked);
        assert!(items.iter().any(|item| item.label == "lo"
            && matches!(
                item.provenance.as_data(),
                data!(CompletionProvenance::Expected { .. })
            )));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_boundary_positions_are_complete() {
        assert_boundary_completion_cases();
    }

    #[cfg(not(feature = "expensive_contracts"))]
    #[requires(size > 0)]
    #[ensures(true)]
    fn assert_statement_local_error_heavy_completion_within_work_budget(
        size: usize,
        snapshot_trial_cap: u64,
        snapshot_recovery_cap: u64,
        snapshot_syntax_cap: u64,
    ) {
        let marked = format!("{}mukti l|o nu", "mi ku .i ".repeat(size));
        let marker_byte = marked.find('|').expect("marker");
        let cursor = marked[..marker_byte].chars().count();
        let SeparateBudgetCompletion {
            result,
            snapshot_work,
            completion_work,
        } = completion_under_separate_budgets(
            marked.replacen('|', "", 1),
            cursor,
            ParserWorkBudget {
                trials: Some(snapshot_trial_cap),
                recovery_memo_stores: Some(snapshot_recovery_cap),
                syntax_memo_stores: Some(snapshot_syntax_cap),
            },
            ParserWorkBudget {
                trials: Some(7),
                recovery_memo_stores: Some(9_052),
                syntax_memo_stores: Some(10_175),
            },
        );
        assert!(
            !grammar_timed_out(&result),
            "the frozen clock leaves the product deadline open"
        );
        eprintln!("SNAPSHOT_WORK: {snapshot_work:?}");
        eprintln!("COMPLETION_WORK: {completion_work:?}");
        let items = complete_items(result);
        assert!(
            snapshot_work.syntax_memo_stores > 0,
            "the snapshot syntax memo counter recorded no stores"
        );
        assert!(
            completion_work.syntax_memo_stores > 0,
            "the completion syntax memo counter recorded no stores"
        );
        assert!(items.iter().any(|item| item.label == "lo"));
    }

    #[cfg(not(feature = "expensive_contracts"))]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn statement_local_error_heavy_completion_stays_within_work_budget() {
        // The snapshot and the completion step have separate budgets.
        // The snapshot records 15 trials, 19,216 recovery stores, and 40,520 syntax stores.
        // Forcing recovered successes into the sensitive table (#1191) records
        // 36,113 recovery stores. Disabling shared lookups records 154,414.
        // The trial cap is 3 times 15, which is 45. It stops a memo-answered trial loop.
        // The recovery cap is the midpoint of the normal and smaller defect counts.
        // The syntax cap is 2 times 40,520, which is 81,040. It stops a hang.
        // The completion step records 0 trials, 0 recovery stores, and 706 syntax stores.
        // Parsing the whole preceding word list (Ref #467) records 14 trials,
        // 18,105 recovery stores, and 19,644 syntax stores.
        // The completion caps are the integer midpoints of those counts.
        assert_statement_local_error_heavy_completion_within_work_budget(14, 45, 27_664, 81_040);
    }

    #[cfg(not(feature = "expensive_contracts"))]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn larger_statement_local_error_heavy_completion_stays_within_work_budget() {
        // The snapshot records 57 trials, 70,708 recovery stores, and 151,820 syntax stores.
        // Forcing recovered successes into the sensitive table records 317,429.
        // Disabling shared lookups records 2,038,114.
        // The trial cap is 3 times 57, which is 171.
        // The recovery cap is the midpoint of the normal and smaller defect counts.
        // The syntax cap is 2 times 151,820, which is 303,640.
        assert_statement_local_error_heavy_completion_within_work_budget(56, 171, 194_068, 303_640);
    }

    #[cfg(not(feature = "expensive_contracts"))]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mid_size_recovery_completion_stays_within_work_budget() {
        let marked = format!("mi ku .i {}mukti l|o nu", "do klama .i ".repeat(250));
        let marker_byte = marked.find('|').expect("marker");
        let cursor = marked[..marker_byte].chars().count();
        // The snapshot and the completion step have separate budgets.
        // The snapshot records 2 trials, 194,951 recovery stores, and 220,418 syntax stores.
        // #1191 moves those stores by about 8 percent on this document.
        // The statement-local test keeps that guard.
        // This snapshot guards a parse that does not reuse the syntax memo.
        // That walk passes 663,372 syntax stores. Recovery stays at or under 584,853.
        // The syntax cap is 2 times the normal count, which is 440,836.
        // The recovery cap is 3 times the normal count, which is 584,853.
        // The trial cap is 3 times the normal count, which is 6.
        // The recovery and trial caps keep this scope bounded. The syntax cap is the no-replay guard.
        // The completion step records 0 trials, 0 recovery stores, and 706 syntax stores.
        // Parsing the whole preceding word list (Ref #467) records 1 trial,
        // 388,758 recovery stores, and 435,017 syntax stores.
        // The trial counter stays open. A cap of 0 is the only integer below 1,
        // and that cap fails a correct parse that adds one trial.
        // The store caps are the integer midpoints of 0 and those regression counts.
        let SeparateBudgetCompletion {
            result,
            snapshot_work,
            completion_work,
        } = completion_under_separate_budgets(
            marked.replacen('|', "", 1),
            cursor,
            ParserWorkBudget {
                trials: Some(6),
                recovery_memo_stores: Some(584_853),
                syntax_memo_stores: Some(440_836),
            },
            ParserWorkBudget {
                trials: None,
                recovery_memo_stores: Some(194_379),
                syntax_memo_stores: Some(217_861),
            },
        );
        assert!(
            !grammar_timed_out(&result),
            "the frozen clock leaves the product deadline open"
        );
        let items = complete_items(result);
        assert!(
            snapshot_work.syntax_memo_stores > 0,
            "the snapshot syntax memo counter recorded no stores"
        );
        assert!(
            completion_work.syntax_memo_stores > 0,
            "the completion syntax memo counter recorded no stores"
        );
        assert!(items.iter().any(|item| item.label == "lo"));
    }

    #[cfg(not(feature = "expensive_contracts"))]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn boundary_positions_obey_grammar_deadline() {
        // The product deadline stays active in debug and release builds.
        // The test clock replaces elapsed time to test open and expired states.
        let marked_sources = [
            "mi klama le |zarci",
            "mi tavla .|alis.",
            "mi klama .i |sruma",
            "|sruma",
            "mi klama |",
            "ne'i zo'e le mamta ku |zvati",
            ".i la prux. ba'o |sruma lo du'u le ckule cipra ku frili ra",
        ];
        for marked in marked_sources {
            let marker_byte = marked.find('|').expect("fixture contains a cursor marker");
            let cursor = marked[..marker_byte].chars().count();
            let text = marked.replacen('|', "", 1);
            let snapshot = DocumentSnapshot::new(text, 1);
            let open = {
                let _clock = ContinuationTestClock::elapsed(Duration::ZERO);
                snapshot.completions(cursor)
            };
            assert!(
                !grammar_timed_out(&open),
                "{marked}: a frozen clock leaves the product deadline open"
            );
            let closed = {
                let _clock = ContinuationTestClock::elapsed(COMPLETION_GRAMMAR_TIME_LIMIT);
                snapshot.completions(cursor)
            };
            assert!(
                grammar_timed_out(&closed),
                "{marked}: the product deadline reports a grammar timeout"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cancelled_completion_stops_before_boundary_candidate_expansion() {
        let text = ".i la prux. ba'o sruma lo du'u le ckule cipra ku frili ra";
        let cursor = text.find("sruma").expect("fixture contains sruma");
        let snapshot = DocumentSnapshot::new(text.to_owned(), 1);
        let cancellation = CompletionCancellationToken::new();
        cancellation.cancel();

        let result = snapshot.completions_cancellable(cursor, &cancellation);
        assert!(
            matches!(result.as_data(), data!(CompletionResult::Incomplete { items, reason }) if items.is_empty() && *reason == CompletionIncompleteReason::Cancelled)
        );
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn pre_cancelled_completion_skips_prefix_recognition() {
        let snapshot = DocumentSnapshot::new("mi klama le zarci".to_owned(), 1);
        let cursor = "mi klama le za".chars().count();
        // A frozen clock keeps the product one-second deadline open, so a slow
        // machine cannot turn this call into a grammar timeout.
        let (open, visits) = {
            let _clock = ContinuationTestClock::elapsed(Duration::ZERO);
            jbotci_morphology::with_cmevla_boundary_budget(usize::MAX, || {
                snapshot.completions_cancellable(cursor, &CompletionCancellationToken::new())
            })
        };
        assert!(visits > 0, "a clear token reaches prefix recognition");
        assert!(
            matches!(
                open.as_data(),
                data!(CompletionResult::Complete { items }) if !items.is_empty()
            ),
            "a clear token finishes prefix recognition, but the result is {open:?}"
        );
        let cancellation = CompletionCancellationToken::new();
        cancellation.cancel();

        let (result, _) = jbotci_morphology::with_cmevla_boundary_budget(0, || {
            snapshot.completions_cancellable(cursor, &cancellation)
        });
        assert!(
            matches!(result.as_data(), data!(CompletionResult::Incomplete { items, reason }) if items.is_empty() && *reason == CompletionIncompleteReason::Cancelled)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zero_limit_marks_morphology_fallback_incomplete() {
        let snapshot = DocumentSnapshot::new("mí klama le bar".to_owned(), 1);
        let result = snapshot.completions_with_grammar_time_limit(
            snapshot.text.chars().count(),
            Some(Duration::ZERO),
        );
        let data!(CompletionResult::Incomplete { items, reason }) = result.as_data() else {
            panic!("zero limit must be incomplete")
        };
        assert_eq!(
            *reason,
            CompletionIncompleteReason::Grammar {
                cause: ContinuationError::TimedOut
            }
        );
        assert!(
            items
                .iter()
                .any(|item| item.label == "barda" && uses_degraded_grammar_fallback(item))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn document_cmevla_completions_use_canonical_apostrophes() {
        for source in [
            "la .dja'ans. cu klama .i la |",
            "la .dja\u{02bc}ans. cu klama .i la |",
            "la .dja\u{2019}ans. cu klama .i la |",
            "la .djahans. cu klama .i la |",
        ] {
            let labels = completions_at_marker(source)
                .into_iter()
                .filter(|item| item.kind == CompletionKind::Cmevla)
                .map(|item| (item.label.clone(), item.replacement_text.clone()))
                .collect::<Vec<_>>();
            assert!(
                labels.iter().any(|(label, replacement)| {
                    label == "dja'ans" && (replacement == "dja'ans" || replacement == " dja'ans")
                }),
                "{source}: {labels:?}"
            );
            assert!(
                labels.iter().all(|(label, _)| label == "dja'ans"),
                "{source}: {labels:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn brivla_completion_keeps_the_best_scored_shared_key() {
        for source in ["mi gaurki|", "mi gaurki'|", "mi gaurki\u{02bc}|"] {
            let labels = completions_at_marker(source)
                .into_iter()
                .filter(|item| item.kind == CompletionKind::Brivla)
                .map(|item| item.label.clone())
                .collect::<Vec<_>>();
            assert!(
                labels.iter().any(|label| label == "gaurki'u"),
                "{source}: {labels:?}"
            );
            assert!(
                labels.iter().all(|label| label != "gaurkihu"),
                "{source}: {labels:?}"
            );
        }
    }

    #[requires(source.matches('^').count() == 1)]
    #[ensures(true)]
    fn items_at(source: &str, limit: Option<Duration>) -> Vec<CompletionItem> {
        match result_at(source, limit).into_data() {
            data!(CompletionResult::Complete { items })
            | data!(CompletionResult::Incomplete { items, .. }) => items,
        }
    }

    #[requires(source.matches('^').count() == 1)]
    #[ensures(true)]
    fn require_item<'item>(
        source: &str,
        items: &'item [CompletionItem],
        label: &str,
    ) -> &'item CompletionItem {
        items
            .iter()
            .find(|item| item.label == label)
            .unwrap_or_else(|| panic!("{source} has no {label}"))
    }

    #[requires(true)]
    #[ensures(true)]
    fn require_item_at<'item>(
        source: &str,
        items: &'item [CompletionItem],
        label: &str,
        byte_start: usize,
        byte_end: usize,
    ) -> &'item CompletionItem {
        items
            .iter()
            .find(|item| {
                item.label == label
                    && item.replacement_span.byte_start == byte_start
                    && item.replacement_span.byte_end == byte_end
            })
            .unwrap_or_else(|| panic!("{source} has no {label} at {byte_start}..{byte_end}"))
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_span(source: &str, item: &CompletionItem, byte_start: usize, byte_end: usize) {
        assert_eq!(
            (
                item.replacement_span.byte_start,
                item.replacement_span.byte_end
            ),
            (byte_start, byte_end),
            "{source} {}",
            item.label
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_unfiltered(source: &str, item: &CompletionItem) {
        assert!(
            matches!(
                item.provenance.as_data(),
                data!(CompletionProvenance::UnfilteredQuote)
            ),
            "{source} {} is filtered",
            item.label
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_fallback(source: &str, item: &CompletionItem) {
        assert!(
            matches!(
                item.provenance.as_data(),
                data!(CompletionProvenance::GrammarUnavailable)
            ),
            "{source} {} is not the fallback",
            item.label
        );
    }

    #[requires(source.matches('^').count() == 1)]
    #[ensures(true)]
    fn apply_item(source: &str, item: &CompletionItem) -> String {
        let (mut text, _) = source_at_caret(source);
        text.replace_range(
            item.replacement_span.byte_start..item.replacement_span.byte_end,
            &item.replacement_text,
        );
        text
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn skipped_hesitation_keeps_completion_quote_scope() {
        let mut failed = Vec::new();
        for limit in [None, Some(Duration::ZERO)] {
            for (marked, start, end) in [
                ("zo ^", 3, 3),
                ("zo y^", 3, 4),
                ("zo y'^", 3, 5),
                ("zo y'y^", 3, 6),
                ("mi zo y^", 6, 7),
                ("la .yvan. klama .i mi zo y^", 25, 26),
                ("mi zo y^do", 6, 7),
                ("mi lo'ai y^do sa'ai le'ai klama", 9, 10),
            ] {
                let result = result_at(marked, limit);
                let items = result_items(&result);
                let (source, cursor) = source_at_caret(marked);
                let expected = format!("{}y'y{}", &source[..start], &source[end..]);
                let unfiltered_at = |label: &str, byte_start, byte_end, edited: &str| {
                    let interpretation = if byte_start == cursor {
                        CompletionInterpretation::Continue
                    } else {
                        CompletionInterpretation::Extend
                    };
                    items.iter().any(|item| {
                        item.label == label
                            && item.interpretation == interpretation
                            && item.replacement_span.byte_start == byte_start
                            && item.replacement_span.byte_end == byte_end
                            && (
                                item.replacement_span.char_start,
                                item.replacement_span.char_end,
                            ) == (byte_start, byte_end)
                            && matches!(
                                item.provenance.as_data(),
                                data!(CompletionProvenance::UnfilteredQuote)
                            )
                            && apply_item(marked, item) == edited
                    })
                };
                let mut passed = unfiltered_at("y'y", start, end, &expected);
                match marked {
                    "zo y^" => passed &= unfiltered_at("klama", end, end, "zo y klama"),
                    "la .yvan. klama .i mi zo y^" => {
                        passed &= unfiltered_at("y", start, end, &source)
                            && unfiltered_at("yvan", start, end, "la .yvan. klama .i mi zo yvan");
                    }
                    "mi zo y^do" | "mi lo'ai y^do sa'ai le'ai klama" => {
                        passed &=
                            items.iter().all(|item| {
                                item.interpretation == CompletionInterpretation::Extend
                                    && (
                                        item.replacement_span.byte_start,
                                        item.replacement_span.byte_end,
                                    ) == (start, end)
                                    && matches!(
                                        item.provenance.as_data(),
                                        data!(CompletionProvenance::UnfilteredQuote)
                                    )
                            }) && items.iter().any(|item| item.label == "y" && item.preselect);
                    }
                    _ => {}
                }
                eprintln!(
                    "{marked} {limit:?}: {}",
                    if passed { "PASS" } else { "FAIL" }
                );
                if !passed {
                    failed.push((marked, limit));
                }
            }

            for marked in ["zo'oi y^", "zoi gy. y^", "mi fa'o y^"] {
                let result = result_at(marked, limit);
                let passed = matches!(result.as_data(), data!(CompletionResult::Complete { items }) if items.is_empty());
                eprintln!(
                    "{marked} {limit:?}: {}",
                    if passed { "PASS" } else { "FAIL" }
                );
                if !passed {
                    failed.push((marked, limit));
                }
            }

            let marked = "mi y^do";
            let (text, cursor) = source_at_caret(marked);
            let snapshot = DocumentSnapshot::new(text, 1);
            let cuts = snapshot.completion_cuts(snapshot.line_index.offsets_for_char(cursor));
            let result = snapshot.completions_with_grammar_time_limit(cursor, limit);
            let passed = matches!(cuts.as_slice(), [cut]
                if cut.context == CursorCompletionContext::Grammar
                    && cut.interpretation == CompletionInterpretation::Extend
                    && (cut.span.char_start, cut.span.char_end) == (3, 4))
                && result_items(&result).iter().all(|item| {
                    (
                        item.replacement_span.char_start,
                        item.replacement_span.char_end,
                    ) == (3, 4)
                        && !matches!(
                            item.provenance.as_data(),
                            data!(CompletionProvenance::UnfilteredQuote)
                        )
                });
            eprintln!(
                "{marked} {limit:?}: {}",
                if passed { "PASS" } else { "FAIL" }
            );
            if !passed {
                failed.push((marked, limit));
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn source_positions_keep_their_completion_scope() {
        use CompletionInterpretation::{Continue, Extend};

        let quoted = [
            ("zo ^y", 3..4, Continue, "y'y", "zo y'y"),
            ("zo ^y do", 3..4, Continue, "y'y", "zo y'y do"),
            ("zo ^y do si", 3..4, Continue, "y'y", "zo y'y do si"),
            ("zo ^yy klama", 3..5, Continue, "y'y", "zo y'y klama"),
            ("zo y^y klama", 3..5, Extend, "y'y", "zo y'y klama"),
            (
                "lo'ai ^y do le'ai",
                6..7,
                Continue,
                "y'y",
                "lo'ai y'y do le'ai",
            ),
            (
                "lo'ai y^y do le'ai",
                6..8,
                Extend,
                "y'y",
                "lo'ai y'y do le'ai",
            ),
            (
                "lo'ai ^yydo le'ai",
                6..8,
                Continue,
                "y'y",
                "lo'ai y'ydo le'ai",
            ),
            ("ma'oi ^", 6..6, Continue, "ku", "ma'oi ku"),
            ("ma'oi ^ku", 6..8, Continue, "ku", "ma'oi ku"),
            ("ma'oi k^u", 6..8, Extend, "ku", "ma'oi ku"),
            ("zo ^  y do", 3..3, Continue, "y'y", "zo y'y  y do"),
            ("zo y^do", 3..4, Extend, "y'y", "zo y'ydo"),
        ];
        let grammar_gaps = [
            ("zoi ^", 4..4, "gy", "zoi gy"),
            ("la'o ^", 5..5, "gy", "la'o gy"),
            ("zoi ^  gy. payload", 4..4, "gy", "zoi gy  gy. payload"),
            ("míkla,^", 6..6, "mi", "míkla,mi"),
        ];
        let mut failed = Vec::new();
        for limit in [None, Some(Duration::ZERO)] {
            for (source, span, interpretation, label, expected) in &quoted {
                let result = result_at(source, limit);
                let items = result_items(&result);
                let passed = matches!(result.as_data(), data!(CompletionResult::Complete { .. }))
                    && items.iter().all(|item| {
                        item.interpretation == *interpretation
                            && (item.replacement_span.char_start..item.replacement_span.char_end)
                                == *span
                            && matches!(
                                item.provenance.as_data(),
                                data!(CompletionProvenance::UnfilteredQuote)
                            )
                    })
                    && items
                        .iter()
                        .any(|item| item.label == *label && apply_item(source, item) == *expected);
                if !passed {
                    failed.push((*source, limit, items.len()));
                }
            }
            for (source, span, label, expected) in &grammar_gaps {
                let (text, cursor) = source_at_caret(source);
                let snapshot = DocumentSnapshot::new(text, 1);
                let cuts = snapshot.completion_cuts(snapshot.line_index.offsets_for_char(cursor));
                let result = snapshot.completions_with_grammar_time_limit(cursor, limit);
                let items = result_items(&result);
                let passed = matches!(cuts.as_slice(), [cut]
                    if cut.context == CursorCompletionContext::Grammar
                        && cut.interpretation == Continue
                        && (cut.span.char_start..cut.span.char_end) == *span)
                    && items.iter().all(|item| {
                        item.interpretation == Continue
                            && (item.replacement_span.char_start..item.replacement_span.char_end)
                                == *span
                            && !matches!(
                                item.provenance.as_data(),
                                data!(CompletionProvenance::UnfilteredQuote)
                            )
                    })
                    && (limit.is_none()
                        || grammar_timed_out(&result)
                            && items.iter().any(|item| {
                                item.label == *label && apply_item(source, item) == *expected
                            }));
                if !passed {
                    failed.push((*source, limit, items.len()));
                }
            }
            for source in ["zo'oi ^y", "zoi gy. ^y", "mi fa'o ^y"] {
                let result = result_at(source, limit);
                let items = result_items(&result);
                if !matches!(result.as_data(), data!(CompletionResult::Complete { .. }))
                    || !items.is_empty()
                {
                    failed.push((source, limit, items.len()));
                }
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_edges_keep_the_left_source_word() {
        for limit in [None, Some(Duration::ZERO)] {
            assert_shared_edges_keep_the_left_source_word(limit);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_shared_edges_keep_the_left_source_word(limit: Option<Duration>) {
        let cases = [
            ("mi si^do klama", 3..5, Some(("si'u", "mi si'udo klama"))),
            ("li 2 si^1", 5..7, Some(("si'u", "li 2 si'u1"))),
            ("li 2 si^1.2", 5..7, Some(("si'u", "li 2 si'u1.2"))),
            ("mi si^zo kla", 3..5, Some(("si'u", "mi si'uzo kla"))),
            ("mi si^zo klama", 3..5, Some(("si'u", "mi si'uzo klama"))),
            ("li 2 sa^1", 5..7, Some(("sa", "li 2 sa1"))),
            ("li 2 su^1", 5..7, Some(("su", "li 2 su1"))),
            ("li 2 y^1", 5..6, Some(("y", "li 2 y1"))),
            ("mi zo y^do", 6..7, None),
            ("mi y^do", 3..4, None),
            ("li 2 si^1 si", 5..7, Some(("si'u", "li 2 si'u1 si"))),
            ("mi si^zo'oi do", 3..5, Some(("si'u", "mi si'uzo'oi do"))),
            ("y^do", 0..1, None),
            ("li 1^.2 si si", 3..4, None),
        ];
        let mut failed = Vec::new();
        for (marked, span, named) in cases {
            let (text, cursor) = source_at_caret(marked);
            let snapshot = DocumentSnapshot::new(text, 1);
            let cuts = snapshot.completion_cuts(snapshot.line_index.offsets_for_char(cursor));
            let result = snapshot.completions_with_grammar_time_limit(cursor, limit);
            let items = result_items(&result);
            let correct_cut = cuts.len() == 1
                && cuts[0].interpretation == CompletionInterpretation::Extend
                && (cuts[0].span.char_start..cuts[0].span.char_end) == span;
            let correct_edits = items.iter().all(|item| {
                item.interpretation == CompletionInterpretation::Extend
                    && (item.replacement_span.char_start..item.replacement_span.char_end) == span
            });
            let named_edit = limit.is_none()
                || named.is_none_or(|(label, expected)| {
                    items
                        .iter()
                        .any(|item| item.label == label && apply_item(marked, item) == expected)
                });
            let passed = correct_cut && correct_edits && named_edit;
            eprintln!(
                "{marked} {limit:?}: {}",
                if passed { "PASS" } else { "FAIL" }
            );
            if !passed {
                eprintln!(
                    "  cuts {cuts:?}, {} items, named edit: {named_edit}",
                    items.len()
                );
                failed.push(marked);
            }
        }
        for (marked, span, label, edited) in [
            ("li 2 si ^1", 8..9, "re", "li 2 si re"),
            ("^do", 0..2, "mi", "mi"),
        ] {
            let (text, cursor) = source_at_caret(marked);
            let snapshot = DocumentSnapshot::new(text, 1);
            let cuts = snapshot.completion_cuts(snapshot.line_index.offsets_for_char(cursor));
            let result = snapshot.completions_with_grammar_time_limit(cursor, limit);
            let items = result_items(&result);
            let passed = matches!(cuts.as_slice(), [cut]
                if cut.interpretation == CompletionInterpretation::Continue
                    && (cut.span.char_start..cut.span.char_end) == span)
                && items.iter().all(|item| {
                    item.interpretation == CompletionInterpretation::Continue
                        && (item.replacement_span.char_start..item.replacement_span.char_end)
                            == span
                })
                && (limit.is_none()
                    || items
                        .iter()
                        .any(|item| item.label == label && apply_item(marked, item) == edited));
            eprintln!(
                "{marked} {limit:?}: {}",
                if passed { "PASS" } else { "FAIL" }
            );
            if !passed {
                failed.push(marked);
            }
        }
        let marked = "mi si^";
        let (text, cursor) = source_at_caret(marked);
        let snapshot = DocumentSnapshot::new(text, 1);
        let cuts = snapshot.completion_cuts(snapshot.line_index.offsets_for_char(cursor));
        let result = snapshot.completions_with_grammar_time_limit(cursor, limit);
        let items = result_items(&result);
        let passed = matches!(cuts.as_slice(), [word, after]
            if word.interpretation == CompletionInterpretation::Extend
                && (word.span.char_start, word.span.char_end) == (3, 5)
                && after.interpretation == CompletionInterpretation::Continue
                && after.after_word
                && (after.span.char_start, after.span.char_end) == (5, 5))
            && items.iter().all(|item| match item.interpretation {
                CompletionInterpretation::Extend => {
                    (
                        item.replacement_span.char_start,
                        item.replacement_span.char_end,
                    ) == (3, 5)
                }
                CompletionInterpretation::Continue => {
                    (
                        item.replacement_span.char_start,
                        item.replacement_span.char_end,
                    ) == (5, 5)
                        && item.replacement_text.starts_with(' ')
                }
            })
            && (limit.is_none()
                || (items
                    .iter()
                    .any(|item| item.label == "si'u" && apply_item(marked, item) == "mi si'u")
                    && items
                        .iter()
                        .any(|item| item.label == "mi" && apply_item(marked, item) == "mi si mi")));
        eprintln!(
            "{marked} {limit:?}: {}",
            if passed { "PASS" } else { "FAIL" }
        );
        if !passed {
            failed.push(marked);
        }
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_decimal_digit_keeps_pi_re() {
        for limit in [None, Some(Duration::ZERO)] {
            let source = "li ^1.2";
            let items = items_at(source, limit);
            assert!(
                items.iter().all(|item| {
                    item.label != "pa"
                        || item.replacement_span.byte_start != 3
                        || item.replacement_span.byte_end != 4
                }),
                "{source} offers pa at 3..4 under {limit:?}"
            );
            for item in &items {
                let words = leaf_words(&DocumentSnapshot::new(apply_item(source, item), 1));
                assert!(
                    words
                        .windows(2)
                        .any(|pair| pair[0].text == "." && pair[1].text == "2"),
                    "{source} item {} drops pi re: {words:?}",
                    item.label
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_finished_digit_inserts_one_space() {
        for (source, at) in [("li 1^", 4_usize), ("li 1.2^", 6)] {
            let items = items_at(source, Some(Duration::ZERO));
            let item = require_item(source, &items, "pa");
            assert_eq!(item.interpretation, CompletionInterpretation::Continue);
            assert_eq!(item.replacement_text, " pa", "{source}");
            assert_span(source, item, at, at);
            assert_eq!(
                apply_item(source, item),
                format!("{} pa", source.trim_end_matches('^'))
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zo_prefixes_offer_klama_on_a_fresh_request() {
        for (source, end) in [
            ("zo k^", 4_usize),
            ("zo kl^", 5),
            ("zo kla^", 6),
            ("zo klam^", 7),
            ("zo klama^", 8),
        ] {
            let result = result_at(source, None);
            let data!(CompletionResult::Complete { items }) = result.as_data() else {
                panic!("{source} is incomplete");
            };
            let item = require_item_at(source, items, "klama", 3, end);
            assert_unfiltered(source, item);
            assert_eq!(item.interpretation, CompletionInterpretation::Extend);
            assert_eq!(apply_item(source, item), "zo klama");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_failed_zo_keeps_the_following_text() {
        let source = "mi zo kla^ .i do cadzu";
        let result = result_at(source, None);
        let data!(CompletionResult::Complete { items }) = result.as_data() else {
            panic!("{source} is incomplete");
        };
        let item = require_item_at(source, items, "klama", 6, 9);
        assert_unfiltered(source, item);
        assert_eq!(apply_item(source, item), "mi zo klama .i do cadzu");

        let comma = "zo kla^,.i do cadzu";
        let items = complete_items(result_at(comma, None));
        let item = require_item_at(comma, &items, "klama", 3, 6);
        assert_unfiltered(comma, item);
        assert_eq!(apply_item(comma, item), "zo klama,.i do cadzu");

        let apostrophe = "zo gaurki'^";
        let result = result_at(apostrophe, None);
        let data!(CompletionResult::Complete { items }) = result.as_data() else {
            panic!("{apostrophe} is incomplete");
        };
        let item = require_item_at(apostrophe, items, "gaurki'u", 3, 10);
        assert_unfiltered(apostrophe, item);
        assert_eq!(apply_item(apostrophe, item), "zo gaurki'u");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_failed_operand_keeps_its_span() {
        let lohu = "lo'u kla^ le'u";
        let items = complete_items(result_at(lohu, None));
        let item = require_item_at(lohu, &items, "klama", 5, 8);
        assert_unfiltered(lohu, item);
        assert_eq!(apply_item(lohu, item), "lo'u klama le'u");

        for (source, label, start, end, expected) in [
            ("mi zei kla^", "klama", 7, 10, "mi zei klama"),
            ("mi zo^", "zoi", 3, 5, "mi zoi"),
        ] {
            let items = items_at(source, Some(Duration::ZERO));
            let item = require_item_at(source, &items, label, start, end);
            assert_fallback(source, item);
            assert_eq!(apply_item(source, item), expected);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_erased_word_is_replaced() {
        for limit in [None, Some(Duration::ZERO)] {
            let start = "mi ^klama si do";
            let items = items_at(start, limit);
            let item = require_item(start, &items, "mi");
            assert_span(start, item, 3, 8);
            assert_eq!(apply_item(start, item), "mi mi si do");
            assert!(
                items.iter().all(|item| {
                    item.replacement_span.byte_start != 3 || item.replacement_span.byte_end != 3
                }),
                "{start} inserts at 3"
            );

            let inside = "mi kl^ama si do";
            let items = items_at(inside, limit);
            let item = require_item(inside, &items, "klama");
            assert_span(inside, item, 3, 8);
            assert!(item.preselect, "{inside}");
            assert_eq!(apply_item(inside, item), "mi klama si do");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_zoi_word_quote_stays_empty() {
        for source in ["zo'oi ^do", "zo'oi ^do si"] {
            for limit in [None, Some(Duration::ZERO)] {
                let result = result_at(source, limit);
                let data!(CompletionResult::Complete { items }) = result.as_data() else {
                    panic!("{source} is incomplete under {limit:?}");
                };
                assert!(items.is_empty(), "{source} offers {items:?}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_keeps_the_words_before_a_failed_quote_operand() {
        let source = "lo'u m^i kla le'u";
        let items = items_at(source, None);
        let item = require_item_at(source, &items, "mi", 5, 7);
        assert_unfiltered(source, item);

        let failed = "lo'u mi ^kla le'u";
        let items = complete_items(result_at(failed, None));
        let item = require_item_at(failed, &items, "klama", 8, 11);
        assert_unfiltered(failed, item);
        assert_eq!(apply_item(failed, item), "lo'u mi klama le'u");
    }

    /// Every edit replaces exactly `span`, and `label` keeps the text on both sides.
    ///
    /// At the start of the span the edit is Continue. Inside it the edit is Extend.
    #[requires(source.matches('^').count() == 1 && span.start < span.end)]
    #[ensures(true)]
    fn replaces_span(
        source: &str,
        span: &Range<usize>,
        label: &str,
        limit: Option<Duration>,
        unfiltered: bool,
    ) -> bool {
        let (text, cursor) = source_at_caret(source);
        let result = result_at(source, limit);
        let items = result_items(&result);
        let interpretation = if cursor == span.start {
            CompletionInterpretation::Continue
        } else {
            CompletionInterpretation::Extend
        };
        let before = text.chars().take(span.start).collect::<String>();
        let after = text.chars().skip(span.end).collect::<String>();
        let expected = format!("{before}{label}{after}");
        grammar_timed_out(&result) == (limit.is_some() && !unfiltered)
            && items.iter().all(|item| {
                item.interpretation == interpretation
                    && (item.replacement_span.char_start..item.replacement_span.char_end) == *span
                    && matches!(
                        item.provenance.as_data(),
                        data!(CompletionProvenance::UnfilteredQuote)
                    ) == unfiltered
            })
            && items
                .iter()
                .any(|item| item.label == label && apply_item(source, item) == expected)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_isolated_typo_is_replaced_at_every_position() {
        // The two labels are the named items at limit 0 and without a limit.
        let typos = [
            ("l'e la .bab. cmene la .bab.", 0..=1, 0..3, "lu'e", "lu'e"),
            (
                "lu mi klama lo zarci seisa'a la .djan. cusku be dei l'u",
                52..=53,
                52..55,
                "li'u",
                "li'u",
            ),
            ("kixta'", 0..=3, 0..6, "kixsku", "kixsku"),
            ("nancypali", 0..=4, 0..9, "nanca", "nanca"),
            ("mmtypatfu", 0..=1, 0..9, "mamta", "mamta"),
            ("li ci na' su'i vo du li pare", 6..=8, 6..9, "na'e", "na'e"),
            ("ta cmau (nixli bo ckule)", 3..=6, 3..7, "cmalu", "cmalu"),
            (
                "la cribe pu fnti le lisri",
                12..=13,
                12..16,
                "finti",
                "finti",
            ),
            ("mi lo'ai fa' le'ai klama", 9..=11, 9..12, "fa'o", "famti"),
            ("bu f'o si", 3..=4, 3..6, "fa'o", "finti"),
            ("zei f'o si", 4..=5, 4..7, "fa'o", "finti"),
            ("mi fa'", 3..=5, 3..6, "fa'o", "famti"),
            ("z'oi y", 0..=1, 0..4, "zo'oi", "zo'oi"),
            ("z'oi do si", 0..=1, 0..4, "zo'oi", "zo'oi"),
            ("miy bu klama", 0..=2, 0..3, "mi", "mi"),
            ("li 12.34 cu nmcu", 12..=13, 12..16, "namcu", "namcu"),
            ("m,i,do klma", 7..=9, 7..11, "klama", "klama"),
            ("mi ,klma, do", 4..=6, 4..8, "klama", "klama"),
            // Bytes and characters differ here, and the typo is not on line 0.
            (
                "mi cusku zoi gy. día 🙂 .gy.\n.i ta cmau",
                34..=37,
                34..38,
                "cmalu",
                "cmalu",
            ),
        ];
        let mut failed = Vec::new();
        for (text, columns, span, at_zero, unlimited) in typos {
            for column in columns {
                let mut source = text.chars().collect::<Vec<_>>();
                source.insert(column, '^');
                let source = source.into_iter().collect::<String>();
                for (limit, label) in [(Some(Duration::ZERO), at_zero), (None, unlimited)] {
                    if !replaces_span(&source, &span, label, limit, false) {
                        failed.push((source.clone(), limit));
                    }
                }
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_failed_spelling_keeps_its_quote_scope() {
        let mut failed = Vec::new();
        for limit in [None, Some(Duration::ZERO)] {
            for (source, span, label, unfiltered) in [
                ("zo kl^ma", 3..7, "klama", true),
                ("ma'oi ^klma", 6..10, "klama", true),
                ("lo'u mi ^kla le'u", 8..11, "klama", true),
                ("z^oi y", 0..3, "zoi", false),
                ("zoi ^y do", 4..5, "gy", false),
                ("la'o y^y", 5..7, "y'y", false),
            ] {
                if !replaces_span(source, &span, label, limit, unfiltered) {
                    failed.push((source, limit));
                }
            }
            for source in [
                "li 2 ^s1.2",
                "li 2 s^1.2",
                "s^1",
                "mi klam^a@@@do",
                "zo'oi kl^ma si",
                "zoi gy. kl^ma .gy.",
                "zoi gy. kl^ma",
                "mi fa'o kl^ma",
            ] {
                let result = result_at(source, limit);
                if grammar_timed_out(&result) || !result_items(&result).is_empty() {
                    failed.push((source, limit));
                }
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn text_joined_to_a_typo_keeps_its_completions() {
        use CompletionInterpretation::{Continue, Extend};

        // Each edit has its kind, its span, its label, and the edited text.
        let cases = [
            ("mi klma.^i do", vec![(Continue, 8..9, "i", "mi klma.i do")]),
            (
                "mi klma.i^ do",
                vec![
                    (Extend, 8..9, "i", "mi klma.i do"),
                    (Continue, 9..9, "mi", "mi klma.i mi do"),
                ],
            ),
            (
                "mi klma.i^",
                vec![
                    (Extend, 8..9, "i", "mi klma.i"),
                    (Continue, 9..9, "mi", "mi klma.i mi"),
                ],
            ),
            ("mi klma.^", vec![(Continue, 8..8, "i", "mi klma.i")]),
            ("do klma?^", vec![(Continue, 8..8, "i", "do klma?i")]),
            (
                "la .djorddj.^ ca'o co'a ciska",
                vec![(Continue, 12..12, "mi", "la .djorddj.mi ca'o co'a ciska")],
            ),
            (
                "mi (klma)^ do",
                vec![(Continue, 9..9, "mi", "mi (klma)mi do")],
            ),
            ("mi klma-^do", vec![(Continue, 8..10, "mi", "mi klma-mi")]),
            ("mi klma-d^o", vec![(Extend, 8..10, "do", "mi klma-do")]),
            (
                "mi klma-do^",
                vec![
                    (Extend, 8..10, "do", "mi klma-do"),
                    (Continue, 10..10, "mi", "mi klma-do mi"),
                ],
            ),
            // The read continues after each typo in the same text.
            (
                "mi klma-klmb.d^o",
                vec![(Extend, 13..15, "do", "mi klma-klmb.do")],
            ),
            // The joined text can also fail, alone or after a quote marker.
            (
                "mi klma.i.kl^ma",
                vec![(Extend, 10..14, "klama", "mi klma.i.klama")],
            ),
            (
                "mi klma.zo.^klma do",
                vec![(Continue, 11..15, "klama", "mi klma.zo.klama do")],
            ),
            (
                "mi klma.zo^ ",
                vec![
                    (Extend, 8..10, "zoi", "mi klma.zoi "),
                    (Continue, 10..10, "klama", "mi klma.zo klama "),
                ],
            ),
            // The parse never reads this `zoi`, so it cannot hide later text.
            (
                "mi klma.zoi do .i mi ^",
                vec![(Continue, 21..21, "do", "mi klma.zoi do .i mi do")],
            ),
            // A period after a letter is a pause, so `kla` is the whole typo.
            ("li k^la.5", vec![(Extend, 3..6, "ky", "li ky.5")]),
            ("li kla.^5", vec![(Continue, 7..8, "pa", "li kla.pa")]),
        ];
        let mut failed = Vec::new();
        for limit in [None, Some(Duration::ZERO)] {
            for (source, edits) in &cases {
                let result = result_at(source, limit);
                let items = result_items(&result);
                let matches_edit = |item: &CompletionItem, kind, span: &Range<usize>| {
                    item.interpretation == kind
                        && (item.replacement_span.char_start..item.replacement_span.char_end)
                            == *span
                };
                let passed = items.iter().all(|item| {
                    edits
                        .iter()
                        .any(|(kind, span, ..)| matches_edit(item, *kind, span))
                }) && edits.iter().all(|(kind, span, label, edited)| {
                    items.iter().any(|item| {
                        item.label == *label
                            && matches_edit(item, *kind, span)
                            && apply_item(source, item) == *edited
                    })
                });
                if !passed {
                    failed.push((*source, limit, items.len()));
                }
            }
            // This period is a decimal point, so `2` is not a separate word.
            for source in ["li s1.^2", "li s1.2^"] {
                let result = result_at(source, limit);
                if grammar_timed_out(&result) || !result_items(&result).is_empty() {
                    failed.push((source, limit, result_items(&result).len()));
                }
            }
        }
        assert!(failed.is_empty(), "{failed:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn display_reads_erased_words_after_an_earlier_error() {
        let source = "mi kla .i do kl^ama si mi";
        let items = items_at(source, Some(Duration::ZERO));
        let item = require_item_at(source, &items, "klama", 13, 18);
        assert_eq!(item.replacement_text, "klama");
        assert_complete_empty("mi kla .i zo'oi ^do si");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_unread_suffix_and_empty_foreign_operand_are_not_gaps() {
        assert_complete_empty("mi fa'o klama ^");
        assert_complete_empty("mi zo'oi ^");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_unclosed_zoi_keeps_its_marker() {
        let source = "z^oi gy. foreign text";
        let items = items_at(source, Some(Duration::ZERO));
        require_item_at(source, &items, "zoi", 0, 3);
        assert_complete_empty("zoi gy. ^foreign text");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_word_after_zoi_stays_outside_the_payload() {
        let source = "mi zoi gy. klama .gy. kla^";
        let items = items_at(source, Some(Duration::ZERO));
        let item = require_item(source, &items, "klama");
        assert_span(source, item, 22, 25);
        assert_eq!(apply_item(source, item), "mi zoi gy. klama .gy. klama");

        let inside = "zoi gy. ^ .gy. si";
        let result = result_at(inside, None);
        let data!(CompletionResult::Complete { items }) = result.as_data() else {
            panic!("{inside} is incomplete");
        };
        assert!(items.is_empty(), "{inside} offers {items:?}");
    }

    #[requires(true)]
    #[ensures(true)]
    fn complete_items(result: CompletionResult) -> Vec<CompletionItem> {
        match result.into_data() {
            data!(CompletionResult::Complete { items }) => items,
            data!(CompletionResult::Incomplete { reason, .. }) => {
                panic!("semantic query was incomplete: {reason:?}")
            }
        }
    }
}
