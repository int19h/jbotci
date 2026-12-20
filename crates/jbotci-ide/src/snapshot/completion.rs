use std::{
    collections::{BTreeMap, BTreeSet},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_invariant, invariant, new, requires};
use jbotci_dictionary::{Dictionary, LookupKey, LookupPrefix, WordType, normalize_lookup_query};
use jbotci_morphology::{
    Cmavo, MorphologyContextKind, MorphologyError, NodeRef as MorphologyNodeRef, Selmaho,
    TreeNode as MorphologyTreeNode, ValsiCategory, ValsiClassification, Word, WordKind, WordLike,
    WordLikeData, analyze_valsi, is_word_forming_character, segment_words_with_modifiers,
    segment_words_with_modifiers_recovered,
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
    SuppressedNonLojbanQuote,
}

// This short-lived context captures the immutable facts shared by one
// cursor interpretation. Candidate accumulation remains an explicit mutable
// parameter, so the validated wrapper never needs interior mutation.
#[invariant(replacement_span.byte_end <= snapshot.text.len())]
#[invariant(replacement_span.char_end <= snapshot.line_index.char_len())]
#[invariant(!*insert_leading_space || (*interpretation == CompletionInterpretation::Continue && replacement_span.byte_start == replacement_span.byte_end && replacement_span.char_start == replacement_span.char_end))]
#[invariant(!*insert_leading_space || (snapshot.text[..replacement_span.byte_start].chars().next_back().is_some_and(is_word_forming_character) && snapshot.text[replacement_span.byte_end..].chars().next().is_none_or(|value| !is_word_forming_character(value))))]
struct CompletionContext<'snapshot, 'dictionary, 'entries, 'cancellation> {
    snapshot: &'snapshot DocumentSnapshot,
    dictionary: &'dictionary Dictionary<'entries>,
    document_cmevla: &'snapshot BTreeSet<String>,
    document_words: &'snapshot BTreeSet<String>,
    cancellation: &'cancellation CompletionCancellationToken,
    interpretation: CompletionInterpretation,
    replacement_span: SourceSpan,
    insert_leading_space: bool,
    /// The prefix key of the text before the cursor, or `None` when the
    /// prefix has a character that a lookup rejects, so that no dictionary
    /// word starts with it. A last unit that still waits for a partner, such
    /// as a bare U+ED8B, does not make the prefix invalid.
    normalized_prefix: Option<LookupPrefix>,
    suffix_consistent_labels: BTreeSet<String>,
}

// Mutable traversal scratch space; `record` and the enclosing projection
// contracts govern the relationship between the accumulated fields.
#[invariant(true)]
struct CompletionDocumentWordCollector<'span> {
    replacement_span: &'span SourceSpan,
    words: BTreeSet<String>,
    current: Option<(usize, String)>,
}

impl CompletionDocumentWordCollector<'_> {
    #[requires(true)]
    #[ensures(self.words.contains(&word.canonical_phonemes()))]
    #[ensures(self.current.as_ref().is_none_or(|(_, current)| self.words.contains(current)))]
    fn record(&mut self, word: &Word) {
        let canonical = word.canonical_phonemes();
        self.words.insert(canonical.clone());
        if self.replacement_span.byte_start == self.replacement_span.byte_end {
            return;
        }
        let span = word.span();
        if span.byte_start <= self.replacement_span.byte_start
            && self.replacement_span.byte_end <= span.byte_end
        {
            let width = span.byte_len();
            if self
                .current
                .as_ref()
                .is_none_or(|(current_width, _)| width < *current_width)
            {
                self.current = Some((width, canonical));
            }
        }
    }
}

#[invariant(true)]
struct DocumentCmevlaCollector {
    words: BTreeSet<String>,
}

impl<'tree> TreeVisitor<'tree> for DocumentCmevlaCollector {
    type Node = MorphologyNodeRef<'tree>;
    type Atom = jbotci_morphology::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(self.words.len() >= old(self.words.len()))]
    fn enter_node(&mut self, node: Self::Node) {
        if let MorphologyNodeRef::WordCmevla(word) = node {
            self.words.insert(word.canonical_phonemes());
        }
    }
}

impl<'tree> TreeVisitor<'tree> for CompletionDocumentWordCollector<'_> {
    type Node = MorphologyNodeRef<'tree>;
    type Atom = jbotci_morphology::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        match node {
            MorphologyNodeRef::WordCmavo(word)
            | MorphologyNodeRef::WordGismu(word)
            | MorphologyNodeRef::WordLujvo(word)
            | MorphologyNodeRef::WordFuhivla(word)
            | MorphologyNodeRef::WordCmevla(word) => self.record(word),
            _ => {}
        }
    }
}

impl DocumentSnapshot {
    /// Return grammar- and morphology-filtered completions at `char_offset`.
    ///
    /// The cursor is clamped through the snapshot's line index. Non-empty seeds
    /// are interpreted both as an incomplete word and, when the cursor is at
    /// the word end and the seed segments cleanly, as a complete word before a
    /// new insertion point.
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
        let seed_span = self.completion_seed_span(cursor.byte, cursor.char);
        let seed = &self.text[seed_span.byte_start..seed_span.byte_end];
        let replacement_span = self.completion_replacement_span(&seed_span);
        let (document_words, current_word) = self.completion_document_words(&replacement_span);
        let preceding_source = &self.text[..seed_span.byte_start];
        let preceding_segmentation =
            segment_words_with_modifiers_recovered(preceding_source).into_data();
        let preceding_awaits_zo_target = segmentation_awaits_zo_target(
            &preceding_segmentation.errors,
            &preceding_segmentation.error_regions,
            seed_span.char_start,
        );
        let preceding_words = preceding_segmentation.words;
        let dictionary = jbotci_dictionary_data::english();
        let document_cmevla = self.document_cmevla();
        let mut items = BTreeMap::new();
        let mut incomplete = None;

        if !seed.is_empty() {
            let unavailable = self.add_completion_interpretation(
                dictionary,
                &document_cmevla,
                &document_words,
                CompletionInterpretation::Extend,
                replacement_span.clone(),
                seed,
                &preceding_words,
                preceding_awaits_zo_target,
                grammar_time_limit,
                cancellation,
                &mut items,
            );
            incomplete = incomplete.or(unavailable);
        }

        if cancellation.is_cancelled() {
            return cancelled_completion();
        }

        let cursor_ends_word = self.text[cursor.byte..]
            .chars()
            .next()
            .is_none_or(|value| !is_word_forming_character(value));
        let seed_is_complete =
            seed.is_empty() || (cursor_ends_word && segment_words_with_modifiers(seed).is_ok());
        if seed_is_complete {
            // Segmenting `seed` alone establishes the Continue interpretation,
            // but those word spans start at zero. Re-segment the complete
            // source prefix so syntax recovery receives globally ordered spans.
            let completed_words;
            let continuation_awaits_zo_target;
            let continuation_words = if seed.is_empty() {
                continuation_awaits_zo_target = preceding_awaits_zo_target;
                &preceding_words
            } else {
                let completed_segmentation =
                    segment_words_with_modifiers_recovered(&self.text[..cursor.byte]).into_data();
                continuation_awaits_zo_target = segmentation_awaits_zo_target(
                    &completed_segmentation.errors,
                    &completed_segmentation.error_regions,
                    cursor.char,
                );
                completed_words = completed_segmentation.words;
                &completed_words
            };
            let continuation_span =
                if seed.is_empty() && replacement_span.byte_start < replacement_span.byte_end {
                    // At the left edge of an existing word, completion replaces
                    // that word. Treating the cut as a zero-width insertion would
                    // fuse every candidate to the right-hand word and force a
                    // separate morphology parse for every candidate merely to
                    // reject most of them.
                    replacement_span.clone()
                } else {
                    SourceSpan::new(None, cursor.byte, cursor.byte, cursor.char, cursor.char)
                        .expect("a cursor position is an ordered empty source span")
                };
            let unavailable = self.add_completion_interpretation(
                dictionary,
                &document_cmevla,
                &document_words,
                CompletionInterpretation::Continue,
                continuation_span,
                "",
                continuation_words,
                continuation_awaits_zo_target,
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
                    && item.replacement_span == replacement_span
                    && current_word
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

    #[requires(replacement_span.byte_end <= self.text.len())]
    #[requires(replacement_span.char_end <= self.line_index.char_len())]
    #[ensures(ret.0.iter().all(|word| !word.is_empty()))]
    #[ensures(ret.1.as_ref().is_none_or(|word| ret.0.contains(word)))]
    fn completion_document_words(
        &self,
        replacement_span: &SourceSpan,
    ) -> (BTreeSet<String>, Option<String>) {
        let mut collector = CompletionDocumentWordCollector {
            replacement_span,
            words: BTreeSet::new(),
            current: None,
        };
        for word_like in &self.words.words {
            word_like.visit_in_order(&mut collector);
        }
        (
            collector.words,
            collector.current.map(|(_, canonical)| canonical),
        )
    }

    #[requires(cursor_byte <= self.text.len())]
    #[requires(cursor_char <= self.line_index.char_len())]
    #[ensures(ret.byte_end == cursor_byte && ret.char_end == cursor_char)]
    fn completion_seed_span(&self, cursor_byte: usize, cursor_char: usize) -> SourceSpan {
        let prefix = &self.text[..cursor_byte];
        let mut byte_start = cursor_byte;
        for (byte_offset, value) in prefix.char_indices().rev() {
            if !is_word_forming_character(value) {
                break;
            }
            byte_start = byte_offset;
        }
        let seed_char_len = self.text[byte_start..cursor_byte].chars().count();
        SourceSpan::new(
            None,
            byte_start,
            cursor_byte,
            cursor_char - seed_char_len,
            cursor_char,
        )
        .expect("the trailing seed is an ordered source slice")
    }

    #[requires(seed_span.byte_end <= self.text.len())]
    #[requires(seed_span.char_end <= self.line_index.char_len())]
    #[ensures(ret.byte_start == seed_span.byte_start)]
    #[ensures(ret.char_start == seed_span.char_start)]
    #[ensures(ret.byte_end >= seed_span.byte_end)]
    #[ensures(ret.char_end >= seed_span.char_end)]
    fn completion_replacement_span(&self, seed_span: &SourceSpan) -> SourceSpan {
        let mut byte_end = seed_span.byte_end;
        let mut char_end = seed_span.char_end;
        for value in self.text[seed_span.byte_end..].chars() {
            if !is_word_forming_character(value) {
                break;
            }
            byte_end += value.len_utf8();
            char_end += 1;
        }
        SourceSpan::new(
            None,
            seed_span.byte_start,
            byte_end,
            seed_span.char_start,
            char_end,
        )
        .expect("the current word is an ordered source slice")
    }

    #[allow(clippy::too_many_arguments)]
    #[requires(replacement_span.byte_end <= self.text.len())]
    #[requires(replacement_span.char_end <= self.line_index.char_len())]
    #[ensures(true)]
    fn add_completion_interpretation<'dictionary, 'entries>(
        &self,
        dictionary: &'dictionary Dictionary<'entries>,
        document_cmevla: &BTreeSet<String>,
        document_words: &BTreeSet<String>,
        interpretation: CompletionInterpretation,
        replacement_span: SourceSpan,
        prefix: &str,
        preceding_words: &[WordLike],
        preceding_awaits_zo_target: bool,
        grammar_time_limit: Option<Duration>,
        cancellation: &CompletionCancellationToken,
        items: &mut BTreeMap<(u8, String, CompletionProvenance), CompletionItem>,
    ) -> Option<ContinuationError> {
        if cancellation.is_cancelled() {
            return None;
        }
        let tree_context = TreeCompletionContext::from_parse(
            &self.parse,
            replacement_span.byte_start,
            self.text.len(),
        );
        let statement_words = statement_local_words(preceding_words, tree_context.restart_byte);
        let cursor_context = match self.cursor_completion_context(&replacement_span) {
            CursorCompletionContext::Grammar if preceding_awaits_zo_target => {
                CursorCompletionContext::UnfilteredQuotedWord
            }
            context => context,
        };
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
        let insert_leading_space = interpretation == CompletionInterpretation::Continue
            && replacement_span.byte_start == replacement_span.byte_end
            && self.text[..replacement_span.byte_start]
                .chars()
                .next_back()
                .is_some_and(is_word_forming_character)
            && self.text[replacement_span.byte_end..]
                .chars()
                .next()
                .is_none_or(|value| !is_word_forming_character(value));
        let completion_context = new!(CompletionContext {
            snapshot: self,
            dictionary,
            document_cmevla,
            document_words,
            cancellation,
            interpretation,
            replacement_span,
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
        match cursor_context {
            CursorCompletionContext::SuppressedNonLojbanQuote => {}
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

    #[requires(replacement_span.byte_end <= self.text.len())]
    #[requires(replacement_span.char_end <= self.line_index.char_len())]
    #[ensures(true)]
    fn cursor_completion_context(&self, replacement_span: &SourceSpan) -> CursorCompletionContext {
        for word_like in &self.words.words {
            match word_like.as_data() {
                data!(WordLike::DelimitedNonLojbanQuote { quoted_text, .. })
                    if span_or_cursor_is_within(replacement_span, &quoted_text.span) =>
                {
                    return CursorCompletionContext::SuppressedNonLojbanQuote;
                }
                data!(WordLike::QuotedWord { zo, word })
                    if zo.is_cmavo(Cmavo::Zo)
                        && ((replacement_span.char_start < replacement_span.char_end
                            && word.span().char_start <= replacement_span.char_start
                            && replacement_span.char_end <= word.span().char_end)
                            || (replacement_span.char_start == replacement_span.char_end
                                && zo.span().char_end <= replacement_span.char_start
                                && replacement_span.char_start <= word.span().char_start)) =>
                {
                    return CursorCompletionContext::UnfilteredQuotedWord;
                }
                data!(WordLike::ReplacementQuote { runs, lehai })
                    if runs.first().is_some_and(|run| {
                        run.marker.span().char_end <= replacement_span.char_start
                    }) && replacement_span.char_end <= lehai.span().char_start =>
                {
                    return CursorCompletionContext::UnfilteredQuotedWords;
                }
                data!(WordLike::QuotedWords { lohu, lehu, .. })
                    if lohu.span().char_end <= replacement_span.char_start
                        && replacement_span.char_end <= lehu.span().char_start =>
                {
                    return CursorCompletionContext::UnfilteredQuotedWords;
                }
                _ => {}
            }
        }
        CursorCompletionContext::Grammar
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|word| !word.is_empty()))]
    fn document_cmevla(&self) -> BTreeSet<String> {
        let mut collector = DocumentCmevlaCollector {
            words: BTreeSet::new(),
        };
        for word_like in &self.words.words {
            word_like.visit_in_order(&mut collector);
        }
        collector.words
    }

    #[requires(!label.is_empty())]
    #[requires(replacement_span.byte_end <= self.text.len())]
    #[requires(replacement_span.char_end <= self.line_index.char_len())]
    #[requires(!insert_leading_space || (replacement_span.byte_start == replacement_span.byte_end && replacement_span.char_start == replacement_span.char_end && self.text[..replacement_span.byte_start].chars().next_back().is_some_and(is_word_forming_character) && self.text[replacement_span.byte_end..].chars().next().is_none_or(|value| !is_word_forming_character(value))))]
    #[ensures(true)]
    fn completion_candidate_surfaces(
        &self,
        label: &str,
        replacement_span: &SourceSpan,
        insert_leading_space: bool,
    ) -> bool {
        // A leading ASCII space separates the inserted word from the completed
        // word on the left by construction. `insert_leading_space` is selected
        // only at a zero-width cut whose right side is already separated, so
        // no candidate-specific morphology parse can reject this edit.
        if insert_leading_space {
            return true;
        }
        let mut byte_start = replacement_span.byte_start;
        for (byte_offset, value) in self.text[..replacement_span.byte_start]
            .char_indices()
            .rev()
        {
            if !is_word_forming_character(value) {
                break;
            }
            byte_start = byte_offset;
        }
        let mut byte_end = replacement_span.byte_end;
        for value in self.text[replacement_span.byte_end..].chars() {
            if !is_word_forming_character(value) {
                break;
            }
            byte_end += value.len_utf8();
        }

        // Every candidate source already guarantees that `label` is a word in
        // isolation. With separators on both sides there is no morphology
        // boundary to re-check, which is the common empty-prefix path.
        if byte_start == replacement_span.byte_start && byte_end == replacement_span.byte_end {
            return true;
        }

        let left = &self.text[byte_start..replacement_span.byte_start];
        let right = &self.text[replacement_span.byte_end..byte_end];
        let mut updated = String::with_capacity(left.len() + label.len() + right.len());
        updated.push_str(left);
        updated.push_str(label);
        updated.push_str(right);
        let candidate_byte_start = left.len();
        let candidate_byte_end = candidate_byte_start + label.len();
        let candidate_char_start = left.chars().count();
        let candidate_char_end = candidate_char_start + label.chars().count();
        let segmentation = segment_words_with_modifiers_recovered(&updated);
        let mut spans = Vec::new();
        segmentation.words.iter().any(|word| {
            spans.clear();
            word.source_spans_into(&mut spans);
            spans.iter().any(|span| {
                span.byte_start == candidate_byte_start
                    && span.byte_end == candidate_byte_end
                    && span.char_start == candidate_char_start
                    && span.char_end == candidate_char_end
            })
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

#[requires(span.byte_start <= span.byte_end && container.byte_start <= container.byte_end)]
#[requires(span.char_start <= span.char_end && container.char_start <= container.char_end)]
#[ensures(true)]
fn span_or_cursor_is_within(span: &SourceSpan, container: &SourceSpan) -> bool {
    if span.char_start == span.char_end {
        container.char_start <= span.char_start && span.char_start < container.char_end
    } else {
        container.char_start <= span.char_start && span.char_end <= container.char_end
    }
}

#[requires(errors.len() == error_regions.len())]
#[ensures(true)]
fn segmentation_awaits_zo_target(
    errors: &[MorphologyError],
    error_regions: &[SourceSpan],
    prefix_char_end: usize,
) -> bool {
    errors.iter().zip(error_regions).any(|(error, region)| {
        region.char_end == prefix_char_end
            && matches!(
                error,
                MorphologyError::Invalid {
                    context: Some(context),
                    ..
                } if context.kind == MorphologyContextKind::QuotedWord
            )
    })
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
        let document_cmevla = snapshot.document_cmevla();
        let cancellation = CompletionCancellationToken::new();
        let replacement_span = SourceSpan::new(None, cursor, cursor, cursor, cursor)
            .expect("the cursor is an ordered empty span");
        let document_words = snapshot.completion_document_words(&replacement_span).0;
        let context = new!(CompletionContext {
            snapshot: &snapshot,
            dictionary,
            document_cmevla: &document_cmevla,
            document_words: &document_words,
            cancellation: &cancellation,
            interpretation: CompletionInterpretation::Continue,
            replacement_span,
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
        let seed_span = snapshot.completion_seed_span(mid_word_cursor, mid_word_cursor);
        let replacement_span = snapshot.completion_replacement_span(&seed_span);
        let context = new!(CompletionContext {
            snapshot: &snapshot,
            dictionary,
            document_cmevla: &document_cmevla,
            document_words: &document_words,
            cancellation: &cancellation,
            interpretation: CompletionInterpretation::Extend,
            replacement_span,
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
