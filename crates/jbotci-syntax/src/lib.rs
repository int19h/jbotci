//! Lojban syntax model and parser facade.

#![recursion_limit = "512"]

pub mod tree;
use jbotci_tree::RecoveryItemState;
pub use tree::{
    SyntaxRecoveryItem, Token, WithIndicators, WithIndicatorsData, elidable_terminator_for_field,
};

mod grammar;

#[cfg(any(test, feature = "fixture-test-support"))]
#[doc(hidden)]
pub mod fixture_test_support;

#[cfg(test)]
mod cancellation_tests;
#[cfg(any(test, feature = "parse_stop_counter"))]
#[doc(hidden)]
pub use grammar::with_parse_stop_budget;
#[cfg(feature = "expensive_contracts")]
#[doc(hidden)]
pub use grammar::with_recovery_reachability_instrumentation;
#[doc(hidden)]
pub use grammar::{RecoveryReachabilityKindTelemetry, RecoveryReachabilityTelemetry};

extern crate self as jbotci_syntax;

use std::{
    cmp::Ordering,
    hash::{Hash, Hasher},
    num::NonZeroUsize,
    time::Duration,
};

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, expensive_invariant, invariant, new, requires};
use jbotci_diagnostics::{
    Diagnostic, DiagnosticLabel, DiagnosticNoteMode, DiagnosticPhase, DiagnosticSeverity,
    DiagnosticStyledNote, DiagnosticTextRole, DiagnosticTextSegment,
};
pub use jbotci_diagnostics::{
    TraceEventKind, TraceFilter, TraceLevel, TraceOptions, TracePhase, TraceReplayOutcome,
    TraceReport,
};
use jbotci_dialect::DialectDefinition;
use jbotci_interrupt::CancellationToken;
use jbotci_morphology::{Cmavo, Selmaho, Word, WordLike};
use jbotci_source::{ByteOffset, IndexedSource, ScalarOffset, SourceId, SourceSpan};
use jbotci_tree::TreeVisitor;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::tree::TokenSourceAttributionOrder;

#[doc(hidden)]
pub mod generated_model {
    pub use crate::grammar::generated_model::*;
}
pub use generated_model::{ExperimentalConstruct, TextSyntax};

/// Freeze the continuation deadline for one test.
///
/// The product still passes its own deadline duration. This clock replaces the
/// elapsed time that the parser compares against that duration. Dropping this
/// guard restores the previous test clock value. Normal builds do not compile
/// this clock.
#[cfg(feature = "continuation_test_clock")]
#[doc(hidden)]
#[must_use]
#[derive(Debug)]
#[invariant(true)]
pub struct ContinuationTestClock {
    previous: Option<Duration>,
}

#[cfg(feature = "continuation_test_clock")]
impl ContinuationTestClock {
    #[requires(true)]
    #[ensures(grammar::continuation_test_elapsed() == Some(elapsed))]
    #[ensures(ret.previous == old(grammar::continuation_test_elapsed()))]
    pub fn elapsed(elapsed: Duration) -> Self {
        let previous = grammar::replace_continuation_test_elapsed(Some(elapsed));
        Self { previous }
    }
}

#[cfg(feature = "continuation_test_clock")]
impl Drop for ContinuationTestClock {
    #[requires(true)]
    #[ensures(grammar::continuation_test_elapsed() == self.previous)]
    fn drop(&mut self) {
        let previous = self.previous;
        let _ = grammar::replace_continuation_test_elapsed(previous);
    }
}

#[cfg(all(test, feature = "continuation_test_clock"))]
mod continuation_clock_tests {
    use std::time::Duration;

    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    use super::ContinuationTestClock;
    use super::grammar;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_nested_guard_restores_the_outer_clock() {
        assert_eq!(grammar::continuation_test_elapsed(), None);
        let outer = ContinuationTestClock::elapsed(Duration::from_secs(1));
        assert_eq!(
            grammar::continuation_test_elapsed(),
            Some(Duration::from_secs(1))
        );
        let inner = ContinuationTestClock::elapsed(Duration::ZERO);
        assert_eq!(grammar::continuation_test_elapsed(), Some(Duration::ZERO));
        drop(inner);
        assert_eq!(
            grammar::continuation_test_elapsed(),
            Some(Duration::from_secs(1))
        );
        drop(outer);
        assert_eq!(grammar::continuation_test_elapsed(), None);
    }
}

/// Parser work counts recorded during one budget scope.
///
/// `trials` counts recovery trials. `recovery_memo_stores` counts stores into
/// the recovery memo. `syntax_memo_stores` counts strict and recovered
/// syntax-memo stores. Normal builds do not compile these counters.
#[cfg(any(test, feature = "parser_work_counters"))]
#[doc(hidden)]
#[invariant(*recovery_memo_stores <= *syntax_memo_stores)]
#[invariant(*trials == 0 -> *recovery_memo_stores == 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParserWork {
    pub trials: u64,
    pub recovery_memo_stores: u64,
    pub syntax_memo_stores: u64,
}

/// Limits for one parser-work scope.
///
/// `None` leaves that counter uncapped.
/// A count past a set cap panics inside the walk.
#[cfg(any(test, feature = "parser_work_counters"))]
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ParserWorkBudget {
    pub trials: Option<u64>,
    pub recovery_memo_stores: Option<u64>,
    pub syntax_memo_stores: Option<u64>,
}

/// The value one budgeted run returned, and the parser work it recorded.
#[cfg(any(test, feature = "parser_work_counters"))]
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug)]
pub struct ParserWorkRun<R> {
    pub result: R,
    pub work: ParserWork,
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[doc(hidden)]
pub use grammar::with_parser_work_budget;

/// Detailed recovery work recorded during one measurement scope.
#[cfg(any(test, feature = "parser_work_counters"))]
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RecoveryWork {
    pub source_calls: u64,
    pub prepared_token_calls: u64,
    pub token_reads: u64,
    pub trials: u64,
    pub detail_passes: u64,
    pub catch_up_passes: u64,
    pub catch_up_recovery_memo_stores: u64,
    pub catch_up_observation_replay_visits: u64,
    pub full_failure_reports: u64,
    pub certified_rejections: u64,
    pub distinct_grammar_keys: u64,
    pub maximum_grammar_keys_per_position: u64,
    pub candidate_insertions: u64,
    pub maximum_live_candidates: u64,
    pub maximum_trial_memo_entries: u64,
    pub maximum_base_memo_entries: u64,
    pub maximum_shared_full_memo_entries: u64,
    pub maximum_shared_recognition_memo_entries: u64,
    pub observation_nodes: u64,
    pub observation_edges: u64,
    pub observation_replay_visits: u64,
    pub rank_labels: u64,
    pub rank_path_steps: u64,
    pub rank_nodes_painted: u64,
    pub rank_jump_steps: u64,
    pub rank_short_labels: u64,
    pub trial_context_frames_compared: u64,
    pub trial_payload_group_elements_cloned: u64,
    pub checkpoint_elements_copied: u64,
    /// Direct checkpoint records in tracked strict parses.
    pub strict_checkpoint_records: u64,
    /// Distinct rule-instance and token sites inserted by tracked strict parses.
    pub strict_checkpoint_sites: u64,
    pub checkpoint_deferred_roots: u64,
    pub checkpoint_nodes_visited: u64,
    pub checkpoint_records_selected: u64,
    pub group_elements_materialized: u64,
    pub context_frames_materialized: u64,
    pub warnings_copied: u64,
    pub warning_anchor_candidates: u64,
    pub warning_duplicate_probes: u64,
    pub warning_first_token_atom_visits: u64,
}

/// A result and its detailed recovery work.
#[cfg(any(test, feature = "parser_work_counters"))]
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug)]
pub struct RecoveryWorkRun<R> {
    pub result: R,
    pub work: RecoveryWork,
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[doc(hidden)]
pub use grammar::with_recovery_work;

#[cfg(feature = "parser_work_counters")]
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RecoveryMemoProbe {
    Normal,
    ForceSensitiveSuccesses,
    SharedLookupsOff,
}

#[cfg(feature = "parser_work_counters")]
#[doc(hidden)]
#[requires(matches!(family, "L" | "U" | "K" | "E" | "S") && size > 0)]
#[ensures(true)]
pub fn measure_recovery_work(family: &str, size: usize) -> RecoveryWork {
    measure_recovery_work_with_probe(family, size, RecoveryMemoProbe::Normal)
}

#[cfg(feature = "parser_work_counters")]
#[doc(hidden)]
#[requires(matches!(family, "L" | "U" | "K" | "E" | "S") && size > 0)]
#[ensures(true)]
pub fn measure_recovery_work_with_probe(
    family: &str,
    size: usize,
    probe: RecoveryMemoProbe,
) -> RecoveryWork {
    let _scope = match probe {
        RecoveryMemoProbe::Normal => None,
        _ => Some(grammar::RecoveryMemoProbeScope::new(probe)),
    };
    let source = match family {
        "L" => "lo ".repeat(size),
        "U" => "lo nu ".repeat(size),
        "K" => format!("mi klama {}mi ku", "lo nu ".repeat(size)),
        "E" => "mi ku .i ".repeat(size) + "mukti lo nu",
        "S" => "mi klama lo zarci .i mi ku .i ".repeat(size) + "mi klama",
        _ => unreachable!(),
    };
    let words = jbotci_morphology::segment_words_with_modifiers(&source).expect("valid morphology");
    let tokens = syntax_tokens(&words).expect("prepared syntax tokens");
    with_recovery_work(|| {
        let attempt = parse_syntax_tokens_with_recovery_indexed(
            &tokens,
            &IndexedSource::borrowed(&source),
            &ParseOptions::default(),
        );
        let SyntaxRecoveryParseData::Recovered { parse } = attempt.result.into_data() else {
            panic!("{family}({size}) did not return a recovered parse");
        };
        let expected_errors = match family {
            "E" => size + 1,
            "S" => size,
            _ => 1,
        };
        assert_eq!(parse.errors.len(), expected_errors, "{family}({size})");
        if matches!(family, "E" | "S") {
            return;
        }
        let (expected_kind, expected_start, expected_end) = match family {
            "L" => (SyntaxErrorKind::IncompleteSumti, size * 3 - 1, size * 3 - 1),
            "U" => (
                SyntaxErrorKind::IncompleteSelbri,
                size * 6 - 1,
                size * 6 - 1,
            ),
            "K" => (
                SyntaxErrorKind::UnexpectedCmavo,
                12 + size * 6,
                14 + size * 6,
            ),
            _ => unreachable!(),
        };
        match &parse.errors[0] {
            SyntaxError::Parse {
                kind,
                byte_start,
                byte_end,
                ..
            } => assert_eq!(
                (*kind, *byte_start, *byte_end),
                (expected_kind, expected_start, expected_end),
                "{family}({size})"
            ),
            other => panic!("{family}({size}) returned {other:?}"),
        }
    })
    .work
}

#[cfg(feature = "parser_work_counters")]
#[doc(hidden)]
#[requires(true)]
#[ensures(true)]
pub fn measure_recovery_work_source_entry() -> RecoveryWork {
    let source = "lo ".repeat(32);
    let words = jbotci_morphology::segment_words_with_modifiers(&source).expect("valid morphology");
    with_recovery_work(|| {
        let attempt = parse_syntax_entry_with_recovery_indexed(
            SyntaxParseEntry::Text,
            &words,
            &IndexedSource::borrowed(&source),
            &ParseOptions::default(),
        );
        let SyntaxRecoveryParseData::Recovered { parse } = attempt.result.into_data() else {
            panic!("source L(32) did not return a recovered parse");
        };
        assert_eq!(parse.errors.len(), 1);
    })
    .work
}

/// Labels emitted by the syntax attempt APIs, derived from grammar metadata.
pub static SYNTAX_TRACE_FILTERS: jbotci_process_table::ProcessTable<
    Vec<jbotci_diagnostics::TraceFilterRegistration>,
> = jbotci_process_table::ProcessTable::new(grammar::trace_filter_registry);

/// Granularity for partitioning the formal top-level units of a text token stream.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxTextUnitGranularity {
    Paragraph,
    Statement,
}

/// One non-empty half-open token range in a formal text partition.
#[invariant(*token_start < *token_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SyntaxTextUnit {
    pub token_start: usize,
    pub token_end: usize,
}

/// A formal text-structure event used to prove that an edit did not move boundaries.
#[invariant(::Boundary { kind, .. } => matches!(
    *kind,
    SyntaxTextBoundaryKind::I | SyntaxTextBoundaryKind::Niho
))]
#[invariant(::ContainerOpen { opener, .. } => grammar::syntax_text_closer_for_opener(*opener).is_some())]
#[invariant(::ContainerClose { closer, .. } => grammar::is_syntax_text_closer(*closer))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxTextStructureEvent {
    Boundary {
        kind: SyntaxTextBoundaryKind,
        depth: usize,
    },
    ContainerOpen {
        opener: Cmavo,
        depth: usize,
    },
    ContainerClose {
        closer: Cmavo,
        depth: usize,
        matched: bool,
    },
}

/// Formal text boundary represented by a syntax token.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxTextBoundaryKind {
    I,
    Niho,
}

/// The first conflicting span in a caller-supplied word or token stream.
#[invariant(byte_start < previous_byte_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PreparedTokenOrderError {
    /// Index in the supplied slice. For words, this is before modifier attachment.
    pub token_index: usize,
    pub previous_byte_end: usize,
    pub byte_start: usize,
}

impl std::fmt::Display for PreparedTokenOrderError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(
            f,
            "source span in stream item {} starts at byte {}, before the preceding span ends at byte {}",
            self.token_index, self.byte_start, self.previous_byte_end,
        )
    }
}

impl std::error::Error for PreparedTokenOrderError {}

/// Normalize morphology words into the exact token stream consumed by syntax parsing.
///
/// Return an error if the supplied words have conflicting source spans.
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().map_or(true, |tokens| grammar::validate_prepared_token_order(tokens).is_ok()))]
pub fn syntax_tokens(words: &[WordLike]) -> Result<Vec<Token>, PreparedTokenOrderError> {
    grammar::validate_word_source_attribution_order(words)?;
    Ok(grammar::syntax_tokens(words))
}

/// Partition syntax tokens at formal top-level text boundaries.
///
/// Text containers are tracked structurally.
/// `I` and `NIhO` inside `lu` with `li'u`, `tu'e` with `tu'u`, or `to` and `to'i` with `toi` never split the surrounding text.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|units| units.iter().all(|unit| unit.token_end <= tokens.len())) || ret.is_err())]
pub fn partition_syntax_text_units(
    tokens: &[Token],
    granularity: SyntaxTextUnitGranularity,
) -> Result<Vec<SyntaxTextUnit>, PreparedTokenOrderError> {
    grammar::validate_prepared_token_order(tokens)?;
    let mut units = Vec::new();
    let mut unit_start = 0;
    walk_syntax_text(tokens, |index, token, step| {
        let data!(SyntaxTextDepthStep::AtDepth { depth }) = step.as_data() else {
            return;
        };
        if *depth != 0 {
            return;
        }
        let split = token.is_selmaho(Selmaho::Niho)
            || (granularity == SyntaxTextUnitGranularity::Statement
                && token.is_cmavo(Cmavo::I)
                && unit_start < index);
        if !split {
            return;
        }
        push_syntax_text_unit(&mut units, unit_start, index);
        unit_start = if token.is_selmaho(Selmaho::Niho) {
            index + 1
        } else {
            index
        };
    });
    push_syntax_text_unit(&mut units, unit_start, tokens.len());
    Ok(units)
}

/// Return the formal boundary/container event sequence for one token slice.
///
/// Offsets are intentionally absent: callers compare this typed sequence while
/// separately proving exact word-stream flank equality.
#[requires(true)]
#[ensures(true)]
pub fn syntax_text_structure(
    tokens: &[Token],
) -> Result<Vec<SyntaxTextStructureEvent>, PreparedTokenOrderError> {
    grammar::validate_prepared_token_order(tokens)?;
    let mut events = Vec::new();
    walk_syntax_text(tokens, |_index, token, step| match step.as_data() {
        data!(SyntaxTextDepthStep::Open { opener, depth }) => {
            events.push(new!(SyntaxTextStructureEvent::ContainerOpen {
                opener: *opener,
                depth: *depth,
            }));
        }
        data!(SyntaxTextDepthStep::MatchedClose { closer, depth }) => {
            events.push(new!(SyntaxTextStructureEvent::ContainerClose {
                closer: *closer,
                depth: *depth,
                matched: true,
            }));
        }
        data!(SyntaxTextDepthStep::UnmatchedClose { closer, depth }) => {
            events.push(new!(SyntaxTextStructureEvent::ContainerClose {
                closer: *closer,
                depth: *depth,
                matched: false,
            }));
        }
        data!(SyntaxTextDepthStep::AtDepth { depth }) => {
            let kind = if token.is_cmavo(Cmavo::I) {
                Some(SyntaxTextBoundaryKind::I)
            } else if token.is_selmaho(Selmaho::Niho) {
                Some(SyntaxTextBoundaryKind::Niho)
            } else {
                None
            };
            if let Some(kind) = kind {
                events.push(new!(SyntaxTextStructureEvent::Boundary {
                    kind,
                    depth: *depth,
                }));
            }
        }
    });
    Ok(events)
}

/// One step of the shared text-container walk.
///
/// `Open` and `MatchedClose` name the container at `depth`.
/// `AtDepth` is every other token, at the depth after the preceding step.
#[invariant(::Open { opener, .. } => grammar::syntax_text_closer_for_opener(*opener).is_some())]
#[invariant(::MatchedClose { closer, .. } => grammar::is_syntax_text_closer(*closer))]
#[invariant(::UnmatchedClose { closer, .. } => grammar::is_syntax_text_closer(*closer))]
#[invariant(::AtDepth { .. } => true)]
enum SyntaxTextDepthStep {
    Open { opener: Cmavo, depth: usize },
    MatchedClose { closer: Cmavo, depth: usize },
    UnmatchedClose { closer: Cmavo, depth: usize },
    AtDepth { depth: usize },
}

/// Walk tokens once and report container depth at each token.
///
/// A closer pops only the matching top.
/// An opener pushes the closer from the grammar pair.
/// The same walk feeds partition and structure.
#[requires(true)]
#[ensures(true)]
fn walk_syntax_text(tokens: &[Token], mut visit: impl FnMut(usize, &Token, SyntaxTextDepthStep)) {
    let mut closers = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if let Some(cmavo) = token.cmavo() {
            if closers.last().copied() == Some(cmavo) {
                let depth = closers.len() - 1;
                closers.pop();
                visit(
                    index,
                    token,
                    new!(SyntaxTextDepthStep::MatchedClose {
                        closer: cmavo,
                        depth,
                    }),
                );
                continue;
            }
            if let Some(closer) = grammar::syntax_text_closer_for_opener(cmavo) {
                let depth = closers.len();
                closers.push(closer);
                visit(
                    index,
                    token,
                    new!(SyntaxTextDepthStep::Open {
                        opener: cmavo,
                        depth,
                    }),
                );
                continue;
            }
            if grammar::is_syntax_text_closer(cmavo) {
                visit(
                    index,
                    token,
                    new!(SyntaxTextDepthStep::UnmatchedClose {
                        closer: cmavo,
                        depth: closers.len(),
                    }),
                );
                continue;
            }
        }
        visit(
            index,
            token,
            new!(SyntaxTextDepthStep::AtDepth {
                depth: closers.len(),
            }),
        );
    }
}

#[requires(start <= end)]
#[ensures(units.len() == old(units.len()) + usize::from(start < end))]
fn push_syntax_text_unit(units: &mut Vec<SyntaxTextUnit>, start: usize, end: usize) {
    if start < end {
        units.push(new!(SyntaxTextUnit {
            token_start: start,
            token_end: end,
        }));
    }
}

/// Return the literal closer paired with `opener`.
///
/// `to` and `to'i` both pair with `toi`.
/// `lu` pairs with `li'u`, and `tu'e` pairs with `tu'u`.
/// Any other cmavo, including the other `LU` members, returns none.
#[requires(true)]
#[ensures(ret == grammar::syntax_text_closer_for_opener(opener))]
pub fn syntax_text_closer_for_opener(opener: Cmavo) -> Option<Cmavo> {
    grammar::syntax_text_closer_for_opener(opener)
}

impl generated_model::TextSyntax {
    #[requires(true)]
    #[ensures(true)]
    pub fn visit_source_spans(&self, visitor: &mut impl FnMut(&SourceSpan)) {
        let mut span_visitor = GeneratedModelSourceSpanVisitor::<_, false> { visitor };
        generated_model::TreeNode::visit_in_order(self, &mut span_visitor);
    }
}

impl generated_model::recovered::TextSyntax {
    #[requires(true)]
    #[ensures(true)]
    pub fn visit_source_spans(&self, visitor: &mut impl FnMut(&SourceSpan)) {
        let mut span_visitor = GeneratedModelSourceSpanVisitor::<_, true> { visitor };
        generated_model::recovered::TreeNode::visit_in_order(self, &mut span_visitor);
    }
}

#[invariant(true)]
struct GeneratedModelSourceSpanVisitor<'a, F, const RECOVERED: bool>
where
    F: FnMut(&SourceSpan),
{
    visitor: &'a mut F,
}

impl<F, const RECOVERED: bool> GeneratedModelSourceSpanVisitor<'_, F, RECOVERED>
where
    F: FnMut(&SourceSpan),
{
    #[requires(true)]
    #[ensures(true)]
    fn visit_token(&mut self, token: &Token) {
        for span in token.source_spans() {
            (self.visitor)(span);
        }
    }
}

impl<'tree, F> TreeVisitor<'tree> for GeneratedModelSourceSpanVisitor<'_, F, false>
where
    F: FnMut(&SourceSpan),
{
    type Node = generated_model::NodeRef<'tree>;
    type Atom = generated_model::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        match atom {
            generated_model::AtomRef::Token(token) => self.visit_token(token),
        }
    }
}

impl<'tree, F> TreeVisitor<'tree> for GeneratedModelSourceSpanVisitor<'_, F, true>
where
    F: FnMut(&SourceSpan),
{
    type Node = generated_model::recovered::NodeRef<'tree>;
    type Atom = generated_model::recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        match atom {
            generated_model::recovered::AtomRef::Token(token) => self.visit_token(token),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        item.visit_source_spans(&mut |span| (self.visitor)(span));
    }
}

impl<'tree> TreeVisitor<'tree> for TokenSourceAttributionOrder<'tree> {
    type Node = generated_model::NodeRef<'tree>;
    type Atom = generated_model::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        match atom {
            generated_model::AtomRef::Token(token) => self.observe_token(token),
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn text_syntax_tokens_have_ordered_source_attribution(parse_tree: &TextSyntax) -> bool {
    let mut order = TokenSourceAttributionOrder::new();
    generated_model::TreeNode::visit_in_order(parse_tree, &mut order);
    order.is_ordered()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn text_syntax_leaf_spans_match_words(
    words: &[WordLike],
    parse_tree: &TextSyntax,
) -> bool {
    generated_model_text_syntax_leaf_spans_match_words(words, parse_tree)
}

#[requires(true)]
#[ensures(true)]
pub fn generated_model_text_syntax_leaf_spans_match_words(
    words: &[WordLike],
    parse_tree: &generated_model::TextSyntax,
) -> bool {
    let mut expected_refs = Vec::new();
    for word in words {
        word.source_spans_into(&mut expected_refs);
    }
    let expected: Vec<_> = expected_refs.into_iter().cloned().collect();
    let mut actual = Vec::new();
    parse_tree.visit_source_spans(&mut |span| actual.push(span.clone()));
    actual == expected
}

#[requires(true)]
#[ensures(true)]
fn recovered_syntax_tree_conserves_word_spans(
    words: &[WordLike],
    parse_tree: &generated_model::recovered::TextSyntax,
) -> bool {
    let mut expected_refs = Vec::new();
    for word in words {
        word.source_spans_into(&mut expected_refs);
    }
    let mut expected: Vec<_> = expected_refs
        .into_iter()
        .filter(|span| !span.is_empty())
        .map(|span| (span.byte_start, span.byte_end))
        .collect();
    expected.sort_unstable();
    let mut actual = Vec::new();
    parse_tree.visit_source_spans(&mut |span| {
        if !span.is_empty() {
            actual.push((span.byte_start, span.byte_end));
        }
    });
    actual.sort_unstable();
    actual == expected
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn generated_model_recovered_round_trip_matches_valid(
    parse_tree: &generated_model::TextSyntax,
) -> bool {
    let recovered = generated_model::recovered::TextSyntax::from_valid(parse_tree.clone());
    recovered
        .try_into_valid()
        .is_ok_and(|round_trip| round_trip == *parse_tree)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn syntax_parse_leaf_spans_match_words(words: &[WordLike], parse: &SyntaxParse) -> bool {
    text_syntax_leaf_spans_match_words(words, &parse.parse_tree)
}

#[requires(true)]
#[ensures(true)]
fn recovered_syntax_parse_conserves_word_spans(
    words: &[WordLike],
    parse: &RecoveredSyntaxParse,
) -> bool {
    recovered_syntax_tree_conserves_word_spans(words, &parse.parse_tree)
}

#[requires(true)]
#[ensures(true)]
fn syntax_recovery_parse_conserves_word_spans(
    words: &[WordLike],
    parse: &SyntaxRecoveryParse,
) -> bool {
    match parse.as_data() {
        data!(SyntaxRecoveryParse::Valid { parse }) => {
            syntax_parse_leaf_spans_match_words(words, parse)
        }
        data!(SyntaxRecoveryParse::Recovered { parse }) => {
            recovered_syntax_parse_conserves_word_spans(words, parse)
        }
        data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { .. })
        | data!(SyntaxRecoveryParse::Interrupted) => true,
    }
}

#[requires(true)]
#[ensures(true)]
fn is_indicator_word(word: &Word) -> bool {
    word.cmavo()
        .is_some_and(|cmavo| cmavo.indicator_selmaho().is_some() || cmavo == Cmavo::Y)
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxRecoveryErrorPolicy {
    per_statement: NonZeroUsize,
    global_hard_cap: NonZeroUsize,
}

impl SyntaxRecoveryErrorPolicy {
    pub const DEFAULT_PER_STATEMENT: NonZeroUsize =
        NonZeroUsize::new(4).expect("the default per-statement cap is non-zero");
    pub const DEFAULT_GLOBAL_HARD_CAP: NonZeroUsize =
        NonZeroUsize::new(128).expect("the default global hard cap is non-zero");

    #[requires(true)]
    #[ensures(ret == self.per_statement)]
    pub fn per_statement(&self) -> NonZeroUsize {
        self.per_statement
    }

    #[requires(true)]
    #[ensures(ret == self.global_hard_cap)]
    pub fn global_hard_cap(&self) -> NonZeroUsize {
        self.global_hard_cap
    }

    #[requires(limit > 0)]
    #[ensures(ret.per_statement().get() == limit)]
    pub fn with_per_statement_limit(mut self, limit: usize) -> Self {
        self.per_statement =
            NonZeroUsize::new(limit).expect("the per-statement cap precondition excludes zero");
        self
    }

    #[requires(limit > 0)]
    #[ensures(ret.global_hard_cap().get() == limit)]
    pub fn with_global_hard_cap(mut self, limit: usize) -> Self {
        self.global_hard_cap =
            NonZeroUsize::new(limit).expect("the global hard cap precondition excludes zero");
        self
    }
}

impl Default for SyntaxRecoveryErrorPolicy {
    #[requires(true)]
    #[ensures(ret.per_statement() == SyntaxRecoveryErrorPolicy::DEFAULT_PER_STATEMENT)]
    #[ensures(ret.global_hard_cap() == SyntaxRecoveryErrorPolicy::DEFAULT_GLOBAL_HARD_CAP)]
    fn default() -> Self {
        Self {
            per_statement: Self::DEFAULT_PER_STATEMENT,
            global_hard_cap: Self::DEFAULT_GLOBAL_HARD_CAP,
        }
    }
}

/// The grammar rule that a parse starts from.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SyntaxParseEntry {
    /// A whole text.
    Text,
    /// A run of NIhO-led paragraphs, read as a text reads the paragraphs that follow a NIhO:
    /// the input starts with the NIhO of its first paragraph. At every position, the parser
    /// tries the same alternatives as when it reaches these paragraphs inside a whole text.
    /// The parse tree is the text that consists of this run only.
    NihoParagraphs,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ParseOptions {
    pub trace: TraceOptions,
    pub dialect: DialectDefinition,
    pub error_context_depth: usize,
    pub recovery_error_policy: SyntaxRecoveryErrorPolicy,
    /// Cooperative stop flag. Serde omits it: saved options have no deadline.
    #[serde(skip, default)]
    pub cancellation: CancellationToken,
}

impl Default for ParseOptions {
    #[requires(true)]
    #[ensures(true)]
    fn default() -> Self {
        Self {
            trace: TraceOptions::default(),
            dialect: DialectDefinition::default(),
            error_context_depth: 1,
            recovery_error_policy: SyntaxRecoveryErrorPolicy::default(),
            cancellation: CancellationToken::never(),
        }
    }
}

#[derive(Debug, Clone)]
#[invariant(true)]
pub struct SyntaxParseAttempt {
    pub result: Result<SyntaxParse, SyntaxError>,
    pub trace: Option<TraceReport>,
}

#[invariant(errors.windows(2).all(|window| syntax_error_byte_start(&window[0]) <= syntax_error_byte_start(&window[1])))]
#[expensive_invariant(errors.is_empty() == recovered_syntax_tree_has_no_error_slots(&parse_tree))]
#[expensive_invariant({
    let mut visitor = RecoveredSyntaxErrorIndexVisitor {
        error_count: errors.len(),
        indices_in_range: true,
    };
    generated_model::recovered::TreeNode::visit_in_order(parse_tree, &mut visitor);
    visitor.indices_in_range
})]
#[derive(Debug, Clone)]
pub struct RecoveredSyntaxParse {
    pub parse_tree: Box<generated_model::recovered::TextSyntax>,
    pub errors: Vec<SyntaxError>,
    pub warnings: Vec<SyntaxWarning>,
}

/// A recovered-tree result with one selected attempt's trace.
///
/// The trace follows the selection rules on [`SyntaxRecoveryParseAttempt`].
/// It does not describe the whole recovery search.
#[derive(Debug, Clone)]
#[invariant(true)]
pub struct RecoveredSyntaxParseAttempt {
    /// Returns an error if cancellation stopped the parse or the input spans
    /// violate the source attribution order.
    pub result: Result<RecoveredSyntaxParse, SyntaxError>,
    pub trace: Option<TraceReport>,
}

#[invariant(::Valid => parse.warnings.iter().all(|warning| !warning.anchor.source_spans().is_empty()))]
#[invariant(::Recovered => !parse.errors.is_empty())]
#[invariant(::Interrupted => true)]
#[invariant(::InvalidPreparedTokenOrder { .. } => true)]
#[derive(Debug, Clone)]
pub enum SyntaxRecoveryParse {
    Valid {
        parse: SyntaxParse,
    },
    Recovered {
        parse: RecoveredSyntaxParse,
    },
    /// The source spans of the prepared tokens are out of order.
    InvalidPreparedTokenOrder {
        error: PreparedTokenOrderError,
    },
    /// The cancellation flag stopped the parse. There is no tree and no syntax error.
    Interrupted,
}

/// A syntax result with one selected attempt's trace.
///
/// The parser first tries to parse without error recovery. If that succeeds or
/// is interrupted, it returns that report. Otherwise it repeats the strict
/// parse to record where recovery can resume. That retry supplies the initial
/// report for recovery, or the returned report if the retry succeeds or stops.
///
/// For each syntax error, the parser tries to resume by skipping input or
/// marking a missing part. If those trials do not help, the parser can also
/// try skipping to the end of input
/// for that error. In either case, each rejected trial replaces the report
/// held so far. If the parser accepts a trial that reaches a later error, it
/// keeps that trial's report when it moves on to the next error.
///
/// A trial that completes the parse with all recovery steps applied can
/// supply the returned tree and report. Some trials can start skipping
/// before the error position chosen for that trial. The parser can save a
/// success at that position while it tries earlier starts. If the saved trial
/// wins, the parser returns the report from that trial.
///
/// After the search for errors ends, the parser can try one last pass.
/// This pass requires a selected recovery step for an earlier error and
/// room under the current statement's error limit. It keeps earlier steps
/// and tries skipping from the current error to the end of input. Only a selected success supplies
/// a new report. Failed or interrupted trials leave the current report in place.
///
/// If recovery stops on cancellation, it returns the report it held at the
/// time. A saved success or a trial that reached a later error supplies its
/// report only if the parser selects it. If recovery ends without a successful
/// trial, the parser builds a tree from the input and errors found so far.
/// It returns that tree with the report it holds at that point.
///
/// Reports are never merged. Limits and failure summaries apply to the
/// selected attempt only. See [`TraceReport`] for which parser probes are traced.
#[invariant(true)]
#[derive(Debug, Clone)]
pub struct SyntaxRecoveryParseAttempt {
    pub result: SyntaxRecoveryParse,
    pub trace: Option<TraceReport>,
}

#[requires(true)]
#[ensures(true)]
fn recovered_syntax_tree_has_no_error_slots(
    parse_tree: &generated_model::recovered::TextSyntax,
) -> bool {
    jbotci_tree::RecoveredFieldState::recovery_error_slots(parse_tree) == 0
}

#[invariant(true)]
struct RecoveredSyntaxErrorIndexVisitor {
    error_count: usize,
    indices_in_range: bool,
}

impl<'tree> TreeVisitor<'tree> for RecoveredSyntaxErrorIndexVisitor {
    type Node = generated_model::recovered::NodeRef<'tree>;
    type Atom = generated_model::recovered::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        let Some(error_index) = item.recovery_error_index() else {
            self.indices_in_range = false;
            return;
        };
        if error_index >= self.error_count {
            self.indices_in_range = false;
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn syntax_error_byte_start(error: &SyntaxError) -> usize {
    match error {
        SyntaxError::Parse { byte_start, .. } => *byte_start,
        SyntaxError::InvalidPreparedTokenOrder(error) => error.byte_start,
        SyntaxError::NotImplemented | SyntaxError::Interrupted => 0,
    }
}

impl ParseOptions {
    #[requires(true)]
    #[ensures(ret.dialect == *definition)]
    pub fn with_dialect_definition(mut self, definition: &DialectDefinition) -> Self {
        self.dialect = definition.clone();
        self
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn with_trace_options(mut self, trace: TraceOptions) -> Self {
        self.trace = trace;
        self
    }

    #[requires(true)]
    #[ensures(ret.error_context_depth == depth)]
    pub fn with_error_context_depth(mut self, depth: usize) -> Self {
        self.error_context_depth = depth;
        self
    }

    #[requires(max_recovery_errors > 0)]
    #[ensures(ret.recovery_error_policy.global_hard_cap().get() == max_recovery_errors)]
    pub fn with_max_recovery_errors(mut self, max_recovery_errors: usize) -> Self {
        self.recovery_error_policy = self
            .recovery_error_policy
            .with_global_hard_cap(max_recovery_errors);
        self
    }

    /// Replace the stop flag. Callers without a deadline pass [`CancellationToken::never`].
    #[requires(true)]
    #[ensures(ret.cancellation == *cancellation)]
    pub fn with_cancellation(mut self, cancellation: &CancellationToken) -> Self {
        self.cancellation = cancellation.clone();
        self
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[invariant(::Parse => true)]
#[invariant(::Interrupted => true)]
#[invariant(::InvalidPreparedTokenOrder(_) => true)]
pub enum SyntaxError {
    #[error("syntax parsing is not implemented yet")]
    NotImplemented,
    #[error(transparent)]
    InvalidPreparedTokenOrder(#[from] PreparedTokenOrderError),
    /// The cancellation flag stopped the parse. This is not a syntax error.
    #[error("computation interrupted")]
    Interrupted,
    #[error("syntax error at byte {byte_start}: {reason}")]
    Parse {
        kind: SyntaxErrorKind,
        byte_start: usize,
        byte_end: usize,
        reason: String,
        expected: Vec<String>,
        expectations: Vec<SyntaxExpectation>,
        contexts: Vec<SyntaxConstructContext>,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[invariant(true)]
pub enum SyntaxErrorKind {
    UnexpectedEnd,
    UnexpectedCmavo,
    UnexpectedBrivla,
    UnexpectedCmevla,
    UnexpectedQuote,
    UnexpectedLerfu,
    UnexpectedZeiCompound,
    UnexpectedWord,
    IncompleteText,
    IncompleteStatement,
    IncompleteBridi,
    IncompleteTerm,
    IncompleteSumti,
    IncompleteSelbri,
    IncompleteFreeModifier,
    IncompleteMekso,
    IncompleteQuote,
    IncompleteForethoughtConnection,
    InvalidBridiTailConnection,
    InvalidConstruct,
}

impl SyntaxErrorKind {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn code(self) -> &'static str {
        match self {
            Self::UnexpectedEnd => "syntax.unexpected-end",
            Self::UnexpectedCmavo => "syntax.unexpected-cmavo",
            Self::UnexpectedBrivla => "syntax.unexpected-brivla",
            Self::UnexpectedCmevla => "syntax.unexpected-cmevla",
            Self::UnexpectedQuote => "syntax.unexpected-quote",
            Self::UnexpectedLerfu => "syntax.unexpected-lerfu",
            Self::UnexpectedZeiCompound => "syntax.unexpected-zei-compound",
            Self::UnexpectedWord => "syntax.unexpected-word",
            Self::IncompleteText => "syntax.incomplete-text",
            Self::IncompleteStatement => "syntax.incomplete-statement",
            Self::IncompleteBridi => "syntax.incomplete-bridi",
            Self::IncompleteTerm => "syntax.incomplete-term",
            Self::IncompleteSumti => "syntax.incomplete-sumti",
            Self::IncompleteSelbri => "syntax.incomplete-selbri",
            Self::IncompleteFreeModifier => "syntax.incomplete-free-modifier",
            Self::IncompleteMekso => "syntax.incomplete-mekso",
            Self::IncompleteQuote => "syntax.incomplete-quote",
            Self::IncompleteForethoughtConnection => "syntax.incomplete-forethought-connection",
            Self::InvalidBridiTailConnection => "syntax.invalid-bridi-tail-connection",
            Self::InvalidConstruct => "syntax.invalid-construct",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn message(self) -> &'static str {
        match self {
            Self::UnexpectedEnd => "unexpected end of input",
            Self::UnexpectedCmavo => "unexpected cmavo",
            Self::UnexpectedBrivla => "unexpected brivla",
            Self::UnexpectedCmevla => "unexpected cmevla",
            Self::UnexpectedQuote => "unexpected quote",
            Self::UnexpectedLerfu => "unexpected lerfu word",
            Self::UnexpectedZeiCompound => "unexpected ZEI compound",
            Self::UnexpectedWord => "unexpected word",
            Self::IncompleteText => "incomplete text",
            Self::IncompleteStatement => "incomplete statement",
            Self::IncompleteBridi => "incomplete bridi",
            Self::IncompleteTerm => "incomplete term",
            Self::IncompleteSumti => "incomplete sumti",
            Self::IncompleteSelbri => "incomplete selbri",
            Self::IncompleteFreeModifier => "incomplete free modifier",
            Self::IncompleteMekso => "incomplete mekso expression",
            Self::IncompleteQuote => "incomplete quote",
            Self::IncompleteForethoughtConnection => "incomplete forethought connection",
            Self::InvalidBridiTailConnection => "invalid bridi-tail connection",
            Self::InvalidConstruct => "invalid syntax construct",
        }
    }
}

#[invariant(::Cmavo(cmavo) => !cmavo.canonical_text().is_empty())]
#[invariant(::Selmaho(selmaho) => !selmaho.name().is_empty())]
#[invariant(::WordCategory(category) => !category.display_name().is_empty())]
#[invariant(::Named(name) => !name.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SyntaxExpectedToken {
    Cmavo(Cmavo),
    Selmaho(Selmaho),
    WordCategory(SyntaxWordCategory),
    EndOfInput,
    Named(String),
}

impl SyntaxExpectedToken {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn summary_text(&self) -> String {
        match self.as_data() {
            data!(SyntaxExpectedToken::Cmavo(cmavo)) => cmavo.canonical_text().to_owned(),
            data!(SyntaxExpectedToken::Selmaho(selmaho)) => selmaho.name().to_owned(),
            data!(SyntaxExpectedToken::WordCategory(category)) => {
                category.display_name().to_owned()
            }
            data!(SyntaxExpectedToken::EndOfInput) => "end of input".to_owned(),
            data!(SyntaxExpectedToken::Named(name)) => name.clone(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn role(&self) -> DiagnosticTextRole {
        match self.as_data() {
            data!(SyntaxExpectedToken::Cmavo(_)) => DiagnosticTextRole::SpecificWord,
            data!(SyntaxExpectedToken::Selmaho(_)) => DiagnosticTextRole::Selmaho,
            data!(SyntaxExpectedToken::WordCategory(_)) => DiagnosticTextRole::WordCategory,
            data!(SyntaxExpectedToken::EndOfInput) | data!(SyntaxExpectedToken::Named(_)) => {
                DiagnosticTextRole::Plain
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SyntaxWordCategory {
    Brivla,
    Cmevla,
    SelbriWord,
    ProSumti,
    LetterWord,
    Quote,
    ReplacementQuote,
}

impl SyntaxWordCategory {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub(crate) fn trace_label(self) -> &'static str {
        match self {
            Self::ReplacementQuote => "LOhAI/LEhAI quote",
            _ => self.display_name(),
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn display_name(self) -> &'static str {
        match self {
            Self::Brivla => "BRIVLA",
            Self::Cmevla => "CMEVLA",
            Self::SelbriWord => "SELBRI WORD",
            Self::ProSumti => "PRO-SUMTI",
            Self::LetterWord => "LERFU",
            Self::Quote => "QUOTE",
            Self::ReplacementQuote => "REPLACEMENT QUOTE",
        }
    }
}

#[invariant(!construct.is_empty())]
#[invariant(byte_start <= byte_end)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SyntaxConstructContext {
    pub construct: String,
    pub byte_start: usize,
    pub byte_end: usize,
}

impl SyntaxConstructContext {
    #[requires(!construct.is_empty())]
    #[requires(byte_start <= byte_end)]
    #[ensures(true)]
    pub fn new(construct: String, byte_start: usize, byte_end: usize) -> Self {
        new!(SyntaxConstructContext {
            construct,
            byte_start,
            byte_end,
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum SyntaxConstructWiring {
    Parser,
    ParserInternal,
    Synthetic,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
enum SyntaxConstructIncompleteAttribution {
    Direct,
    GenericConnectiveParent,
    GenericConnectiveContext,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct SyntaxConstructMetadata {
    name: &'static str,
    parent: Option<&'static str>,
    incomplete_attribution: SyntaxConstructIncompleteAttribution,
    wiring: SyntaxConstructWiring,
}

macro_rules! parser_construct_metadata {
    ($name:literal, $parent:literal) => {
        SyntaxConstructMetadata {
            name: $name,
            parent: Some($parent),
            incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
            wiring: SyntaxConstructWiring::ParserInternal,
        }
    };
}

const SYNTAX_CONSTRUCT_METADATA: &[SyntaxConstructMetadata] = &[
    SyntaxConstructMetadata {
        name: "bridi",
        parent: Some("statement"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "prenex",
        parent: Some("statement"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "text group",
        parent: Some("statement"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "statement",
        parent: Some("text"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "fragment",
        parent: Some("text"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "free modifier",
        parent: Some("text"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "terms",
        parent: Some("bridi"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "tail terms",
        parent: Some("bridi"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Synthetic,
    },
    SyntaxConstructMetadata {
        name: "forethought bridi connection",
        parent: Some("bridi"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "term",
        parent: Some("terms"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "termset",
        parent: Some("terms"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "sumti",
        parent: Some("term"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "tag",
        parent: Some("term"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "place tag",
        parent: Some("term"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "place tag continuation",
        parent: Some("place tag"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "NA KU term",
        parent: Some("term"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "description",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "pro-sumti",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Synthetic,
    },
    SyntaxConstructMetadata {
        name: "name",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "quote",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "number sumti",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "lerfu string",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "converted sumti",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "mex selbri",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "bridi description",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "forethought sumti connection",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "relative clauses",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "descriptor",
        parent: Some("description"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "description tail",
        parent: Some("description"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "relative clause",
        parent: Some("relative clauses"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "relative bridi",
        parent: Some("relative clause"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "selbri relative clauses",
        parent: Some("selbri"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "selbri relative clause",
        parent: Some("selbri relative clauses"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "sumti association phrase",
        parent: Some("relative clause"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "mex",
        parent: Some("number sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "operand",
        parent: Some("mex"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "operator",
        parent: Some("mex"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "forethought mex",
        parent: Some("mex"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "reverse Polish mex",
        parent: Some("mex"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "number",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "parenthesized mex",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "selbri operand",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "sumti operand",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "mekso array",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "mekso array element",
        parent: Some("mekso array"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "qualified operand",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "scalar-negated operand",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "LAhE-qualified operand",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "number operand",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "parenthesized operand",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "mex precedence continuation",
        parent: Some("mex"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "qualified mex",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "scalar-negated mex",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "LAhE-qualified mex",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "grouped operand continuation",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "VUhU operator",
        parent: Some("operator"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "operand-to-operator",
        parent: Some("operator"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "selbri-to-operator",
        parent: Some("operator"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "converted operator",
        parent: Some("operator"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "selbri",
        parent: Some("bridi"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "negated selbri",
        parent: Some("selbri"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "forethought selbri connection",
        parent: Some("selbri"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "tanru",
        parent: Some("selbri"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "tanru unit",
        parent: Some("tanru"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "abstraction",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "grouped tanru",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "sumti-to-selbri",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "operator-to-selbri",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "ordinal selbri",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "modal conversion",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "linked arguments",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "selbri relative phrase",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Synthetic,
    },
    SyntaxConstructMetadata {
        name: "subbridi",
        parent: Some("abstraction"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "quantifier",
        parent: Some("description"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "simple tense/modal",
        parent: Some("tag"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Synthetic,
    },
    SyntaxConstructMetadata {
        name: "FIhO modal",
        parent: Some("tag"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "connected tag",
        parent: Some("tag"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    parser_construct_metadata!("baseline term tag", "tag"),
    parser_construct_metadata!("baseline term tag atom", "baseline term tag"),
    parser_construct_metadata!("baseline term connected tag", "baseline term tag"),
    parser_construct_metadata!(
        "baseline term connected tag continuation",
        "baseline term connected tag"
    ),
    parser_construct_metadata!("experimental tag atom run", "tag"),
    parser_construct_metadata!(
        "experimental tag atom run body",
        "experimental tag atom run"
    ),
    parser_construct_metadata!("experimental tag atom", "experimental tag atom run body"),
    parser_construct_metadata!("experimental BAI tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental CAhA tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental CUhE tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental FA tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental FAhA tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental FIhO tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental KI tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental PU tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental ROI tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental TAhE tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental VA tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental VEhA tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental VIhA tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental ZAhO tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental ZEhA tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental ZI tag atom", "experimental tag atom"),
    parser_construct_metadata!("experimental number", "experimental ROI tag atom"),
    parser_construct_metadata!("experimental number atom", "experimental number"),
    parser_construct_metadata!("experimental PA number atom", "experimental number atom"),
    parser_construct_metadata!("experimental MOhE number atom", "experimental number atom"),
    parser_construct_metadata!("experimental NIhE number atom", "experimental number atom"),
    parser_construct_metadata!("experimental ROI interval", "experimental ROI tag atom"),
    parser_construct_metadata!(
        "experimental parenthesized ROI interval",
        "experimental ROI interval"
    ),
    parser_construct_metadata!("experimental prefixed tag atom", "experimental tag atom"),
    SyntaxConstructMetadata {
        name: "modal tag",
        parent: Some("simple tense/modal"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "time tense",
        parent: Some("simple tense/modal"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "space tense",
        parent: Some("simple tense/modal"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "vocative phrase",
        parent: Some("free modifier"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "parenthetical text",
        parent: Some("free modifier"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "metalinguistic comment",
        parent: Some("free modifier"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "reciprocal",
        parent: Some("free modifier"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "subscript",
        parent: Some("free modifier"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "utterance ordinal",
        parent: Some("free modifier"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "replacement phrase",
        parent: Some("free modifier"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "word quote",
        parent: Some("quote"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Synthetic,
    },
    SyntaxConstructMetadata {
        name: "text quote",
        parent: Some("quote"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "word-sequence quote",
        parent: Some("quote"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Synthetic,
    },
    SyntaxConstructMetadata {
        name: "non-Lojban quote",
        parent: Some("quote"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Synthetic,
    },
    SyntaxConstructMetadata {
        name: "paragraphs",
        parent: Some("text"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "paragraph",
        parent: Some("paragraphs"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "paragraph statement sequence",
        parent: Some("paragraph"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "paragraph statement",
        parent: Some("paragraph statement sequence"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    parser_construct_metadata!("statement atom", "statement"),
    parser_construct_metadata!("BO statement", "statement"),
    parser_construct_metadata!("statement join", "statement connection"),
    parser_construct_metadata!("BO statement connection", "BO statement"),
    parser_construct_metadata!("BO statement connective", "BO statement connection"),
    parser_construct_metadata!("sentence trailer", "bridi"),
    parser_construct_metadata!("sentence trailer connective", "sentence trailer"),
    parser_construct_metadata!("statement stag", "tag"),
    parser_construct_metadata!("experimental statement stag", "statement stag"),
    parser_construct_metadata!("statement tense modal", "statement stag"),
    parser_construct_metadata!("statement tense", "statement tense modal"),
    parser_construct_metadata!("statement stag atom run", "experimental statement stag"),
    parser_construct_metadata!("statement stag prefixed atom", "statement stag atom run"),
    parser_construct_metadata!("statement stag atom", "statement stag prefixed atom"),
    parser_construct_metadata!("statement stag ROI placement", "statement stag atom"),
    parser_construct_metadata!("statement stag FEhE placement", "statement stag atom"),
    parser_construct_metadata!("statement stag spatial property", "statement stag atom"),
    parser_construct_metadata!("statement stag MOhI placement", "statement stag atom"),
    parser_construct_metadata!("experimental stag connective", "statement stag"),
    SyntaxConstructMetadata {
        name: "statement connection",
        parent: Some("statement"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "statement connective",
        parent: Some("statement connection"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "leading indicator",
        parent: Some("text"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "bridi tail",
        parent: Some("bridi"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "bridi tail connective",
        parent: Some("bridi tail"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "forethought bridi branch",
        parent: Some("forethought bridi connection"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "term connection",
        parent: Some("term"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "term connection continuation",
        parent: Some("term connection"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "term connective",
        parent: Some("term connection"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "termset connection",
        parent: Some("termset"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "termset connection continuation",
        parent: Some("termset connection"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "termset continuation",
        parent: Some("termset"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "FIhOI adverbial",
        parent: Some("term"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "SOI adverbial",
        parent: Some("term"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "NA term",
        parent: Some("term"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "converted term",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "scalar-negated term",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "elided sumti",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "sumti connection",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "sumti connective",
        parent: Some("sumti connection"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "sumti relative phrase",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "quantified sumti",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "scalar-negated sumti",
        parent: Some("sumti"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "relative clause connective",
        parent: Some("relative clauses"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "number mex",
        parent: Some("number"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "number continuation",
        parent: Some("number"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "number or lerfu string",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "lerfu word",
        parent: Some("lerfu string"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "lerfu string continuation",
        parent: Some("lerfu string"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "mex precedence tail",
        parent: Some("mex"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "mex continuation",
        parent: Some("mex"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "reverse Polish mex tail",
        parent: Some("reverse Polish mex"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "operand connective",
        parent: Some("operand"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "operand continuation",
        parent: Some("operand connective"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "operator continuation",
        parent: Some("operator"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "grouped operator continuation",
        parent: Some("operator continuation"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "inner operator",
        parent: Some("operator"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "simple operator",
        parent: Some("inner operator"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "atomic operator",
        parent: Some("simple operator"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "experimental connective operator",
        parent: Some("atomic operator"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "forethought operator connective",
        parent: Some("inner operator"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "grouped operator",
        parent: Some("operator"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "selbri connection",
        parent: Some("selbri"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "selbri connection continuation",
        parent: Some("selbri connection"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "selbri connective",
        parent: Some("selbri connection"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "tagged selbri",
        parent: Some("selbri"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "grouped selbri connection continuation",
        parent: Some("selbri connection continuation"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "BO-bound selbri",
        parent: Some("selbri connection"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "BO-bound selbri continuation",
        parent: Some("BO-bound selbri"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "plain BO selbri",
        parent: Some("BO-bound selbri"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "plain BO selbri continuation",
        parent: Some("plain BO selbri"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "plain BO tanru unit",
        parent: Some("plain BO selbri"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "pro-bridi assignment",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "pro-bridi",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "scalar-negated tanru unit",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "sumti selbri",
        parent: Some("tanru unit"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "abstractor connection",
        parent: Some("abstraction"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    // `ek` is shared by sumti, termset, and operand connections; the sumti
    // connective branch is the canonical diagnostic parent because it is the
    // closest user-facing EK connection class and keeps EK failures in the
    // sumti/term family instead of the broader operand/mekso family.
    SyntaxConstructMetadata {
        name: "ek",
        parent: Some("sumti connective"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::GenericConnectiveParent,
        wiring: SyntaxConstructWiring::Parser,
    },
    // `jek` is reused by statement, selbri, and operator connections. The
    // selbri connective parent matches the existing connective hierarchy and
    // gives the most useful incomplete-selbri attribution for bare JA/JAI
    // connection failures.
    SyntaxConstructMetadata {
        name: "jek",
        parent: Some("selbri connective"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::GenericConnectiveParent,
        wiring: SyntaxConstructWiring::Parser,
    },
    // `joik` spans sumti, term, selbri, bridi-tail, statement, and operator
    // connections. The selbri connective parent is the canonical midpoint used
    // by neighboring connective entries; more specific parser contexts can
    // still refine to sumti, term, or mekso constructs when available.
    SyntaxConstructMetadata {
        name: "joik",
        parent: Some("selbri connective"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::GenericConnectiveParent,
        wiring: SyntaxConstructWiring::Parser,
    },
    // `interval` is the BIhI/GAhO branch inside `joik`, so its canonical
    // parent is `joik` even though joik itself is reused by several connection
    // families.
    SyntaxConstructMetadata {
        name: "interval",
        parent: Some("joik"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::GenericConnectiveParent,
        wiring: SyntaxConstructWiring::Parser,
    },
    // This is the grammar-level non-logical connective class around JOI/BIhI.
    // It follows `joik` to the selbri connective branch so diagnostics stay
    // consistent with neighboring logical/non-logical connective entries.
    SyntaxConstructMetadata {
        name: "non-logical connective",
        parent: Some("selbri connective"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::GenericConnectiveParent,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "gihek",
        parent: Some("bridi tail connective"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "forethought selbri connective",
        parent: Some("forethought selbri connection"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    // The unqualified forethought connective label is emitted for the generic
    // GA/GI connective shape. `forethought bridi connection` is the canonical
    // parent; parser contexts with known sumti, selbri, or mex ancestry use the
    // specialized forethought construct entries instead.
    SyntaxConstructMetadata {
        name: "forethought connective",
        parent: Some("forethought bridi connection"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::GenericConnectiveContext,
        wiring: SyntaxConstructWiring::Parser,
    },
    // Tag connectives occur in both tense/modal tags and simple tags. The
    // connected-tag parent keeps them under the adverbial/tag diagnostic branch
    // rather than forcing a time/space-specific parent too early.
    SyntaxConstructMetadata {
        name: "tag connective",
        parent: Some("connected tag"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::GenericConnectiveParent,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "connected tag continuation",
        parent: Some("connected tag"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "interval property",
        parent: Some("simple tense/modal"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "time interval",
        parent: Some("time tense"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "space interval",
        parent: Some("space tense"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "space interval property",
        parent: Some("space interval"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "vocative marker",
        parent: Some("vocative phrase"),
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "text",
        parent: None,
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Parser,
    },
    SyntaxConstructMetadata {
        name: "parse_text",
        parent: None,
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Synthetic,
    },
    SyntaxConstructMetadata {
        name: "end of input",
        parent: None,
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Synthetic,
    },
    SyntaxConstructMetadata {
        name: "syntax construct",
        parent: None,
        incomplete_attribution: SyntaxConstructIncompleteAttribution::Direct,
        wiring: SyntaxConstructWiring::Synthetic,
    },
];

#[requires(!construct.is_empty())]
#[ensures(ret.as_ref().is_none_or(|metadata| metadata.name == construct))]
fn syntax_construct_metadata(construct: &str) -> Option<&'static SyntaxConstructMetadata> {
    SYNTAX_CONSTRUCT_METADATA
        .iter()
        .find(|metadata| metadata.name == construct)
}

#[requires(!construct.is_empty())]
#[ensures(true)]
pub(crate) fn syntax_construct_parent(construct: &str) -> Option<&'static str> {
    syntax_construct_metadata(construct).and_then(|metadata| metadata.parent)
}

#[requires(!construct.is_empty())]
#[requires(syntax_construct_is_known(construct))]
#[ensures(ret < SYNTAX_CONSTRUCT_METADATA.len())]
pub(crate) fn syntax_construct_depth(construct: &str) -> usize {
    let mut depth = 0;
    let mut current = construct;
    while let Some(parent) = syntax_construct_parent(current) {
        depth += 1;
        current = parent;
    }
    depth
}

#[requires(!construct.is_empty())]
#[ensures(ret -> !construct.is_empty())]
pub(crate) fn syntax_construct_is_known(construct: &str) -> bool {
    syntax_construct_metadata(construct).is_some()
}

#[requires(!construct.is_empty())]
#[ensures(ret -> syntax_construct_is_known(construct))]
pub(crate) fn syntax_construct_is_diagnostic_context(construct: &str) -> bool {
    syntax_construct_metadata(construct)
        .is_some_and(|metadata| metadata.wiring != SyntaxConstructWiring::ParserInternal)
}

#[requires(!construct.is_empty())]
#[ensures(ret -> syntax_construct_is_known(construct))]
pub(crate) fn syntax_construct_uses_generic_incomplete_attribution(construct: &str) -> bool {
    syntax_construct_metadata(construct).is_some_and(|metadata| {
        matches!(
            metadata.incomplete_attribution,
            SyntaxConstructIncompleteAttribution::GenericConnectiveParent
                | SyntaxConstructIncompleteAttribution::GenericConnectiveContext
        )
    })
}

#[requires(!construct.is_empty())]
#[ensures(ret.as_ref().is_none_or(|parent| !parent.is_empty()))]
pub(crate) fn syntax_construct_generic_incomplete_parent(construct: &str) -> Option<&'static str> {
    let metadata = syntax_construct_metadata(construct)?;
    if metadata.incomplete_attribution
        != SyntaxConstructIncompleteAttribution::GenericConnectiveParent
    {
        return None;
    }
    metadata.parent
}

#[requires(!construct.is_empty())]
#[requires(syntax_construct_is_known(construct))]
#[ensures(ret == matches!(construct, "text" | "parse_text"))]
pub(crate) fn syntax_construct_is_root(construct: &str) -> bool {
    matches!(construct, "text" | "parse_text")
}

#[requires(!ancestor.is_empty())]
#[requires(!descendant.is_empty())]
#[ensures(ret.as_ref().is_none_or(|child| !child.is_empty()))]
pub(crate) fn syntax_immediate_child_under(ancestor: &str, descendant: &str) -> Option<String> {
    if ancestor == descendant || !syntax_construct_is_known(ancestor) {
        return None;
    }
    let mut child = descendant;
    let mut parent = syntax_construct_parent(child)?;
    while parent != ancestor {
        child = parent;
        parent = syntax_construct_parent(child)?;
    }
    Some(child.to_owned())
}

#[requires(!ancestor.is_empty())]
#[requires(!descendant.is_empty())]
#[ensures(ret -> syntax_construct_is_known(ancestor))]
pub(crate) fn syntax_construct_is_descendant_of(ancestor: &str, descendant: &str) -> bool {
    if ancestor == descendant || !syntax_construct_is_known(ancestor) {
        return false;
    }
    let mut current = descendant;
    while let Some(parent) = syntax_construct_parent(current) {
        if parent == ancestor {
            return true;
        }
        current = parent;
    }
    false
}

#[invariant(::ContinueCurrent { construct } => !construct.is_empty())]
#[invariant(::StartNested { construct } => !construct.is_empty())]
#[invariant(::EndThenStart { starts, ends } => !starts.is_empty() && ends.iter().all(|construct| !construct.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum SyntaxExpectationReason {
    ContinueCurrent { construct: String },
    StartNested { construct: String },
    EndThenStart { starts: String, ends: Vec<String> },
}

impl SyntaxExpectationReason {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn construct(&self) -> &str {
        match self.as_data() {
            data!(SyntaxExpectationReason::ContinueCurrent { construct })
            | data!(SyntaxExpectationReason::StartNested { construct }) => construct,
            data!(SyntaxExpectationReason::EndThenStart { starts, .. }) => starts,
        }
    }
}

#[invariant(!tokens.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct SyntaxExpectation {
    pub tokens: Vec<SyntaxExpectedToken>,
    pub reason: SyntaxExpectationReason,
}

impl SyntaxExpectation {
    #[requires(!tokens.is_empty())]
    #[ensures(true)]
    pub fn new(tokens: Vec<SyntaxExpectedToken>, reason: SyntaxExpectationReason) -> Self {
        new!(SyntaxExpectation { tokens, reason })
    }
}

impl SyntaxError {
    #[requires(true)]
    #[ensures(!ret.code.is_empty())]
    pub fn to_diagnostic(&self, source_id: Option<SourceId>, source: &str) -> Diagnostic {
        self.to_indexed_diagnostic(source_id, &IndexedSource::borrowed(source))
    }

    #[requires(true)]
    #[ensures(!ret.code.is_empty())]
    pub fn to_indexed_diagnostic(
        &self,
        source_id: Option<SourceId>,
        source: &IndexedSource<'_>,
    ) -> Diagnostic {
        match self {
            Self::NotImplemented => {
                let span = source
                    .span_from_bytes(source_id, ByteOffset(0), ByteOffset(0))
                    .expect("the start of a source string is always a valid source span");
                Diagnostic::new(
                    DiagnosticSeverity::Error,
                    DiagnosticPhase::Syntax,
                    "syntax.not-implemented".to_owned(),
                    "syntax parsing is not implemented yet".to_owned(),
                    vec![DiagnosticLabel::new(
                        span,
                        "syntax parser is unavailable".to_owned(),
                        true,
                    )],
                    Vec::new(),
                    None,
                )
            }
            Self::InvalidPreparedTokenOrder(error) => {
                let span = source
                    .span_from_bytes(
                        source_id.clone(),
                        ByteOffset(error.byte_start),
                        ByteOffset(error.byte_start),
                    )
                    .or_else(|_| source.span_from_bytes(source_id, ByteOffset(0), ByteOffset(0)))
                    .expect("the start of a source string is a valid source span");
                Diagnostic::new(
                    DiagnosticSeverity::Error,
                    DiagnosticPhase::Syntax,
                    "syntax.invalid-prepared-token-order".to_owned(),
                    error.to_string(),
                    vec![DiagnosticLabel::new(
                        span,
                        "token is out of source order".to_owned(),
                        true,
                    )],
                    Vec::new(),
                    Some(error.token_index),
                )
            }
            Self::Parse {
                kind,
                byte_start,
                byte_end,
                reason,
                expected,
                expectations,
                contexts,
            } => {
                let span = source
                    .span_from_bytes(
                        source_id.clone(),
                        ByteOffset(*byte_start),
                        ByteOffset(*byte_end),
                    )
                    .expect("syntax errors store offsets derived from the same source text");
                let mut labels = vec![DiagnosticLabel::new(span, reason.clone(), true)];
                for context in contexts {
                    let context_span = source
                        .span_from_bytes(
                            source_id.clone(),
                            ByteOffset(context.byte_start),
                            ByteOffset(context.byte_end),
                        )
                        .expect("syntax contexts store offsets derived from the same source text");
                    labels.push(DiagnosticLabel::new(
                        context_span,
                        format!("while parsing {}", context.construct),
                        false,
                    ));
                }
                Diagnostic::new(
                    DiagnosticSeverity::Error,
                    DiagnosticPhase::Syntax,
                    kind.code().to_owned(),
                    kind.message().to_owned(),
                    labels,
                    Vec::new(),
                    None,
                )
                .with_styled_notes(syntax_expected_notes(expected, expectations))
            }
            // Last resort if a caller forgot to match `Interrupted` first.
            // The code is not a syntax-error code, so a later reader can still
            // tell a cancelled parse apart from "no parse".
            Self::Interrupted => {
                let span = source
                    .span_from_bytes(source_id, ByteOffset(0), ByteOffset(0))
                    .expect("the start of a source string is always a valid source span");
                Diagnostic::new(
                    DiagnosticSeverity::Error,
                    DiagnosticPhase::Syntax,
                    "syntax.interrupted".to_owned(),
                    "computation interrupted".to_owned(),
                    vec![DiagnosticLabel::new(
                        span,
                        "computation interrupted".to_owned(),
                        true,
                    )],
                    Vec::new(),
                    None,
                )
            }
        }
    }
}

#[requires(true)]
#[ensures(ret.iter().all(|note| !note.segments.is_empty()))]
fn syntax_expected_notes(
    expected: &[String],
    expectations: &[SyntaxExpectation],
) -> Vec<DiagnosticStyledNote> {
    let mut notes = Vec::new();
    if !expectations.is_empty() {
        notes.push(DiagnosticStyledNote::new(
            DiagnosticNoteMode::Detailed,
            syntax_detailed_segments(expectations),
        ));
    } else if !expected.is_empty() {
        notes.push(DiagnosticStyledNote::new(
            DiagnosticNoteMode::Summary,
            syntax_summary_segments_from_strings(expected),
        ));
    }
    notes
}

#[requires(!expectations.is_empty())]
#[ensures(ret.starts_with("expected: "))]
pub(crate) fn syntax_expectation_summary_message(
    expectations: &[SyntaxExpectation],
    scope: Option<&str>,
) -> String {
    let constructs = syntax_expectation_summary_constructs(expectations, scope);
    format!("expected: {}", prose_list_text(&constructs))
}

#[requires(!expectations.is_empty())]
#[ensures(!ret.is_empty())]
fn syntax_expectation_summary_constructs(
    expectations: &[SyntaxExpectation],
    scope: Option<&str>,
) -> Vec<String> {
    let mut constructs = Vec::new();
    for expectation in merge_expectations_by_reason(expectations) {
        let construct = syntax_expectation_summary_construct(expectation.reason.construct(), scope);
        if !constructs.contains(&construct) {
            constructs.push(construct);
        }
    }
    if let Some(scope) = scope
        && constructs.len() > 1
    {
        constructs.retain(|construct| construct != scope);
    }
    if let Some(scope) = scope {
        let has_scoped_construct = constructs
            .iter()
            .any(|construct| syntax_construct_is_relevant_to_summary_scope(scope, construct));
        if has_scoped_construct {
            constructs.retain(|construct| {
                syntax_construct_is_relevant_to_summary_scope(scope, construct)
                    || syntax_construct_is_free_modifier_summary(construct)
                    || construct == "end of input"
            });
        }
    }
    constructs
}

#[requires(!scope.is_empty())]
#[requires(!construct.is_empty())]
#[ensures(true)]
fn syntax_construct_is_relevant_to_summary_scope(scope: &str, construct: &str) -> bool {
    if construct == scope {
        return true;
    }
    if syntax_construct_is_descendant_of(scope, construct) {
        return true;
    }
    if let Some(parent) = syntax_construct_parent(scope)
        && scope.starts_with("forethought ")
        && (construct == parent || syntax_construct_is_descendant_of(parent, construct))
    {
        return true;
    }
    false
}

#[requires(!construct.is_empty())]
#[ensures(true)]
fn syntax_construct_is_free_modifier_summary(construct: &str) -> bool {
    construct == "free modifier" || syntax_construct_is_descendant_of("free modifier", construct)
}

#[requires(!construct.is_empty())]
#[ensures(!ret.is_empty())]
fn syntax_expectation_summary_construct(construct: &str, scope: Option<&str>) -> String {
    if let Some(scope) = scope {
        if construct == scope {
            return construct.to_owned();
        }
        if let Some(child) = syntax_immediate_child_under(scope, construct) {
            return child;
        }
    }
    if construct != "free modifier" && syntax_construct_is_descendant_of("free modifier", construct)
    {
        "free modifier".to_owned()
    } else {
        construct.to_owned()
    }
}

#[requires(!items.is_empty())]
#[ensures(!ret.is_empty())]
fn prose_list_text(items: &[String]) -> String {
    let mut text = String::new();
    for (index, item) in items.iter().enumerate() {
        if index > 0 {
            push_prose_list_separator_text(&mut text, index, items.len());
        }
        text.push_str(item);
    }
    text
}

#[requires(index > 0)]
#[requires(index < len)]
#[ensures(!text.is_empty())]
fn push_prose_list_separator_text(text: &mut String, index: usize, len: usize) {
    if index + 1 == len {
        if len > 2 {
            text.push_str(", or ");
        } else {
            text.push_str(" or ");
        }
    } else {
        text.push_str(", ");
    }
}

#[requires(!expected.is_empty())]
#[ensures(!ret.is_empty())]
fn syntax_summary_segments_from_strings(expected: &[String]) -> Vec<DiagnosticTextSegment> {
    let mut segments = vec![
        keyword_segment("expected one of"),
        punctuation_segment(": "),
    ];
    for (index, item) in expected.iter().enumerate() {
        if index > 0 {
            push_prose_list_separator_segment(&mut segments, index, expected.len());
        }
        segments.push(plain_segment(item));
    }
    segments
}

#[requires(!expectations.is_empty())]
#[ensures(!ret.is_empty())]
fn syntax_detailed_segments(expectations: &[SyntaxExpectation]) -> Vec<DiagnosticTextSegment> {
    let mut segments = vec![keyword_segment("needs one of"), punctuation_segment(":")];
    let deduped = merge_expectations_by_reason(expectations);
    for expectation in &deduped {
        segments.push(plain_segment("\n"));
        segments.push(punctuation_segment("- "));
        push_expectation_segments(&mut segments, expectation);
    }
    segments
}

#[requires(true)]
#[ensures(ret.iter().all(|expectation| !expectation.tokens.is_empty()))]
fn merge_expectations_by_reason(expectations: &[SyntaxExpectation]) -> Vec<SyntaxExpectation> {
    let mut merged = Vec::<SyntaxExpectation>::new();
    for expectation in expectations {
        if let Some(existing) = merged
            .iter_mut()
            .find(|existing| existing.reason == expectation.reason)
        {
            let mut tokens = existing.tokens.clone();
            for token in &expectation.tokens {
                if !tokens.contains(token) {
                    tokens.push(token.clone());
                }
            }
            if tokens.len() != existing.tokens.len() {
                *existing = existing.clone().with_data(data! { tokens: tokens });
            }
        } else {
            merged.push(expectation.clone());
        }
    }
    for expectation in &mut merged {
        let mut tokens = expectation.tokens.clone();
        sort_syntax_tokens(&mut tokens);
        if tokens != expectation.tokens {
            *expectation = expectation.clone().with_data(data! { tokens: tokens });
        }
    }
    retain_innermost_continue_expectations(&mut merged);
    merged.sort_by(compare_syntax_expectations);
    merged
}

#[requires(expectations.iter().all(|expectation| !expectation.tokens.is_empty()))]
#[ensures(expectations.iter().all(|expectation| !expectation.tokens.is_empty()))]
fn retain_innermost_continue_expectations(expectations: &mut Vec<SyntaxExpectation>) {
    let keep = expectations
        .iter()
        .enumerate()
        .map(|(index, expectation)| {
            !has_deeper_continue_with_same_tokens(index, expectation, expectations)
        })
        .collect::<Vec<_>>();
    let mut index = 0;
    expectations.retain(|_| {
        let keep_current = keep[index];
        index += 1;
        keep_current
    });
}

#[requires(index < expectations.len())]
#[requires(!expectation.tokens.is_empty())]
#[ensures(true)]
fn has_deeper_continue_with_same_tokens(
    index: usize,
    expectation: &SyntaxExpectation,
    expectations: &[SyntaxExpectation],
) -> bool {
    let Some(construct) = continue_current_construct(&expectation.reason) else {
        return false;
    };
    let depth = syntax_construct_depth(construct);
    expectations.iter().enumerate().any(|(other_index, other)| {
        other_index != index
            && other.tokens == expectation.tokens
            && continue_current_construct(&other.reason)
                .is_some_and(|other_construct| syntax_construct_depth(other_construct) > depth)
    })
}

#[requires(true)]
#[ensures(ret.is_none_or(|construct| !construct.is_empty()))]
fn continue_current_construct(reason: &SyntaxExpectationReason) -> Option<&str> {
    match reason.as_data() {
        data!(SyntaxExpectationReason::ContinueCurrent { construct }) => Some(construct),
        _ => None,
    }
}

#[requires(!expectation.tokens.is_empty())]
#[ensures(true)]
fn push_expectation_segments(
    segments: &mut Vec<DiagnosticTextSegment>,
    expectation: &SyntaxExpectation,
) {
    match expectation.reason.as_data() {
        data!(SyntaxExpectationReason::ContinueCurrent { construct }) => {
            push_token_list(segments, &expectation.tokens);
            segments.push(punctuation_segment(" ["));
            segments.push(keyword_segment("continues"));
            segments.push(punctuation_segment(" "));
            segments.push(construct_segment(construct));
            segments.push(punctuation_segment("]"));
        }
        data!(SyntaxExpectationReason::StartNested { construct }) => {
            segments.push(construct_segment(construct));
            if !token_list_redundantly_names_construct(construct, &expectation.tokens) {
                segments.push(punctuation_segment(" ("));
                push_token_list(segments, &expectation.tokens);
                segments.push(punctuation_segment(")"));
            }
        }
        data!(SyntaxExpectationReason::EndThenStart { starts, ends }) => {
            segments.push(construct_segment(starts));
            if !token_list_redundantly_names_construct(starts, &expectation.tokens) {
                segments.push(punctuation_segment(" ("));
                push_token_list(segments, &expectation.tokens);
                segments.push(punctuation_segment(")"));
            }
            if !ends.is_empty() {
                segments.push(punctuation_segment(" ["));
                segments.push(keyword_segment("ends"));
                segments.push(punctuation_segment(" "));
                push_construct_list(segments, ends);
                segments.push(punctuation_segment("]"));
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn compare_syntax_expectations(left: &SyntaxExpectation, right: &SyntaxExpectation) -> Ordering {
    let bucket_order =
        syntax_reason_sort_bucket(&left.reason).cmp(&syntax_reason_sort_bucket(&right.reason));
    if bucket_order != Ordering::Equal {
        return bucket_order;
    }

    let depth_order =
        syntax_reason_sort_depth(&right.reason).cmp(&syntax_reason_sort_depth(&left.reason));
    if depth_order != Ordering::Equal {
        return depth_order;
    }

    let reason_order =
        syntax_reason_sort_order(&left.reason).cmp(&syntax_reason_sort_order(&right.reason));
    if reason_order != Ordering::Equal {
        return reason_order;
    }

    let construct_order =
        syntax_reason_sort_construct(&left.reason).cmp(syntax_reason_sort_construct(&right.reason));
    if construct_order != Ordering::Equal {
        return construct_order;
    }

    let end_order = syntax_reason_ends(&left.reason).cmp(syntax_reason_ends(&right.reason));
    if end_order != Ordering::Equal {
        return end_order;
    }

    compare_syntax_token_slices(&left.tokens, &right.tokens)
}

#[requires(true)]
#[ensures(ret <= 1)]
fn syntax_reason_sort_bucket(reason: &SyntaxExpectationReason) -> u8 {
    let construct = syntax_reason_sort_construct(reason);
    if construct == "free modifier" || syntax_construct_is_descendant_of("free modifier", construct)
    {
        0
    } else {
        1
    }
}

#[requires(true)]
#[ensures(true)]
fn syntax_reason_sort_depth(reason: &SyntaxExpectationReason) -> usize {
    syntax_construct_depth(syntax_reason_sort_construct(reason))
}

#[requires(true)]
#[ensures(ret <= 2)]
fn syntax_reason_sort_order(reason: &SyntaxExpectationReason) -> u8 {
    match reason.as_data() {
        data!(SyntaxExpectationReason::ContinueCurrent { .. }) => 0,
        data!(SyntaxExpectationReason::StartNested { .. }) => 1,
        data!(SyntaxExpectationReason::EndThenStart { .. }) => 2,
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn syntax_reason_sort_construct(reason: &SyntaxExpectationReason) -> &str {
    match reason.as_data() {
        data!(SyntaxExpectationReason::ContinueCurrent { construct })
        | data!(SyntaxExpectationReason::StartNested { construct }) => construct,
        data!(SyntaxExpectationReason::EndThenStart { starts, .. }) => starts,
    }
}

#[requires(true)]
#[ensures(true)]
fn syntax_reason_ends(reason: &SyntaxExpectationReason) -> &[String] {
    match reason.as_data() {
        data!(SyntaxExpectationReason::EndThenStart { ends, .. }) => ends,
        _ => &[],
    }
}

#[requires(true)]
#[ensures(true)]
fn compare_syntax_token_slices(
    left: &[SyntaxExpectedToken],
    right: &[SyntaxExpectedToken],
) -> Ordering {
    left.iter()
        .zip(right)
        .map(|(left, right)| compare_syntax_expected_tokens(left, right))
        .find(|order| *order != Ordering::Equal)
        .unwrap_or_else(|| left.len().cmp(&right.len()))
}

#[requires(true)]
#[ensures(true)]
fn sort_syntax_tokens(tokens: &mut [SyntaxExpectedToken]) {
    tokens.sort_by(compare_syntax_expected_tokens);
}

#[requires(true)]
#[ensures(true)]
fn compare_syntax_expected_tokens(
    left: &SyntaxExpectedToken,
    right: &SyntaxExpectedToken,
) -> Ordering {
    syntax_expected_token_sort_category(left)
        .cmp(&syntax_expected_token_sort_category(right))
        .then_with(|| {
            syntax_expected_token_sort_text(left).cmp(syntax_expected_token_sort_text(right))
        })
}

#[requires(true)]
#[ensures(ret <= 4)]
fn syntax_expected_token_sort_category(token: &SyntaxExpectedToken) -> u8 {
    match token.as_data() {
        data!(SyntaxExpectedToken::WordCategory(_)) => 0,
        data!(SyntaxExpectedToken::Selmaho(_)) => 1,
        data!(SyntaxExpectedToken::Cmavo(_)) => 2,
        data!(SyntaxExpectedToken::EndOfInput) => 3,
        data!(SyntaxExpectedToken::Named(_)) => 4,
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn syntax_expected_token_sort_text(token: &SyntaxExpectedToken) -> &str {
    match token.as_data() {
        data!(SyntaxExpectedToken::Cmavo(cmavo)) => cmavo.canonical_text(),
        data!(SyntaxExpectedToken::Selmaho(selmaho)) => selmaho.name(),
        data!(SyntaxExpectedToken::WordCategory(category)) => category.display_name(),
        data!(SyntaxExpectedToken::EndOfInput) => "end of input",
        data!(SyntaxExpectedToken::Named(name)) => name,
    }
}

#[requires(!construct.is_empty())]
#[requires(!tokens.is_empty())]
#[ensures(ret -> tokens.len() == 1)]
fn token_list_redundantly_names_construct(construct: &str, tokens: &[SyntaxExpectedToken]) -> bool {
    construct == "end of input"
        && matches!(
            tokens,
            [token] if matches!(token.as_data(), data!(SyntaxExpectedToken::EndOfInput))
        )
}

#[requires(!tokens.is_empty())]
#[ensures(true)]
fn push_token_list(segments: &mut Vec<DiagnosticTextSegment>, tokens: &[SyntaxExpectedToken]) {
    for (index, token) in tokens.iter().enumerate() {
        if index > 0 {
            push_prose_list_separator_segment(segments, index, tokens.len());
        }
        segments.push(DiagnosticTextSegment::new(
            token.role(),
            token.summary_text(),
        ));
    }
}

#[requires(!constructs.is_empty())]
#[ensures(true)]
fn push_construct_list(segments: &mut Vec<DiagnosticTextSegment>, constructs: &[String]) {
    for (index, construct) in constructs.iter().enumerate() {
        if index > 0 {
            push_prose_list_separator_segment(segments, index, constructs.len());
        }
        segments.push(construct_segment(construct));
    }
}

#[requires(index > 0)]
#[requires(index < len)]
#[ensures(true)]
fn push_prose_list_separator_segment(
    segments: &mut Vec<DiagnosticTextSegment>,
    index: usize,
    len: usize,
) {
    if index + 1 == len {
        if len > 2 {
            segments.push(punctuation_segment(", or "));
        } else {
            segments.push(punctuation_segment(" or "));
        }
    } else {
        segments.push(punctuation_segment(", "));
    }
}

#[requires(!text.is_empty())]
#[ensures(ret.text == text)]
fn plain_segment(text: &str) -> DiagnosticTextSegment {
    DiagnosticTextSegment::new(DiagnosticTextRole::Plain, text.to_owned())
}

#[requires(!text.is_empty())]
#[ensures(ret.text == text)]
fn punctuation_segment(text: &str) -> DiagnosticTextSegment {
    DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, text.to_owned())
}

#[requires(!text.is_empty())]
#[ensures(ret.text == text)]
fn keyword_segment(text: &str) -> DiagnosticTextSegment {
    DiagnosticTextSegment::new(DiagnosticTextRole::Keyword, text.to_owned())
}

#[requires(!text.is_empty())]
#[ensures(ret.text == text)]
fn construct_segment(text: &str) -> DiagnosticTextSegment {
    DiagnosticTextSegment::new(DiagnosticTextRole::Construct, text.to_owned())
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().map_or(true, |parse_tree| {
    text_syntax_leaf_spans_match_words(words, parse_tree)
}))]
pub fn parse_text(words: &[WordLike], options: &ParseOptions) -> Result<TextSyntax, SyntaxError> {
    grammar::parse_generated_model_syntax_tree_with_source(words, None, options)
        .map(|parse_tree| *parse_tree)
}

/// A continuation query stopped before it reached the requested cut.
#[invariant(::InvalidPreparedTokenOrder(_) => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuationError {
    InvalidPreparedTokenOrder(PreparedTokenOrderError),
    TimedOut,
    RecoveryLimit,
    /// The cancellation flag stopped the query. This is not a recovery limit.
    Interrupted,
}

/// Return complete expectations, including an empty list when no continuation exists.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|items| items.iter().all(|item| !item.tokens.is_empty())) || ret.is_err())]
#[ensures(ret.as_ref().map_or(true, |items| items.iter().enumerate().all(|(index, item)| items.iter().skip(index + 1).all(|other| item.reason != other.reason))))]
pub fn expected_continuations(
    words: &[WordLike],
    options: &ParseOptions,
) -> Result<Vec<SyntaxExpectation>, ContinuationError> {
    grammar::expected_continuations(words, options, None)
        .map(|items| merge_expectations_by_reason(&items))
}

/// Return complete expectations or the reason that the query stopped.
/// A zero limit deterministically reports a timeout before parsing starts.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|items| items.iter().all(|item| !item.tokens.is_empty())) || ret.is_err())]
#[ensures(ret.as_ref().map_or(true, |items| items.iter().enumerate().all(|(index, item)| items.iter().skip(index + 1).all(|other| item.reason != other.reason))))]
pub fn expected_continuations_with_time_limit(
    words: &[WordLike],
    options: &ParseOptions,
    time_limit: Duration,
) -> Result<Vec<SyntaxExpectation>, ContinuationError> {
    grammar::expected_continuations(words, options, Some(time_limit))
        .map(|items| merge_expectations_by_reason(&items))
}

#[invariant(warnings.iter().all(|warning| !warning.anchor.source_spans().is_empty()))]
#[expensive_invariant(text_syntax_tokens_have_ordered_source_attribution(&parse_tree))]
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct SyntaxParse {
    pub parse_tree: Box<TextSyntax>,
    #[serde(default)]
    pub warnings: Vec<SyntaxWarning>,
}

#[invariant(!anchor.source_spans().is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxWarning {
    pub kind: ExperimentalConstruct,
    pub anchor_index: usize,
    pub anchor: Token,
}

impl Hash for SyntaxWarning {
    // Word equality ignores dialect origins, so only the current spans join the hash.
    #[requires(true)]
    #[ensures(true)]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.kind.hash(state);
        self.anchor_index.hash(state);
        self.anchor
            .as_indicators()
            .visit_source_attributions(&mut |span, _| span.hash(state));
    }
}

impl SyntaxWarning {
    #[requires(true)]
    #[ensures(true)]
    pub fn experimental_construct(
        construct: ExperimentalConstruct,
        anchor_index: usize,
        anchor: Token,
    ) -> Self {
        new!(SyntaxWarning {
            kind: construct,
            anchor_index: anchor_index,
            anchor: anchor,
        })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn message(&self) -> &'static str {
        self.kind.message()
    }

    #[requires(true)]
    #[ensures(!ret.code.is_empty())]
    pub fn to_indexed_diagnostic(
        &self,
        source_id: Option<SourceId>,
        source: &IndexedSource<'_>,
    ) -> Diagnostic {
        let (byte_start, byte_end) = warning_byte_selection(self);
        let span = source
            .span_from_bytes(source_id, ByteOffset(byte_start), ByteOffset(byte_end))
            .expect("syntax warnings store offsets derived from the same source text");
        let message = warning_message(self);
        Diagnostic::new(
            DiagnosticSeverity::Warning,
            DiagnosticPhase::Syntax,
            self.kind.code().to_owned(),
            format!("experimental syntax: {message}"),
            vec![DiagnosticLabel::new(span, message, true)],
            Vec::new(),
            Some(self.anchor_index),
        )
    }
}

#[requires(true)]
#[ensures(ret.0 <= ret.1)]
fn warning_byte_selection(warning: &SyntaxWarning) -> (usize, usize) {
    warning_anchor_extremes(&warning.anchor, |span| span.byte_start)
        .map_or((0, 0), |(first, last)| (first.byte_start, last.byte_end))
}

#[invariant(!source_label.is_empty())]
#[invariant(!message.is_empty())]
#[invariant(*line > 0)]
#[invariant(*column > 0)]
#[invariant(!context.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxWarningDisplay {
    pub source_label: String,
    pub kind: ExperimentalConstruct,
    pub message: String,
    pub line: usize,
    pub column: usize,
    pub selection_start: usize,
    pub selection_length: usize,
    pub experimental_cmavo: Option<String>,
    pub context: String,
}

#[requires(!source_label.is_empty())]
#[ensures(ret.as_ref().map_or(true, |display| !display.source_label.is_empty()))]
pub fn syntax_warning_display(
    source_label: &str,
    source: &str,
    words: &[Token],
    warning: &SyntaxWarning,
) -> Result<SyntaxWarningDisplay, PreparedTokenOrderError> {
    grammar::validate_prepared_token_order(words)?;
    let (selection_start, selection_length) = warning_selection(warning);
    let location = IndexedSource::borrowed(source).lf_location(ScalarOffset(selection_start));
    let experimental_cmavo = experimental_cmavo_text(warning);
    let message = warning_message(warning);
    Ok(new!(SyntaxWarningDisplay {
        source_label: source_label.to_owned(),
        kind: warning.kind,
        message: message,
        line: location.line,
        column: location.column,
        selection_start: selection_start,
        selection_length: selection_length,
        experimental_cmavo: experimental_cmavo,
        context: warning_context(words, warning.anchor_index),
    }))
}

#[requires(true)]
#[ensures(true)]
fn warning_selection(warning: &SyntaxWarning) -> (usize, usize) {
    warning_anchor_extremes(&warning.anchor, |span| span.char_start).map_or(
        (0, 0),
        |(first, last)| {
            (
                first.char_start,
                last.char_end.saturating_sub(first.char_start),
            )
        },
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|(first, last)| start(first) <= start(last)))]
fn warning_anchor_extremes(
    anchor: &Token,
    start: impl Fn(&SourceSpan) -> usize,
) -> Option<(&SourceSpan, &SourceSpan)> {
    let mut first = None;
    let mut last = None;
    anchor
        .as_indicators()
        .visit_source_attributions(&mut |span, _| {
            let offset = start(span);
            // A stable sort keeps the first minimum and the last maximum.
            if first.is_none_or(|old| offset < start(old)) {
                first = Some(span);
            }
            if last.is_none_or(|old| offset >= start(old)) {
                last = Some(span);
            }
        });
    first.zip(last)
}

#[requires(true)]
#[ensures(true)]
fn experimental_cmavo_text(warning: &SyntaxWarning) -> Option<String> {
    if warning.kind == ExperimentalConstruct::ExperimentalCmavo {
        return warning
            .anchor
            .core_word()
            .bare_word()
            .map(jbotci_morphology::Word::canonical_phonemes)
            .filter(|text| !text.trim().is_empty());
    }
    None
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn warning_message(warning: &SyntaxWarning) -> String {
    experimental_cmavo_text(warning).map_or_else(
        || warning.message().to_owned(),
        |cmavo| format!("{}: {cmavo}", warning.message()),
    )
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn warning_context(words: &[Token], index: usize) -> String {
    let before_all = words.get(..index).unwrap_or(words);
    let before_count = before_all.len().min(3);
    let before = &before_all[before_all.len().saturating_sub(before_count)..];
    let after = if index + 1 < words.len() {
        &words[index + 1..words.len().min(index + 4)]
    } else {
        &[]
    };
    let mut parts = Vec::new();
    parts.extend(before.iter().map(warning_word_text));
    let current = words.get(index).map_or_else(
        || "👉<EOF>".to_owned(),
        |word| format!("👉{}", warning_word_text(word)),
    );
    parts.push(current);
    parts.extend(after.iter().map(warning_word_text));
    let prefix = if index > 3 { "… " } else { "" };
    let suffix = if words.len().saturating_sub(index + 1) > 3 {
        " …"
    } else {
        ""
    };
    format!("{prefix}@ {index}: {}{suffix}", parts.join(" "))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn warning_word_text(word: &Token) -> String {
    format!("{word}")
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().map_or(true, |parse| {
    syntax_parse_leaf_spans_match_words(words, parse)
}))]
#[expensive_ensures(ret.as_ref().map_or(true, |parse| {
    generated_model_recovered_round_trip_matches_valid(&parse.parse_tree)
}))]
pub fn parse_syntax_tree(words: &[WordLike]) -> Result<SyntaxParse, SyntaxError> {
    parse_syntax_tree_with_options(words, &ParseOptions::default())
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().map_or(true, |parse| {
    syntax_parse_leaf_spans_match_words(words, parse)
}))]
#[expensive_ensures(ret.as_ref().map_or(true, |parse| {
    generated_model_recovered_round_trip_matches_valid(&parse.parse_tree)
}))]
pub fn parse_syntax_tree_with_options(
    words: &[WordLike],
    options: &ParseOptions,
) -> Result<SyntaxParse, SyntaxError> {
    parse_syntax_tree_with_source_and_options_attempt_inner(words, None, options).result
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().map_or(true, |parse| {
    syntax_parse_leaf_spans_match_words(words, parse)
}))]
#[expensive_ensures(ret.as_ref().map_or(true, |parse| {
    generated_model_recovered_round_trip_matches_valid(&parse.parse_tree)
}))]
pub fn parse_syntax_tree_with_source_and_options(
    words: &[WordLike],
    source: &str,
    options: &ParseOptions,
) -> Result<SyntaxParse, SyntaxError> {
    parse_syntax_tree_with_source_and_options_attempt_inner(words, Some(source), options).result
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.result.as_ref().map_or(true, |parse| {
    syntax_parse_leaf_spans_match_words(words, parse)
}))]
fn parse_syntax_tree_with_source_and_options_attempt_inner(
    words: &[WordLike],
    source: Option<&str>,
    options: &ParseOptions,
) -> SyntaxParseAttempt {
    grammar::parse_generated_model_syntax_tree_with_source_attempt(words, source, options)
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(match &ret {
    Ok(recovered) => {
        recovered.errors.is_empty() == recovered_syntax_tree_has_no_error_slots(&recovered.parse_tree)
            && recovered_syntax_parse_conserves_word_spans(words, recovered)
    }
    Err(error) => matches!(error, SyntaxError::Interrupted | SyntaxError::InvalidPreparedTokenOrder(_)),
})]
pub fn parse_syntax_tree_recovered_with_source_and_options(
    words: &[WordLike],
    source: &str,
    options: &ParseOptions,
) -> Result<RecoveredSyntaxParse, SyntaxError> {
    parse_syntax_tree_recovered_with_source_and_options_attempt(words, source, options).result
}

/// Parse a recovered tree and retain one attempt report.
///
/// The report follows [`SyntaxRecoveryParseAttempt`] selection rules. It does
/// not describe the whole recovery search, and it is not necessarily the last trial.
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(match &ret.result {
    Ok(recovered) => {
        recovered.errors.is_empty() == recovered_syntax_tree_has_no_error_slots(&recovered.parse_tree)
            && recovered_syntax_parse_conserves_word_spans(words, recovered)
    }
    Err(error) => matches!(error, SyntaxError::Interrupted | SyntaxError::InvalidPreparedTokenOrder(_)),
})]
pub fn parse_syntax_tree_recovered_with_source_and_options_attempt(
    words: &[WordLike],
    source: &str,
    options: &ParseOptions,
) -> RecoveredSyntaxParseAttempt {
    grammar::parse_recovered_generated_model_syntax_tree_with_source_attempt(
        words,
        Some(&IndexedSource::borrowed(source)),
        options,
    )
}

/// Parse one grammar entry strictly, then recover if needed.
///
/// The report follows the selection rules of [`SyntaxRecoveryParseAttempt`].
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(syntax_recovery_parse_conserves_word_spans(words, &ret.result))]
pub fn parse_syntax_entry_with_recovery_indexed(
    entry: SyntaxParseEntry,
    words: &[WordLike],
    source: &IndexedSource<'_>,
    options: &ParseOptions,
) -> SyntaxRecoveryParseAttempt {
    grammar::parse_generated_model_syntax_tree_with_recovery_attempt(
        entry,
        words,
        Some(source),
        options,
    )
}

/// Parse `words` strictly from the grammar rule `entry`, as
/// The strict text parser records the same information.
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.result.as_ref().map_or(true, |parse| {
    syntax_parse_leaf_spans_match_words(words, parse)
}))]
pub fn parse_syntax_entry_with_source_and_options_attempt(
    entry: SyntaxParseEntry,
    words: &[WordLike],
    options: &ParseOptions,
) -> SyntaxParseAttempt {
    grammar::parse_generated_model_syntax_entry_attempt(entry, words, options)
}

/// Parse prepared tokens against an indexed document and retain one attempt report.
///
/// This preserves attached BAhE and indicators when recovery reparses a skipped run.
#[requires(true)]
#[ensures(true)]
pub fn parse_syntax_tokens_with_recovery_indexed(
    tokens: &[Token],
    source: &IndexedSource<'_>,
    options: &ParseOptions,
) -> SyntaxRecoveryParseAttempt {
    grammar::parse_generated_model_syntax_tokens_with_recovery_attempt(
        tokens.to_vec(),
        Some(source),
        options,
    )
}

#[doc(hidden)]
#[requires(true)]
#[ensures(true)]
pub fn parse_syntax_tree_generated_model_with_source_and_options(
    words: &[WordLike],
    source: &str,
    options: &ParseOptions,
) -> Result<Box<generated_model::TextSyntax>, SyntaxError> {
    grammar::parse_generated_model_syntax_tree_with_source(words, Some(source), options)
}

#[cfg(all(test, not(target_arch = "wasm32")))]
#[path = "../../../tests/support/test_child_deadline.rs"]
mod test_child_deadline;

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    #[allow(unused_imports)]
    use bityzba::{data, ensures, expensive_requires, new, requires};
    use jbotci_morphology::{Cmavo, WordLikeData};

    use super::*;

    #[requires(true)]
    #[ensures(true)]
    fn formal_tokens(source: &str) -> Vec<Token> {
        let words = jbotci_morphology::segment_words_with_modifiers(source)
            .expect("formal-boundary fixture has valid morphology");
        syntax_tokens(&words).expect("formal-boundary fixture has ordered source spans")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn formal_text_partition_ignores_quoted_boundaries_and_tracks_nesting() {
        let tokens = formal_tokens(concat!(
            "mi klama ni'o ",
            "mi cusku lu do cadzu i do klama ni'o do tavla li'u ni'o ",
            "do cadzu",
        ));
        let paragraphs = partition_syntax_text_units(&tokens, SyntaxTextUnitGranularity::Paragraph)
            .expect("ordered tokens");
        assert_eq!(paragraphs.len(), 3);

        let structure = syntax_text_structure(&tokens).expect("ordered tokens");
        assert_eq!(
            structure
                .iter()
                .filter(|event| matches!(
                    event.as_data(),
                    data!(SyntaxTextStructureEvent::Boundary {
                        kind: SyntaxTextBoundaryKind::Niho,
                        depth: 0,
                    })
                ))
                .count(),
            2,
        );
        assert!(structure.iter().any(|event| matches!(
            event.as_data(),
            data!(SyntaxTextStructureEvent::Boundary { depth: 1, .. })
        )));

        let quoted_i = formal_tokens("mi klama zo i do cadzu ni'o do tavla");
        assert_eq!(
            partition_syntax_text_units(&quoted_i, SyntaxTextUnitGranularity::Statement)
                .expect("ordered tokens")
                .len(),
            2,
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn to_and_toi_pairs_keep_inner_boundaries_and_reject_other_lu_members() {
        for (opener, closer, opener_cmavo, closer_cmavo) in [
            ("to", "toi", Cmavo::To, Cmavo::Toi),
            ("to'i", "toi", Cmavo::Tohi, Cmavo::Toi),
            ("lu", "li'u", Cmavo::Lu, Cmavo::Lihu),
            ("tu'e", "tu'u", Cmavo::Tuhe, Cmavo::Tuhu),
        ] {
            let tokens = formal_tokens(&format!("mi {opener} do .i mi ni'o do {closer} .i do"));
            let paragraphs =
                partition_syntax_text_units(&tokens, SyntaxTextUnitGranularity::Paragraph)
                    .expect("ordered tokens");
            assert_eq!(
                paragraphs
                    .iter()
                    .map(|unit| (unit.token_start, unit.token_end))
                    .collect::<Vec<_>>(),
                vec![(0, 10)],
                "{opener}"
            );
            let statements =
                partition_syntax_text_units(&tokens, SyntaxTextUnitGranularity::Statement)
                    .expect("ordered tokens");
            assert_eq!(
                statements
                    .iter()
                    .map(|unit| (unit.token_start, unit.token_end))
                    .collect::<Vec<_>>(),
                vec![(0, 8), (8, 10)],
                "{opener}"
            );
            let events = syntax_text_structure(&tokens).expect("ordered tokens");
            assert_eq!(
                structure_marks(&events),
                vec![
                    new!(StructureMark::Open {
                        opener: opener_cmavo,
                        depth: 0,
                    }),
                    new!(StructureMark::Boundary {
                        kind: SyntaxTextBoundaryKind::I,
                        depth: 1,
                    }),
                    new!(StructureMark::Boundary {
                        kind: SyntaxTextBoundaryKind::Niho,
                        depth: 1,
                    }),
                    new!(StructureMark::Close {
                        closer: closer_cmavo,
                        depth: 0,
                        matched: true,
                    }),
                    new!(StructureMark::Boundary {
                        kind: SyntaxTextBoundaryKind::I,
                        depth: 0,
                    }),
                ],
                "{opener}"
            );
        }

        let nested = formal_tokens("to to'i mi .i do ni'o mi toi toi");
        assert_eq!(
            structure_marks(&syntax_text_structure(&nested).expect("ordered tokens")),
            vec![
                new!(StructureMark::Open {
                    opener: Cmavo::To,
                    depth: 0,
                }),
                new!(StructureMark::Open {
                    opener: Cmavo::Tohi,
                    depth: 1,
                }),
                new!(StructureMark::Boundary {
                    kind: SyntaxTextBoundaryKind::I,
                    depth: 2,
                }),
                new!(StructureMark::Boundary {
                    kind: SyntaxTextBoundaryKind::Niho,
                    depth: 2,
                }),
                new!(StructureMark::Close {
                    closer: Cmavo::Toi,
                    depth: 1,
                    matched: true,
                }),
                new!(StructureMark::Close {
                    closer: Cmavo::Toi,
                    depth: 0,
                    matched: true,
                }),
            ]
        );

        let quoted = formal_tokens("zo to'i ni'o do");
        assert_eq!(
            structure_marks(&syntax_text_structure(&quoted).expect("ordered tokens")),
            vec![new!(StructureMark::Boundary {
                kind: SyntaxTextBoundaryKind::Niho,
                depth: 0,
            })]
        );
        assert_eq!(syntax_text_closer_for_opener(Cmavo::Lahau), None);
        assert_eq!(syntax_text_closer_for_opener(Cmavo::Tuhai), None);
    }

    #[invariant(::Open { opener, .. } => {
        super::grammar::syntax_text_closer_for_opener(*opener).is_some()
    })]
    #[invariant(::Close { closer, .. } => super::grammar::is_syntax_text_closer(*closer))]
    #[invariant(::Boundary { kind, .. } => matches!(
        *kind,
        SyntaxTextBoundaryKind::I | SyntaxTextBoundaryKind::Niho
    ))]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum StructureMark {
        Open {
            opener: Cmavo,
            depth: usize,
        },
        Close {
            closer: Cmavo,
            depth: usize,
            matched: bool,
        },
        Boundary {
            kind: SyntaxTextBoundaryKind,
            depth: usize,
        },
    }

    #[requires(true)]
    #[ensures(ret.len() == events.len())]
    fn structure_marks(events: &[SyntaxTextStructureEvent]) -> Vec<StructureMark> {
        events
            .iter()
            .map(|event| match event.as_data() {
                data!(SyntaxTextStructureEvent::ContainerOpen { opener, depth }) => {
                    new!(StructureMark::Open {
                        opener: *opener,
                        depth: *depth,
                    })
                }
                data!(SyntaxTextStructureEvent::ContainerClose {
                    closer,
                    depth,
                    matched,
                }) => new!(StructureMark::Close {
                    closer: *closer,
                    depth: *depth,
                    matched: *matched,
                }),
                data!(SyntaxTextStructureEvent::Boundary { kind, depth }) => {
                    new!(StructureMark::Boundary {
                        kind: *kind,
                        depth: *depth,
                    })
                }
            })
            .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn caller_built_token_streams_reject_decreasing_full_span_starts() {
        let source = "mi viska lo ku lo ku";
        let mut words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let mut tokens = syntax_tokens(&words).expect("ordered source spans");
        words[2..].rotate_left(2);
        tokens[2..].rotate_left(2);
        let options = ParseOptions::default()
            .with_cancellation(&CancellationToken::trip_after_checks(1_000_000));
        let expected = new!(PreparedTokenOrderError {
            token_index: 4,
            previous_byte_end: 20,
            byte_start: 9,
        });

        assert_eq!(syntax_tokens(&words).unwrap_err(), expected);
        assert_eq!(
            generated_model::parse_text(&tokens, &options).unwrap_err(),
            SyntaxError::InvalidPreparedTokenOrder(expected),
        );
        assert!(matches!(
            parse_syntax_tokens_with_recovery_indexed(&tokens, &jbotci_source::IndexedSource::borrowed(source), &options).result.into_data(),
            data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }) if error == expected,
        ));
        assert_eq!(
            expected_continuations(&words, &options),
            Err(ContinuationError::InvalidPreparedTokenOrder(expected)),
        );
        assert_eq!(
            partition_syntax_text_units(&tokens, SyntaxTextUnitGranularity::Paragraph),
            Err(expected),
        );
        assert_eq!(syntax_text_structure(&tokens), Err(expected));
        let warning = SyntaxWarning::experimental_construct(
            ExperimentalConstruct::ExperimentalEmptyPrenex,
            0,
            tokens[0].clone(),
        );
        assert_eq!(
            syntax_warning_display("input", source, &tokens, &warning).unwrap_err(),
            expected,
        );
    }

    #[expensive_requires(jbotci_morphology::segment_words_with_modifiers(source).is_ok())]
    #[ensures(ret.iter().all(|expectation| !expectation.tokens.is_empty()))]
    fn expected_continuations_for(source: &str) -> Vec<SyntaxExpectation> {
        let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
        expected_continuations(&words, &ParseOptions::default()).expect("complete grammar query")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_text_is_valid_syntax_with_vacuously_ordered_attribution() {
        let parse = parse_syntax_tree(&[]).expect("empty text is valid syntax");

        assert!(text_syntax_tokens_have_ordered_source_attribution(
            &parse.parse_tree,
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_expectation_merging_is_an_identity() {
        assert!(merge_expectations_by_reason(&[]).is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn time_limited_expectation_wrapper_distinguishes_timeout_and_recovery_limit() {
        let words = jbotci_morphology::segment_words_with_modifiers("mi klama")
            .expect("fixture has valid morphology");
        assert_eq!(
            expected_continuations_with_time_limit(
                &words,
                &ParseOptions::default(),
                Duration::ZERO
            ),
            Err(ContinuationError::TimedOut),
        );
        let recovered_words =
            jbotci_morphology::segment_words_with_modifiers("mi ku .i do klama le zarci")
                .expect("recovery fixture has valid morphology");
        assert_eq!(
            expected_continuations(
                &recovered_words,
                &ParseOptions::default().with_max_recovery_errors(1)
            ),
            Err(ContinuationError::RecoveryLimit),
        );
    }

    #[requires(true)]
    #[ensures(ret == expectations.iter().any(|expectation| expectation.tokens.contains(token)))]
    fn contains_expected_token(
        expectations: &[SyntaxExpectation],
        token: &SyntaxExpectedToken,
    ) -> bool {
        expectations
            .iter()
            .any(|expectation| expectation.tokens.contains(token))
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn empty_input_expects_text_starts_but_not_vau() {
        let expectations = expected_continuations_for("");

        assert!(contains_expected_token(
            &expectations,
            &new!(SyntaxExpectedToken::Cmavo(Cmavo::Nai)),
        ));
        assert!(contains_expected_token(
            &expectations,
            &new!(SyntaxExpectedToken::WordCategory(
                SyntaxWordCategory::Cmevla,
            )),
        ));
        assert!(contains_expected_token(
            &expectations,
            &new!(SyntaxExpectedToken::Selmaho(Selmaho::Ui)),
        ));
        assert!(contains_expected_token(
            &expectations,
            &new!(SyntaxExpectedToken::WordCategory(
                SyntaxWordCategory::SelbriWord,
            )),
        ));
        assert!(!contains_expected_token(
            &expectations,
            &new!(SyntaxExpectedToken::Cmavo(Cmavo::Vau)),
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn incomplete_description_expects_selbri_content_but_not_statement_start() {
        let expectations = expected_continuations_for("mi klama le");

        assert!(contains_expected_token(
            &expectations,
            &new!(SyntaxExpectedToken::WordCategory(
                SyntaxWordCategory::SelbriWord,
            )),
        ));
        assert!(!contains_expected_token(
            &expectations,
            &new!(SyntaxExpectedToken::Cmavo(Cmavo::I)),
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn continuation_query_over_cmevla_seed_words_returns_expectations() {
        // Regression for #1089: completion's Continue interpretation queries
        // continuations over the recovered segmentation, which keeps the
        // Cmevla seed as a word. Recovery over the resulting failure must
        // see the strict parse's exact-site checkpoints.
        let [unaccented, accented] = ["mi klama le bar", "mí klama le bar"].map(|source| {
            let segmentation = jbotci_morphology::segment_words_with_modifiers_recovered(source);
            let words = segmentation.into_data().words;
            let expectations = expected_continuations(&words, &grammar::issue_1180_test_options())
                .expect("complete grammar query");
            for token in [
                new!(SyntaxExpectedToken::WordCategory(
                    SyntaxWordCategory::ProSumti
                )),
                new!(SyntaxExpectedToken::Cmavo(Cmavo::Vau)),
                new!(SyntaxExpectedToken::Cmavo(Cmavo::I)),
            ] {
                assert!(
                    contains_expected_token(&expectations, &token),
                    "{source}: {token:?}"
                );
            }
            expectations
        });
        assert_eq!(unaccented, accented);
    }

    #[requires(true)]
    #[ensures(true)]
    fn traced_event_stream(trace: &TraceReport) -> String {
        trace
            .events
            .iter()
            .map(|event| {
                let line = format!(
                    "{:?} {} {} {} {}",
                    event.kind, event.depth, event.byte_start, event.byte_end, event.label
                );
                match &event.replay {
                    Some(replay) => format!("{} {}", line, replay.outcome.name()),
                    None => line,
                }
            })
            .collect::<Vec<_>>()
            .join("\n")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn traced_parses_match_untraced_trees() {
        // Regression for #1089 round 5: tracing must not change parse
        // results. It used to mark every memo frame with the
        // recovery-directive sensitivity reason, and a traced strict parse
        // then panicked where trial-only memo code read that reason.
        // Round 6: the complete trace event streams are also pinned against
        // expectations recorded from main, so a traced parse must produce
        // main's exact memo store and replay behavior, not only its tree.
        let traced_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Top,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        for source in ["mi klama", "gleki ku klama zei klama"] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
            let untraced = parse_syntax_tree_recovered_with_source_and_options(
                &words,
                source,
                &ParseOptions::default(),
            )
            .expect("untraced recovered parse");
            let traced = parse_syntax_tree_recovered_with_source_and_options(
                &words,
                source,
                &traced_options,
            )
            .expect("traced recovered parse");
            assert_eq!(traced.errors.len(), untraced.errors.len(), "{source}");
            assert_eq!(
                format!("{:?}", traced.parse_tree),
                format!("{:?}", untraced.parse_tree),
                "{source}",
            );
        }
        let words =
            jbotci_morphology::segment_words_with_modifiers("mi klama").expect("valid words");
        let strict = parse_syntax_tree_with_source_and_options(&words, "mi klama", &traced_options)
            .expect("traced strict parse");
        let untraced_strict =
            parse_syntax_tree_with_source_and_options(&words, "mi klama", &ParseOptions::default())
                .expect("untraced strict parse");
        assert_eq!(
            format!("{:?}", strict.parse_tree),
            format!("{:?}", untraced_strict.parse_tree),
        );

        // The complete event streams: a traced parse must store and replay
        // memo entries exactly as recorded, and every replay is marked with
        // a `ConstructReplayed` event (#1168).
        let strict_attempt = parse_syntax_tree_with_source_and_options_attempt_inner(
            &words,
            Some("mi klama"),
            &traced_options,
        );
        assert!(strict_attempt.result.is_ok());
        let strict_stream = traced_event_stream(
            strict_attempt
                .trace
                .as_ref()
                .expect("the traced strict parse reports its events"),
        );
        let recovered_words =
            jbotci_morphology::segment_words_with_modifiers("gleki ku klama zei klama")
                .expect("valid words");
        let recovered_attempt = parse_syntax_tree_recovered_with_source_and_options_attempt(
            &recovered_words,
            "gleki ku klama zei klama",
            &traced_options,
        );
        let recovered_stream = traced_event_stream(
            recovered_attempt
                .trace
                .as_ref()
                .expect("the traced recovered parse reports its events"),
        );
        let snapshot = format!(
            "== strict mi klama ==\n{strict_stream}\n== recovered gleki ku klama zei klama ==\n{recovered_stream}\n"
        );
        let snapshot_path = std::path::Path::new(concat!(
            env!("CARGO_MANIFEST_DIR"),
            "/tests/traced-events.snapshot.txt"
        ));
        if std::env::var_os("JBOTCI_UPDATE_TRACED_EVENTS_SNAPSHOT").is_some() {
            std::fs::write(snapshot_path, &snapshot).expect("snapshot can be updated");
        }
        let expected =
            std::fs::read_to_string(snapshot_path).expect("checked-in traced events snapshot");
        assert_eq!(snapshot, expected);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn traced_recovery_of_connective_inputs_finishes() {
        // Regression for #1089 round 6. A wrong sensitivity split reclassified
        // trial memo entries, and these connective inputs did not finish.
        // The budget panics inside that walk.
        // The heaviest input recorded 27 trials, 43,040 recovery stores, and
        // 49,952 syntax stores.
        // The store caps are 3 times those counts.
        // The wrong split stores many times more than that.
        // The trial cap is 2 times the heaviest count, which is 54.
        // That split does not add trials.
        // One extra trial fails a correct recovery that adds a trial.
        let traced_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Top,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        for source in [
            "ba ko'a .a ca ko'e .e bo vi ko'i broda",
            "pu ko'a .e bo ba ko'e broda",
            "pu ko'a .e bo ba ko'e .a vi ko'i broda",
        ] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
            let connective_budget = ParserWorkBudget {
                trials: Some(54),
                recovery_memo_stores: Some(129_120),
                syntax_memo_stores: Some(149_856),
            };
            let traced_run = grammar::with_parser_work_budget(connective_budget, || {
                parse_syntax_tree_recovered_with_source_and_options(&words, source, &traced_options)
                    .expect("traced recovered parse")
            });
            let ParserWorkRun {
                result: traced,
                work,
            } = traced_run;
            assert!(work.trials > 0, "{source} recorded no recovery trials");
            assert!(
                work.recovery_memo_stores > 0,
                "{source} recorded no recovery memo stores"
            );
            assert!(
                work.syntax_memo_stores > 0,
                "{source} recorded no syntax memo stores"
            );
            // The comparison parse is the same recovery without a trace.
            // It uses the same caps. A regression in that parse stops inside the walk.
            let untraced_run = grammar::with_parser_work_budget(connective_budget, || {
                parse_syntax_tree_recovered_with_source_and_options(
                    &words,
                    source,
                    &ParseOptions::default(),
                )
                .expect("untraced recovered parse")
            });
            let ParserWorkRun {
                result: untraced,
                work: _untraced_work,
            } = untraced_run;
            assert_eq!(traced.errors.len(), untraced.errors.len(), "{source}");
            assert_eq!(
                format!("{:?}", traced.parse_tree),
                format!("{:?}", untraced.parse_tree),
                "{source}",
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn replay_events_of(
        trace: &TraceReport,
    ) -> Vec<(String, String, TraceReplayOutcome, usize, usize)> {
        trace
            .events
            .iter()
            .filter(|event| event.kind == TraceEventKind::ConstructReplayed)
            .map(|event| {
                (
                    event.label.clone(),
                    event
                        .replay
                        .as_ref()
                        .expect("a replayed event carries its replay")
                        .rule
                        .clone(),
                    event
                        .replay
                        .as_ref()
                        .expect("a replayed event carries its replay")
                        .outcome,
                    event.byte_start,
                    event.byte_end,
                )
            })
            .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn traced_memo_replays_are_marked_exactly() {
        // #1168: every `rule_enter` return that does not run the rule body
        // (a memoized success, a memoized failure, or the in-progress guard)
        // must produce exactly one `ConstructReplayed` event with the same
        // rule, span, and outcome, in order. The test-only return counter is
        // the ground truth; a memo-free parse is not, since it does not
        // finish in reasonable time even for one word.
        let traced_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Top,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        let mut in_progress_total = 0usize;
        for source in [
            "mi klama",
            "mi klama klama klama klama le zarci",
            "mi ke ke klama ke'e ke'e le zarci",
            "mi djica nu nu klama kei kei",
            "ga ga mi klama gi gi do bajra",
            "mi klama le broda be be le zarci be'o be'o",
            "mi klama zei klama zei klama le zarci",
            "li pa su'i pa su'i pa du li pa",
            "mi klama le broda .e le broda .e le broda",
        ] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
            grammar::reset_rule_enter_returns();
            let attempt = parse_syntax_tree_with_source_and_options_attempt_inner(
                &words,
                Some(source),
                &traced_options,
            );
            let records = grammar::take_rule_enter_returns();
            assert!(!records.is_empty(), "{source}");
            in_progress_total += records
                .iter()
                .filter(|record| record.outcome == TraceReplayOutcome::InProgress)
                .count();
            let expected: Vec<(String, String, TraceReplayOutcome, usize, usize)> = records
                .iter()
                .map(|record| {
                    (
                        record.label.clone(),
                        record.rule.clone(),
                        record.outcome,
                        record.byte_start,
                        record.byte_end,
                    )
                })
                .collect();
            let trace = attempt
                .trace
                .as_ref()
                .expect("the traced strict parse reports its events");
            let actual = replay_events_of(trace);
            assert_eq!(
                actual.len(),
                expected.len(),
                "{source}: replay event count differs from rule_enter return count"
            );
            for (index, (actual, expected)) in actual.iter().zip(&expected).enumerate() {
                assert_eq!(actual, expected, "{source}: replay event {index}");
            }
            if source == "mi klama" {
                // The hit counts measured in #1168 round 1 by instrumenting
                // the replay branches directly, restricted to returns on the
                // traced state itself: 15 successes and 231 failures. (The
                // round-1 total of 249 failures also counted 18 hits inside
                // isolated warning probes, which run untraced and produce no
                // events in this attempt's trace.)
                let successes = records
                    .iter()
                    .filter(|record| record.outcome == TraceReplayOutcome::Success)
                    .count();
                let failures = records
                    .iter()
                    .filter(|record| record.outcome == TraceReplayOutcome::Failure)
                    .count();
                let in_progress = records
                    .iter()
                    .filter(|record| record.outcome == TraceReplayOutcome::InProgress)
                    .count();
                eprintln!(
                    "mi klama rule_enter returns: {successes} memo successes, \
                     {failures} memo failures, {in_progress} in-progress"
                );
                assert_eq!(successes, 15, "{source}");
                assert_eq!(failures, 231, "{source}");
            }
        }
        // No in-progress returns: entering the same rule at the same
        // location while it is still running needs a zero-consumption cycle
        // in the grammar, and every recursive rule occurrence in the
        // generated grammar is preceded by a consumed terminal, so the
        // recursion guard cannot fire through a public parse. That was
        // confirmed over these inputs, 29 further sentences, two long
        // fixture texts, and recovered parses (all zero). The guard itself
        // is covered directly by the grammar unit tests
        // `syntax_memo_rule_entry_names_enter_recursion_and_stop` and
        // `rule_enter_marks_prepopulated_in_progress_key`, and if a future
        // grammar change makes it reachable, `in_progress_total` becomes
        // positive and this comment must be revisited.
        assert_eq!(in_progress_total, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn suppressed_replay_event_breaks_exactness() {
        // Negative control for `traced_memo_replays_are_marked_exactly`
        // (#1168): the branch counter records a return even when the
        // emitter is told to drop that rule's event, so the exactness
        // comparison must detect the missing events.
        let traced_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Top,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        let words =
            jbotci_morphology::segment_words_with_modifiers("mi klama").expect("valid words");
        grammar::reset_rule_enter_returns();
        grammar::set_replay_event_suppression(Some("sumti_term".to_owned()));
        let attempt = parse_syntax_tree_with_source_and_options_attempt_inner(
            &words,
            Some("mi klama"),
            &traced_options,
        );
        grammar::set_replay_event_suppression(None);
        let records = grammar::take_rule_enter_returns();
        let trace = attempt
            .trace
            .as_ref()
            .expect("the traced strict parse reports its events");
        let actual = replay_events_of(trace);
        let suppressed = records
            .iter()
            .filter(|record| record.rule == "sumti_term")
            .count();
        assert!(suppressed > 0, "mi klama replays sumti_term");
        assert_eq!(actual.len() + suppressed, records.len());
        let remaining: Vec<(String, String, TraceReplayOutcome, usize, usize)> = records
            .iter()
            .filter(|record| record.rule != "sumti_term")
            .map(|record| {
                (
                    record.label.clone(),
                    record.rule.clone(),
                    record.outcome,
                    record.byte_start,
                    record.byte_end,
                )
            })
            .collect();
        assert_eq!(actual, remaining);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn traced_cancelled_parse_marks_no_in_progress_replay() {
        // #1168: a parse stopped by cancellation must not report any rule
        // entry as an in-progress replay; the entry result is `Stopped`,
        // and a stopped entry produces no replay event at all.
        let words =
            jbotci_morphology::segment_words_with_modifiers("mi klama").expect("valid words");
        let traced = |token: &CancellationToken| {
            ParseOptions::default()
                .with_cancellation(token)
                .with_trace_options(TraceOptions::enabled(
                    TraceLevel::Top,
                    None,
                    TracePhase::Syntax,
                    100_000,
                ))
        };
        let (counting, seen) = CancellationToken::counting();
        let finished = parse_syntax_tree_with_source_and_options_attempt_inner(
            &words,
            Some("mi klama"),
            &traced(&counting),
        );
        assert!(finished.result.is_ok());
        let total = seen.load(std::sync::atomic::Ordering::Relaxed);
        assert!(total > 4, "the parse consults the token: {total}");
        let tripped = CancellationToken::trip_after_checks(total / 2);
        grammar::reset_rule_enter_stopped_returns();
        let attempt = parse_syntax_tree_with_source_and_options_attempt_inner(
            &words,
            Some("mi klama"),
            &traced(&tripped),
        );
        let stopped = grammar::take_rule_enter_stopped_returns();
        assert!(
            stopped > 0,
            "the cancelled parse must exercise the Stopped arm in rule_enter"
        );
        assert!(
            matches!(attempt.result, Err(SyntaxError::Interrupted)),
            "the tripped parse stops as interrupted"
        );
        let trace = attempt
            .trace
            .as_ref()
            .expect("the traced stopped parse still reports its events");
        assert!(!trace.events.is_empty(), "events precede the stop");
        assert!(
            !trace.events.iter().any(|event| {
                event.kind == TraceEventKind::ConstructReplayed
                    && event.replay.as_ref().map(|replay| replay.outcome)
                        == Some(TraceReplayOutcome::InProgress)
            }),
            "a stopped entry is not an in-progress replay"
        );
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|&matched| matched > 0) || ret.is_err())]
    fn verify_replay_spans_agree_with_live_exit_spans(
        source: &str,
        events: &[jbotci_diagnostics::TraceEvent],
    ) -> Result<usize, String> {
        // One rule instance, one span: every replay must match a live exit
        // with the same label, start, end, and outcome (#1168). There are
        // no exemptions: a success replay matches a ConstructSuccess, a
        // failure replay matches a ConstructFailure, empty exits included.
        let mut exits: std::collections::HashSet<(TraceReplayOutcome, &str, usize, usize)> =
            std::collections::HashSet::new();
        for event in events {
            let outcome = match event.kind {
                TraceEventKind::ConstructSuccess => Some(TraceReplayOutcome::Success),
                TraceEventKind::ConstructFailure => Some(TraceReplayOutcome::Failure),
                _ => None,
            };
            if let Some(outcome) = outcome {
                exits.insert((
                    outcome,
                    event.label.as_str(),
                    event.byte_start,
                    event.byte_end,
                ));
            }
        }
        let mut matched = 0usize;
        for event in events {
            if event.kind != TraceEventKind::ConstructReplayed {
                continue;
            }
            if event.byte_start > event.byte_end {
                return Err(format!("{source}: inverted replay span {event:?}"));
            }
            let outcome = event
                .replay
                .as_ref()
                .map(|replay| replay.outcome)
                .expect("a replayed event carries its replay");
            if !exits.contains(&(
                outcome,
                event.label.as_str(),
                event.byte_start,
                event.byte_end,
            )) {
                return Err(format!(
                    "{source}: replay of {} at {}..{} ({}) has no matching live exit",
                    event.label,
                    event.byte_start,
                    event.byte_end,
                    outcome.name(),
                ));
            }
            matched += 1;
        }
        if matched == 0 {
            return Err(format!("{source}: no replay matched a live exit"));
        }
        Ok(matched)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn traced_replay_spans_agree_with_live_exit_spans() {
        // #1168: a replayed construct reports the span of its tokens, the
        // same span a live exit reports for the same construct at the same
        // start — including emphasis (`ba'e`) and postposed indicators
        // (`ui`) on the boundary tokens, which token-start offsets dropped.
        let traced_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Top,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        for source in ["mi klama", "ba'e mi klama", "mi klama ui"] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
            let attempt = parse_syntax_tree_with_source_and_options_attempt_inner(
                &words,
                Some(source),
                &traced_options,
            );
            let trace = attempt
                .trace
                .as_ref()
                .expect("the traced strict parse reports its events");
            verify_replay_spans_agree_with_live_exit_spans(source, &trace.events)
                .unwrap_or_else(|err| panic!("{err}"));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wrong_replay_byte_start_fails_live_exit_agreement() {
        // Negative control for `traced_replay_spans_agree_with_live_exit_spans`
        // (#1168): if a non-empty success replay's `byte_start` shifts (for
        // example, dropping a leading `ba'e ` from `0` to `5`), the lookup in
        // `exit_ends` must fail instead of skipping the replay.
        let source = "ba'e mi klama";
        let traced_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Top,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
        let attempt = parse_syntax_tree_with_source_and_options_attempt_inner(
            &words,
            Some(source),
            &traced_options,
        );
        let trace = attempt
            .trace
            .as_ref()
            .expect("the traced strict parse reports its events");
        let mut events = trace.events.clone();
        assert!(
            verify_replay_spans_agree_with_live_exit_spans(source, &events).is_ok(),
            "unmodified trace events pass the agreement check"
        );
        let mut shifted = 0usize;
        for event in &mut events {
            if event.kind == TraceEventKind::ConstructReplayed
                && event.replay.as_ref().map(|replay| replay.outcome)
                    == Some(TraceReplayOutcome::Success)
                && event.byte_start == 0
                && event.byte_end > 5
            {
                *event = event.clone().with_data(data! { byte_start: 5 });
                shifted += 1;
            }
        }
        assert!(
            shifted > 0,
            "{source}: expected at least one non-empty success replay starting at 0"
        );
        let err = verify_replay_spans_agree_with_live_exit_spans(source, &events)
            .expect_err("a wrong replay byte_start must fail the agreement check");
        assert!(
            err.contains("has no matching live exit"),
            "unexpected error: {err}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn too_wide_failure_replay_fails_live_exit_agreement() {
        // Negative control for `traced_replay_spans_agree_with_live_exit_spans`
        // (#1168): widening one failure replay by a token (`klama`, 3..8)
        // must fail the agreement check, because the live failure of that
        // instance stopped at the token it consumed.
        let source = "mi klama";
        let traced_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Top,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
        let attempt = parse_syntax_tree_with_source_and_options_attempt_inner(
            &words,
            Some(source),
            &traced_options,
        );
        let trace = attempt
            .trace
            .as_ref()
            .expect("the traced strict parse reports its events");
        let mut events = trace.events.clone();
        assert!(
            verify_replay_spans_agree_with_live_exit_spans(source, &events).is_ok(),
            "unmodified trace events pass the agreement check"
        );
        let mut widened = 0usize;
        for event in &mut events {
            if event.kind == TraceEventKind::ConstructReplayed
                && event.replay.as_ref().map(|replay| replay.outcome)
                    == Some(TraceReplayOutcome::Failure)
                && event.byte_start == 0
                && event.byte_end == 2
            {
                *event = event.clone().with_data(data! { byte_end: 8 });
                widened += 1;
                break;
            }
        }
        assert_eq!(widened, 1, "{source}: a 0..2 failure replay exists");
        let err = verify_replay_spans_agree_with_live_exit_spans(source, &events)
            .expect_err("a too-wide failure replay must fail the agreement check");
        assert!(
            err.contains("has no matching live exit"),
            "unexpected error: {err}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rule_context_label_starts_at_full_token_span_with_bahe() {
        // #1174: the "while parsing description" context must start at the
        // full span of the rule's first token (`ba'e le`), not at the core
        // word (`le`).
        for source in ["mi viska ba'e le ku", "mi viska ba'e le ui ku"] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
            let error =
                parse_syntax_tree_with_source_and_options(&words, source, &ParseOptions::default())
                    .expect_err("source should have a syntax error");
            let SyntaxError::Parse {
                byte_end, contexts, ..
            } = &error
            else {
                panic!("expected syntax parse error");
            };
            let bahe_start = source.find("ba'e").expect("source has ba'e");
            let description = contexts
                .iter()
                .find(|context| context.construct == "description")
                .unwrap_or_else(|| panic!("{source}: description context missing: {contexts:?}"));
            assert_eq!(
                description.byte_start, bahe_start,
                "{source}: description context must start at the full token span"
            );
            assert_eq!(description.byte_end, *byte_end, "{source}");
            let diagnostic = error.to_diagnostic(None, source);
            let label = diagnostic
                .labels
                .iter()
                .find(|label| label.message == "while parsing description")
                .expect("description diagnostic label");
            assert_eq!(label.span.byte_start, bahe_start, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rule_context_errors_match_with_and_without_bahe() {
        // #1174: comparing the whole error for each text with and without
        // `ba'e`, after mapping every byte at an exact token boundary to
        // its token location, pins the rule-context positions. A byte
        // inside a token keeps its own `inside(k)` value, so a core-word
        // start does not look like the token's full start — on main the
        // emphasized texts report exactly such inside bytes, and this
        // test fails there (round-3 Medium 1). No public input is known
        // where main instead drops to the plain start label: an error at
        // a rule's first token comes from a terminal that rewound to the
        // rule start, so the exit cursor has not advanced and the
        // no-progress plain label is the intended branch there.
        for (plain, emphasized) in [
            ("mi klama .i ku", "mi klama .i ba'e ku"),
            ("mi viska le ku", "mi viska ba'e le ku"),
            ("mi klama le ku", "mi klama ba'e le ku"),
        ] {
            assert_eq!(
                error_mapped_to_token_locations(emphasized),
                error_mapped_to_token_locations(plain),
                "{emphasized:?} must report the same error as {plain:?}"
            );
        }
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn error_mapped_to_token_locations(source: &str) -> String {
        let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
        let error =
            parse_syntax_tree_with_source_and_options(&words, source, &ParseOptions::default())
                .expect_err("source should have a syntax error");
        let SyntaxError::Parse {
            kind,
            byte_start,
            byte_end,
            reason,
            expected,
            expectations,
            contexts,
        } = &error
        else {
            panic!("expected syntax parse error for {source:?}");
        };
        let tokens = grammar::syntax_tokens(&words);
        let spans: Vec<(usize, usize)> = tokens
            .iter()
            .map(|token| {
                let source_spans = token.source_spans();
                (
                    source_spans
                        .iter()
                        .map(|span| span.byte_start)
                        .min()
                        .expect("syntax tokens have source spans"),
                    source_spans
                        .iter()
                        .map(|span| span.byte_end)
                        .max()
                        .expect("syntax tokens have source spans"),
                )
            })
            .collect();
        // Only an exact token boundary maps to a location: a full span
        // start, or the full end of the last token. Any other byte keeps
        // its own value, `inside(k)` for the token that contains it, so
        // a core-word start inside a token cannot pass for its full
        // start (round-3 Medium 1).
        let location = |byte: usize| -> String {
            if let Some(index) = spans.iter().position(|(start, _end)| byte == *start) {
                return index.to_string();
            }
            if byte == spans.last().map(|(_start, end)| *end).unwrap_or(0) {
                return spans.len().to_string();
            }
            match spans
                .iter()
                .position(|(start, end)| *start < byte && byte < *end)
            {
                Some(index) => format!("inside({index})"),
                None => format!("between({byte})"),
            }
        };
        let mapped_contexts: Vec<String> = contexts
            .iter()
            .map(|context| {
                format!(
                    "{}@{}..{}",
                    context.construct,
                    location(context.byte_start),
                    location(context.byte_end)
                )
            })
            .collect();
        format!(
            "kind={kind:?} span={}..{} reason={reason} expected={expected:?} \
             expectations={expectations:?} contexts={mapped_contexts:?}",
            location(*byte_start),
            location(*byte_end)
        )
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn terminal_trace_spans_use_full_token_span() {
        // #1176: a terminal success and a terminal failure on the same token
        // must report the same (full) span, including a leading `ba'e` and a
        // trailing indicator.
        let traced_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Primitives,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        // (source, full span of the emphasized/indicated token)
        for (source, full_start, full_end) in
            [("ba'e mi klama", 0usize, 7usize), ("mi klama ui", 3, 11)]
        {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
            let attempt = parse_syntax_tree_with_source_and_options_attempt_inner(
                &words,
                Some(source),
                &traced_options,
            );
            let trace = attempt
                .trace
                .as_ref()
                .expect("the traced strict parse reports its events");
            let successes: Vec<_> = trace
                .events
                .iter()
                .filter(|event| event.kind == TraceEventKind::TerminalSuccess)
                .collect();
            assert!(
                successes
                    .iter()
                    .any(|event| { event.byte_start == full_start && event.byte_end == full_end }),
                "{source}: no terminal success reports the full token span \
                 {full_start}..{full_end}: {successes:?}"
            );
            // A failure on the same token starts at the same full-token
            // boundary: failures never agreed with the old core-word
            // successes, whose starts were inside the token.
            assert!(
                trace.events.iter().any(|failure| {
                    failure.kind == TraceEventKind::TerminalFailure
                        && failure.byte_start == full_start
                }),
                "{source}: no terminal failure starts at the full token span start {full_start}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bahe_moi_recovers_like_moi_with_bahe_kept() {
        // #1168 (Low 1): `complete_before_boundary` now takes the boundary
        // byte from the token's full span start, so an emphasized boundary
        // token no longer changes recovery: `mi ba'e moi` must recover
        // exactly like `mi moi`, with the `ba'e` kept in the tree.
        let plain = parse_syntax_tree_recovered_with_source_and_options(
            &jbotci_morphology::segment_words_with_modifiers("mi moi").expect("valid words"),
            "mi moi",
            &ParseOptions::default(),
        )
        .expect("recovered parse");
        let emphasized = parse_syntax_tree_recovered_with_source_and_options(
            &jbotci_morphology::segment_words_with_modifiers("mi ba'e moi").expect("valid words"),
            "mi ba'e moi",
            &ParseOptions::default(),
        )
        .expect("recovered parse");
        assert_eq!(emphasized.errors.len(), plain.errors.len());
        let warning_kinds = |parse: &RecoveredSyntaxParse| {
            parse
                .warnings
                .iter()
                .map(|warning| warning.kind)
                .collect::<Vec<_>>()
        };
        assert_eq!(warning_kinds(&emphasized), warning_kinds(&plain));
        assert!(
            !warning_kinds(&plain).is_empty(),
            "the moi recovery produces its experimental warning"
        );
        // Same recovered shape: the same valid tokens in order and the
        // same recovery slots; the emphasis rides on the `moi` token.
        let plain_probe = recovered_syntax_probe("mi moi");
        let emphasized_probe = recovered_syntax_probe("mi ba'e moi");
        assert_eq!(emphasized_probe.missing_count, plain_probe.missing_count);
        assert_eq!(
            emphasized_probe.valid_tokens, plain_probe.valid_tokens,
            "same valid tokens in order"
        );
        // The ordered sequence of recovered items (valid tokens, skipped
        // runs and missing items, in tree order) is the same too, and the
        // start bytes in tree order never decrease — the property the
        // renderers' span sort relies on. A missing item's core-start
        // span on main breaks it (round-3 Medium 1).
        assert_eq!(
            emphasized_probe.ordered_kinds, plain_probe.ordered_kinds,
            "same recovered items in tree order"
        );
        assert!(
            emphasized_probe
                .ordered_starts
                .windows(2)
                .all(|starts| starts[0] <= starts[1]),
            "recovered item starts must not decrease in tree order: {:?}",
            emphasized_probe.ordered_starts
        );
        assert!(
            format!("{:?}", emphasized.parse_tree).contains("Emphasized"),
            "the ba'e is kept in the recovered tree"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn missing_item_spans_use_full_token_boundaries() {
        // Round-2 Medium 2 (#1174): a missing recovery item's zero-width
        // span is the full start of the token it belongs to (including a
        // leading `ba'e`), or the full end of the last token at the end of
        // input (including a trailing indicator) — never a byte inside the
        // token. These pins fail on the core-start offsets of main.
        for (source, missing) in [
            ("lo ba'e ku", vec![(3usize, 3usize)]),
            ("lo ui", vec![(5, 5)]),
            ("mi klama le ui", vec![(14, 14)]),
        ] {
            let probe = recovered_syntax_probe(source);
            assert_eq!(probe.missing_spans, missing, "{source}: missing item spans");
        }
        // The missing item in `lo ba'e ku` also orders before the skipped
        // `ku` token, exactly as in `lo ku`, and the item start bytes in
        // tree order never decrease — the property the renderers' span
        // sort relies on. On main this is `0, 8, 3` (round-3 Medium 1).
        let emphasized = recovered_syntax_probe("lo ba'e ku");
        let plain = recovered_syntax_probe("lo ku");
        assert_eq!(
            emphasized.ordered_kinds, plain.ordered_kinds,
            "same recovered items in tree order"
        );
        assert_eq!(
            emphasized.ordered_kinds,
            vec![
                "token:lo".to_owned(),
                "missing".to_owned(),
                "token:ku".to_owned()
            ],
            "the missing item precedes the skipped ku token"
        );
        assert_eq!(
            emphasized.ordered_starts,
            vec![0, 3, 3],
            "item starts in tree order"
        );
        assert!(
            emphasized
                .ordered_starts
                .windows(2)
                .all(|starts| starts[0] <= starts[1]),
            "recovered item starts must not decrease in tree order: {:?}",
            emphasized.ordered_starts
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn traced_statement_warn_if_probe_records_its_rule_visits() {
        // #1168 (Low 2): a statement-level `warn_if` probe is not isolated;
        // it runs on the live state, so the constructs it visits appear in
        // the trace before it rewinds. Only inline isolated probes are
        // untraced (see `TraceReport` docs).
        let source = "mi panzi be ny ci mei";
        let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
        let dialect = jbotci_dialect::parse_dialect_definition("(+split-number-lerfu)")
            .expect("valid dialect");
        let options = ParseOptions::default()
            .with_dialect_definition(&dialect)
            .with_trace_options(TraceOptions::enabled(
                TraceLevel::Top,
                None,
                TracePhase::Syntax,
                100_000,
            ));
        let attempt =
            parse_syntax_tree_with_source_and_options_attempt_inner(&words, Some(source), &options);
        let trace = attempt
            .trace
            .as_ref()
            .expect("the traced strict parse reports its events");
        assert!(
            trace
                .events
                .iter()
                .any(|event| event.label == "lerfu string continuation"),
            "the warn_if probe's rule visits are recorded"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn traced_parse_of_two_segmentation_slice_has_ordered_spans() {
        // #1168: a word slice built from two segmentations has unordered
        // token spans ([0..2, 3..8, 0..2] here). A replay span computed
        // from token-start offsets could invert and panic on the trace
        // contract; spans read from the tokens are ordered by construction.
        let cancellation = CancellationToken::trip_after_checks(1_000_000);
        let traced_options = ParseOptions::default()
            .with_cancellation(&cancellation)
            .with_trace_options(TraceOptions::enabled(
                TraceLevel::Top,
                None,
                TracePhase::Syntax,
                100_000,
            ));
        let mut words =
            jbotci_morphology::segment_words_with_modifiers("mi klama").expect("valid words");
        words.extend(jbotci_morphology::segment_words_with_modifiers("do").expect("valid words"));
        assert!(matches!(
            parse_syntax_tree_with_options(&words, &traced_options),
            Err(SyntaxError::InvalidPreparedTokenOrder(_)),
        ));
        // Build bare tokens so the replay test can pass the unordered stream
        // directly to the internal parser.
        let tokens = words.into_iter().map(Token::bare).collect::<Vec<_>>();
        let attempt =
            generated_model::parse_entry_attempt(SyntaxParseEntry::Text, &tokens, &traced_options);
        let trace = attempt
            .trace
            .as_ref()
            .expect("the traced strict parse reports its events");
        assert!(
            trace
                .events
                .iter()
                .all(|event| event.byte_start <= event.byte_end),
            "every event span is ordered"
        );
        assert!(
            trace
                .events
                .iter()
                .any(|event| event.kind == TraceEventKind::ConstructReplayed),
            "the slice parse replays at least one memo entry"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn traced_replays_follow_the_trace_filter() {
        // #1168: a replay event passes the same filter gate as any other
        // single trace event. Under a filter, every replay of the filtered
        // construct itself is recorded, in order, exactly as in the
        // unfiltered trace.
        let words =
            jbotci_morphology::segment_words_with_modifiers("mi klama").expect("valid words");
        let unfiltered = parse_syntax_tree_with_source_and_options_attempt_inner(
            &words,
            Some("mi klama"),
            &ParseOptions::default().with_trace_options(TraceOptions::enabled(
                TraceLevel::Top,
                None,
                TracePhase::Syntax,
                100_000,
            )),
        );
        let filtered = parse_syntax_tree_with_source_and_options_attempt_inner(
            &words,
            Some("mi klama"),
            &ParseOptions::default().with_trace_options(TraceOptions::enabled(
                TraceLevel::Top,
                Some(TraceFilter::new("term".to_owned())),
                TracePhase::Syntax,
                100_000,
            )),
        );
        let unfiltered_trace = unfiltered.trace.as_ref().expect("unfiltered trace");
        let filtered_trace = filtered.trace.as_ref().expect("filtered trace");
        let expected: Vec<_> = replay_events_of(unfiltered_trace)
            .into_iter()
            .filter(|(label, ..)| label == "term")
            .collect();
        assert!(!expected.is_empty());
        let actual: Vec<_> = replay_events_of(filtered_trace)
            .into_iter()
            .filter(|(label, ..)| label == "term")
            .collect();
        assert_eq!(actual, expected);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn complete_text_expects_tail_terms_and_following_statements() {
        let expectations = expected_continuations_for("mi klama le zarci");

        assert!(!expectations.is_empty());
        assert!(contains_expected_token(
            &expectations,
            &new!(SyntaxExpectedToken::Selmaho(Selmaho::Fa)),
        ));
        assert!(contains_expected_token(
            &expectations,
            &new!(SyntaxExpectedToken::Cmavo(Cmavo::I)),
        ));
    }

    #[requires(!prefix.is_empty())]
    #[requires(!accepted_word.is_empty())]
    #[ensures(true)]
    fn assert_parser_accepted_word_category_is_offered(
        prefix: &str,
        accepted_word: &str,
        category: SyntaxWordCategory,
    ) {
        let complete_source = format!("{prefix} {accepted_word}");
        let complete_words = jbotci_morphology::segment_words_with_modifiers(&complete_source)
            .expect("the completeness witness has valid morphology");
        parse_syntax_tree(&complete_words).unwrap_or_else(|error| {
            panic!("{complete_source:?} must be a parser-accepted completeness witness: {error}")
        });

        let expectations = expected_continuations_for(prefix);
        let expected_category = new!(SyntaxExpectedToken::WordCategory(category));
        assert!(
            contains_expected_token(&expectations, &expected_category),
            "the parser accepts {accepted_word:?} after {prefix:?}, so completion must offer {}: {expectations:#?}",
            category.display_name(),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parser_accepted_selbri_words_are_offered_after_bahe_and_ordinary_cuts() {
        for prefix in ["mi ba'e", "mi"] {
            assert_parser_accepted_word_category_is_offered(
                prefix,
                "fanmo",
                SyntaxWordCategory::SelbriWord,
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completed_zo_quotes_have_contextual_continuations() {
        for source in ["mi cusku zo broda", "zo broda"] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
            assert!(matches!(
                words.last().map(WordLike::as_data),
                Some(data!(WordLike::QuotedWord { .. }))
            ));

            let expectations = expected_continuations(&words, &ParseOptions::default())
                .expect("complete grammar query");
            assert!(contains_expected_token(
                &expectations,
                &new!(SyntaxExpectedToken::Cmavo(Cmavo::I)),
            ));
            assert!(contains_expected_token(
                &expectations,
                &new!(SyntaxExpectedToken::Selmaho(Selmaho::Fa)),
            ));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_prefix_keeps_expectations_at_the_final_cut() {
        let source = "mi tarti li ka broda i do klama le";
        let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
        assert!(parse_syntax_tree(&words).is_err());

        let expectations = expected_continuations(&words, &ParseOptions::default())
            .expect("complete grammar query");

        assert!(contains_expected_token(
            &expectations,
            &new!(SyntaxExpectedToken::WordCategory(
                SyntaxWordCategory::SelbriWord,
            )),
        ));
        assert!(!contains_expected_token(
            &expectations,
            &new!(SyntaxExpectedToken::Cmavo(Cmavo::I)),
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_expected_tokens_sort_by_category_then_text() {
        let mut tokens = vec![
            new!(SyntaxExpectedToken::Named("input".to_owned())),
            new!(SyntaxExpectedToken::Cmavo(Cmavo::Lo)),
            new!(SyntaxExpectedToken::EndOfInput),
            new!(SyntaxExpectedToken::Selmaho(Selmaho::Gaho)),
            new!(SyntaxExpectedToken::Cmavo(Cmavo::Be)),
            new!(SyntaxExpectedToken::WordCategory(
                SyntaxWordCategory::Brivla
            )),
        ];

        sort_syntax_tokens(&mut tokens);

        let texts = tokens
            .iter()
            .map(SyntaxExpectedToken::summary_text)
            .collect::<Vec<_>>();
        assert_eq!(
            texts,
            ["BRIVLA", "GAhO", "be", "lo", "end of input", "input"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn detailed_expectation_groups_sort_by_depth_and_reason() {
        let expectations = vec![
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::EndOfInput)],
                new!(SyntaxExpectationReason::EndThenStart {
                    starts: "end of input".to_owned(),
                    ends: vec!["statement".to_owned()],
                }),
            ),
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::Selmaho(Selmaho::Ga))],
                new!(SyntaxExpectationReason::ContinueCurrent {
                    construct: "selbri".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::Cmavo(Cmavo::Lo))],
                new!(SyntaxExpectationReason::StartNested {
                    construct: "sumti".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::WordCategory(
                    SyntaxWordCategory::Brivla,
                ))],
                new!(SyntaxExpectationReason::ContinueCurrent {
                    construct: "sumti".to_owned(),
                }),
            ),
        ];

        let text = segment_text(&syntax_detailed_segments(&expectations));

        let continue_argument = text
            .find("- BRIVLA [continues sumti]")
            .expect("sumti continuation");
        let start_argument = text.find("- sumti (lo)").expect("sumti start");
        let continue_relation = text
            .find("- GA [continues selbri]")
            .expect("selbri continuation");
        let end_statement = text
            .find("- end of input [ends statement]")
            .expect("end-of-input expectation");
        assert!(continue_argument < start_argument);
        assert!(start_argument < continue_relation);
        assert!(continue_relation < end_statement);
        assert!(!text.contains("end of input (end of input)"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn detailed_group_tokens_are_sorted() {
        let expectations = vec![SyntaxExpectation::new(
            vec![
                new!(SyntaxExpectedToken::Cmavo(Cmavo::Lo)),
                new!(SyntaxExpectedToken::Selmaho(Selmaho::Gaho)),
                new!(SyntaxExpectedToken::Cmavo(Cmavo::Be)),
                new!(SyntaxExpectedToken::WordCategory(
                    SyntaxWordCategory::Brivla
                )),
            ],
            new!(SyntaxExpectationReason::StartNested {
                construct: "sumti".to_owned(),
            }),
        )];

        let text = segment_text(&syntax_detailed_segments(&expectations));

        assert!(text.contains("- sumti (BRIVLA, GAhO, be, or lo)"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn duplicate_continue_groups_keep_innermost_construct() {
        let tokens = vec![
            new!(SyntaxExpectedToken::Selmaho(Selmaho::Se)),
            new!(SyntaxExpectedToken::Selmaho(Selmaho::Bihi)),
        ];
        let expectations = vec![
            SyntaxExpectation::new(
                tokens.clone(),
                new!(SyntaxExpectationReason::ContinueCurrent {
                    construct: "statement".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                tokens.clone(),
                new!(SyntaxExpectationReason::ContinueCurrent {
                    construct: "selbri".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                tokens,
                new!(SyntaxExpectationReason::ContinueCurrent {
                    construct: "sumti".to_owned(),
                }),
            ),
        ];

        let text = segment_text(&syntax_detailed_segments(&expectations));

        assert!(text.contains("- BIhI or SE [continues sumti]"));
        assert!(!text.contains("[continues selbri]"));
        assert!(!text.contains("[continues statement]"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn significant_construct_tree_collapses_to_immediate_child() {
        assert_eq!(
            syntax_immediate_child_under("sumti", "mex"),
            Some("number sumti".to_owned())
        );
        assert_eq!(
            syntax_immediate_child_under("number sumti", "mex"),
            Some("mex".to_owned())
        );
        assert!(syntax_construct_is_descendant_of(
            "free modifier",
            "metalinguistic comment"
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_expectation_summary_message_uses_constructs_and_oxford_comma() {
        let expectations = vec![
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::Selmaho(Selmaho::Sei))],
                new!(SyntaxExpectationReason::StartNested {
                    construct: "free modifier".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::WordCategory(
                    SyntaxWordCategory::LetterWord
                ))],
                new!(SyntaxExpectationReason::StartNested {
                    construct: "mex".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::WordCategory(
                    SyntaxWordCategory::Quote
                ))],
                new!(SyntaxExpectationReason::StartNested {
                    construct: "quote".to_owned(),
                }),
            ),
        ];

        assert_eq!(
            syntax_expectation_summary_message(&expectations, None),
            "expected: free modifier, mex, or quote"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_expectation_summary_message_collapses_to_summary_scope() {
        let expectations = vec![
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::Selmaho(Selmaho::Lahe))],
                new!(SyntaxExpectationReason::StartNested {
                    construct: "converted sumti".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::Selmaho(Selmaho::Le))],
                new!(SyntaxExpectationReason::StartNested {
                    construct: "description".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::WordCategory(
                    SyntaxWordCategory::Brivla
                ))],
                new!(SyntaxExpectationReason::ContinueCurrent {
                    construct: "selbri".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::Selmaho(Selmaho::Sei))],
                new!(SyntaxExpectationReason::StartNested {
                    construct: "metalinguistic comment".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::EndOfInput)],
                new!(SyntaxExpectationReason::EndThenStart {
                    starts: "end of input".to_owned(),
                    ends: vec!["selbri".to_owned(), "statement".to_owned()],
                }),
            ),
        ];

        assert_eq!(
            syntax_expectation_summary_message(&expectations, Some("text")),
            "expected: free modifier, statement, or end of input"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_expectation_summary_message_omits_current_scope_when_alternatives_exist() {
        let expectations = vec![
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::Selmaho(Selmaho::Sei))],
                new!(SyntaxExpectationReason::StartNested {
                    construct: "free modifier".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::WordCategory(
                    SyntaxWordCategory::Brivla
                ))],
                new!(SyntaxExpectationReason::StartNested {
                    construct: "bridi".to_owned(),
                }),
            ),
            SyntaxExpectation::new(
                vec![new!(SyntaxExpectedToken::Selmaho(Selmaho::Ja))],
                new!(SyntaxExpectationReason::ContinueCurrent {
                    construct: "statement".to_owned(),
                }),
            ),
        ];

        assert_eq!(
            syntax_expectation_summary_message(&expectations, Some("statement")),
            "expected: free modifier or bridi"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn structured_expected_notes_drop_duplicate_summary_note() {
        let expectations = vec![SyntaxExpectation::new(
            vec![new!(SyntaxExpectedToken::WordCategory(
                SyntaxWordCategory::LetterWord
            ))],
            new!(SyntaxExpectationReason::StartNested {
                construct: "mex".to_owned(),
            }),
        )];

        let notes = syntax_expected_notes(&["LERFU".to_owned()], &expectations);

        assert_eq!(notes.len(), 1);
        assert!(matches!(notes[0].mode, DiagnosticNoteMode::Detailed));
        let text = segment_text(&notes[0].segments);
        assert!(text.starts_with("needs one of:"));
        assert!(!text.contains("expected one of:"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn niho_paragraphs_entry_parses_as_the_text_parses_after_niho() {
        let options = ParseOptions::default();
        // An error inside a later paragraph has the same position and expectations as in the
        // whole text, also right after the NIhO and after a leading free modifier.
        for source in [
            "mi klama ni'o su'i re",
            "mi klama ni'o xi pa su'i re mi broda",
        ] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
            let text_error = parse_syntax_tree_with_source_and_options_attempt_inner(
                &words,
                Some(source),
                &options,
            )
            .result
            .expect_err("the text has a syntax error");
            let entry_error = parse_syntax_entry_with_source_and_options_attempt(
                SyntaxParseEntry::NihoParagraphs,
                &words[2..],
                &options,
            )
            .result
            .expect_err("the paragraph has a syntax error");
            assert_eq!(entry_error, text_error, "{source}");
        }
        // A valid run of NIhO paragraphs gives the tree that the text rule gives for the same
        // words.
        let source = "ni'o mi klama ni'o do cadzu";
        let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
        let text = parse_syntax_tree_with_source_and_options(&words, source, &options)
            .expect("valid text");
        let entry = parse_syntax_entry_with_source_and_options_attempt(
            SyntaxParseEntry::NihoParagraphs,
            &words,
            &options,
        )
        .result
        .expect("valid paragraphs");
        assert_eq!(entry.parse_tree, text.parse_tree);
        // The entry reads only NIhO-led paragraphs.
        let words = jbotci_morphology::segment_words_with_modifiers("mi klama").expect("words");
        assert!(
            parse_syntax_entry_with_source_and_options_attempt(
                SyntaxParseEntry::NihoParagraphs,
                &words,
                &options,
            )
            .result
            .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn li_nu_error_reports_detailed_expectations() {
        let source = "li nu";
        let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
        let error = parse_syntax_tree(&words).expect_err("li requires a mex");

        let SyntaxError::Parse {
            reason,
            expectations,
            contexts: _,
            ..
        } = &error
        else {
            panic!("expected syntax parse error");
        };

        // The mex alternatives that fail at `nu` all report here (#926), so the one-line
        // summary names their common construct, mex. The detailed expectations still name the
        // forethought operand that can start there.
        assert!(reason.contains("free modifier"), "{reason}");
        assert!(reason.contains("mex"), "{reason}");
        assert!(expectations.iter().any(|expectation| matches!(
            expectation.reason.as_data(),
            data!(SyntaxExpectationReason::StartNested { construct })
                if construct.contains("forethought connective")
        )));

        let diagnostic = error.to_diagnostic(None, source);
        assert_eq!(diagnostic.primary_label().message, reason.as_str());
        assert_eq!(diagnostic.styled_notes.len(), 1);
        assert!(matches!(
            diagnostic.styled_notes[0].mode,
            DiagnosticNoteMode::Detailed
        ));
        let note_text = segment_text(&diagnostic.styled_notes[0].segments);
        assert!(note_text.contains("needs one of:"));
        assert!(!note_text.contains("expected one of:"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parser_wires_all_parser_diagnostic_constructs() {
        let parser_source = include_str!("grammar/generated.rs");

        for metadata in SYNTAX_CONSTRUCT_METADATA {
            if metadata.wiring == SyntaxConstructWiring::Synthetic {
                continue;
            }
            assert!(
                parser_source_wires_construct(parser_source, metadata.name),
                "parser-wired diagnostic construct {:?} is missing a parser label/context",
                metadata.name,
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_parser_contexts_all_have_diagnostic_metadata_or_frozen_debt() {
        let generated_contexts = generated_model::GENERATED_MODEL_CONSTRUCTOR_LABELS
            .iter()
            .map(|(_, construct)| *construct)
            .collect::<BTreeSet<_>>();

        let missing = generated_contexts
            .iter()
            .copied()
            .filter(|construct| !syntax_construct_is_known(construct))
            .collect::<Vec<_>>();
        assert!(
            missing.is_empty(),
            "generated parser contexts missing syntax construct metadata: {missing:?}",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_elidable_terminators_drive_field_lookup() {
        let mut seen = BTreeSet::new();
        for terminator in generated_model::GENERATED_MODEL_ELIDABLE_TERMINATORS {
            assert!(
                seen.insert(terminator.field),
                "duplicate elidable terminator field {:?}",
                terminator.field
            );
            assert_eq!(
                elidable_terminator_for_field(jbotci_tree::FieldRef::new(
                    Some(terminator.field),
                    0,
                    false,
                )),
                Some(terminator.cmavo)
            );
        }

        assert_eq!(
            elidable_terminator_for_field(jbotci_tree::FieldRef::new(Some("kuhoi"), 0, false,)),
            Some(Cmavo::Kuhoi)
        );
        assert_eq!(
            elidable_terminator_for_field(jbotci_tree::FieldRef::new(Some("liau"), 0, false,)),
            None
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn truncated_forethought_forms_report_structured_expectations() {
        assert_error_mentions_construct("ga mi broda gi", "forethought bridi branch");
        assert_error_mentions_construct("ga lo mlatu gi", "forethought sumti connection");
        assert_error_mentions_construct("mi gu'e broda gi", "forethought selbri connection");
        assert_error_mentions_construct("li ga pa gi", "forethought mex");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_error_kinds_use_found_word_categories() {
        assert_error_kind("ku", SyntaxErrorKind::UnexpectedCmavo);
        assert_error_kind("mi djan.", SyntaxErrorKind::UnexpectedCmevla);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_error_kinds_cover_generated_contexts() {
        assert_error_kind("lo", SyntaxErrorKind::IncompleteSumti);
        assert_error_kind("se", SyntaxErrorKind::IncompleteSumti);
        assert_error_kind("te", SyntaxErrorKind::IncompleteSumti);
        assert_error_kind("nu", SyntaxErrorKind::IncompleteSelbri);
        assert_error_kind("ga'oga'i ki'a", SyntaxErrorKind::IncompleteSelbri);
        // `because` lexes as `be cau se`: with the BE/BEI loose connection now default-enabled,
        // the innermost unmet expectation after `cau` is the linked-term connective rather than a
        // selbri tag, so the fragment classifies as an incomplete sumti. `nu` and `ga'oga'i ki'a`
        // above keep IncompleteSelbri covered.
        assert_error_kind("because", SyntaxErrorKind::IncompleteSumti);
        assert_error_kind("xi", SyntaxErrorKind::IncompleteFreeModifier);
        assert_error_kind("li peho suhi", SyntaxErrorKind::IncompleteMekso);
        assert_error_kind(
            "ga lo mlatu gi",
            SyntaxErrorKind::IncompleteForethoughtConnection,
        );
        assert_error_kind(
            "ga mi broda gi",
            SyntaxErrorKind::IncompleteForethoughtConnection,
        );
        assert_error_kind("po li ce", SyntaxErrorKind::IncompleteMekso);
        // The parser tries free modifiers after the JOI in `ce gi`.
        // A mex can start an ordinal there, as in
        // `voi ce la'e pa lu'u mai gi mi broda gi do brode`.
        // The mex starts now decide the error kind at the end of `voi ce`.
        assert_error_kind("voi ce", SyntaxErrorKind::IncompleteMekso);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_error_context_depth_controls_secondary_labels() {
        run_on_fixture_worker_stack(|| {
            let source = "cadga fa lo nu ro lo prenu goi ko'a cu troci lo nu ko'a tarti lo ku ce'u xendo je cnikansa ro lo jmive ta'i lo racli";
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");

            let no_context_error = parse_syntax_tree_with_source_and_options(
                &words,
                source,
                &ParseOptions::default().with_error_context_depth(0),
            )
            .expect_err("source should have a syntax error");
            let SyntaxError::Parse { contexts, .. } = &no_context_error else {
                panic!("expected syntax parse error");
            };
            assert!(contexts.is_empty());
            assert_eq!(no_context_error.to_diagnostic(None, source).labels.len(), 1);

            let nested_context_error = parse_syntax_tree_with_source_and_options(
                &words,
                source,
                &ParseOptions::default().with_error_context_depth(2),
            )
            .expect_err("source should have a syntax error");
            let SyntaxError::Parse {
                byte_end, contexts, ..
            } = &nested_context_error
            else {
                panic!("expected syntax parse error");
            };
            assert_eq!(contexts.len(), 2);
            assert_eq!(
                nested_context_error
                    .to_diagnostic(None, source)
                    .labels
                    .len(),
                3
            );
            assert_eq!(contexts[0].byte_end, *byte_end);
            assert_eq!(contexts[1].byte_end, *byte_end);
            assert!(contexts[1].byte_start <= contexts[0].byte_start);
            assert_ne!(contexts[0].byte_start, *byte_end);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn representative_constructs_appear_in_structured_expectations() {
        assert_error_mentions_construct("nu'i", "termset");
        assert_error_mentions_construct("vei", "quantifier");
        assert_error_mentions_construct("li peho suhi", "operator");
        assert_error_mentions_construct("li ga pa gi", "forethought mex");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn quote_subtype_branches_still_parse() {
        for source in [
            "zo coi",
            "lu mi klama li'u",
            "lo'u coi rodo le'u",
            "zoi gy hello gy",
        ] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
            parse_syntax_tree(&words).unwrap_or_else(|error| {
                panic!("quote source {source:?} should parse, got {error:?}");
            });
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parse_tree_wrapper_accepts_baseline_quantified_fragments() {
        for source in ["iso'i melbi nixli", "vei ny. lo prenu", "reroi"] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
            parse_syntax_tree_generated_model_with_source_and_options(
                &words,
                source,
                &ParseOptions::default(),
            )
            .unwrap_or_else(|error| {
                panic!("{source:?} should parse as generated model, got {error}")
            });
            parse_syntax_tree_with_source_and_options(&words, source, &ParseOptions::default())
                .unwrap_or_else(|error| panic!("{source:?} should parse, got {error}"));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_strict_success_round_trips_to_valid_tree() {
        let source = "mi klama";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let options = ParseOptions::default();

        let strict =
            parse_syntax_tree_generated_model_with_source_and_options(&words, source, &options)
                .expect("strict parse succeeds");
        let recovered =
            parse_syntax_tree_recovered_with_source_and_options(&words, source, &options)
                .expect("an uninterrupted recovered parse returns a tree");

        assert!(recovered.errors.is_empty());
        assert_eq!(recovered.parse_tree.clone().try_into_valid(), Ok(*strict));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_recovery_attempt_preserves_the_strict_tree_on_valid_input() {
        let source = "mi klama";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let options = ParseOptions::default();
        let strict =
            parse_syntax_tree_generated_model_with_source_and_options(&words, source, &options)
                .expect("strict parse succeeds");

        let attempt = parse_syntax_entry_with_recovery_indexed(
            crate::SyntaxParseEntry::Text,
            &words,
            &jbotci_source::IndexedSource::borrowed(source),
            &options,
        );
        match attempt.result.into_data() {
            data!(SyntaxRecoveryParse::Valid { parse }) => {
                assert_eq!(parse.parse_tree.as_ref(), strict.as_ref());
            }
            data!(SyntaxRecoveryParse::Recovered { .. }) => {
                panic!("valid input must use the zero-conversion strict outcome")
            }
            data!(SyntaxRecoveryParse::Interrupted) => {
                panic!("valid input must not be interrupted")
            }
            data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }) => panic!("{error}"),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_mi_ku_i_do_keeps_strict_error_and_skipped_slot() {
        let source = "mi ku i do";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let options = ParseOptions::default();
        let strict_error = parse_syntax_tree_with_source_and_options(&words, source, &options)
            .expect_err("strict syntax rejects stray ku");

        let recovered =
            parse_syntax_tree_recovered_with_source_and_options(&words, source, &options)
                .expect("an uninterrupted recovered parse returns a tree");

        assert_eq!(recovered.errors, vec![strict_error]);
        assert!(matches!(
            recovered.errors[0],
            SyntaxError::Parse {
                kind: SyntaxErrorKind::UnexpectedCmavo,
                byte_start: 3,
                byte_end: 5,
                ..
            }
        ));
        assert_eq!(
            jbotci_tree::RecoveredFieldState::recovery_error_slots(recovered.parse_tree.as_ref()),
            1
        );

        let mut visitor = RecoveredTokenAndErrorVisitor::default();
        generated_model::recovered::TreeNode::visit_in_order(
            recovered.parse_tree.as_ref(),
            &mut visitor,
        );
        assert_eq!(visitor.recovery_spans, vec![(3, 5)]);
        assert_eq!(visitor.valid_tokens, vec!["mi", "i", "do"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_description_relative_body_retains_its_outer_attachment() {
        let source = "lo broda poi brode kei ku";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let options = ParseOptions::default();
        parse_syntax_tree_with_source_and_options(&words, source, &options)
            .expect_err("strict syntax rejects the malformed relative-clause body");

        let recovered =
            parse_syntax_tree_recovered_with_source_and_options(&words, source, &options)
                .expect("an uninterrupted recovered parse returns a tree");
        let tree = format!("{:?}", recovered.parse_tree);
        let mut visitor = RecoveredTokenAndErrorVisitor::default();
        generated_model::recovered::TreeNode::visit_in_order(
            recovered.parse_tree.as_ref(),
            &mut visitor,
        );

        assert_eq!(recovered.errors.len(), 1);
        assert!(tree.contains("RelativeClauseListSyntax"), "{tree}");
        assert!(visitor.valid_tokens.iter().any(|token| token == "poĭ"));
        assert!(recovered_syntax_parse_conserves_word_spans(
            &words, &recovered
        ));
    }

    #[cfg(not(target_arch = "wasm32"))]
    const RECOVERY_QUOTE_CHILD: &str = "JBOTCI_RECOVERY_QUOTE_CHILD";

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_quote_internal_error_terminates() {
        use std::io::Read;

        match std::env::var(RECOVERY_QUOTE_CHILD).as_deref() {
            Ok("hold") => {
                let _ = std::io::stdin()
                    .read(&mut [0])
                    .expect("read the parent pipe");
                std::process::exit(super::test_child_deadline::TEST_CHILD_PASSED);
            }
            Ok("parse") => {}
            #[cfg(unix)]
            Ok("spin") => {
                limit_recovery_quote_cpu(1);
                loop {
                    std::hint::spin_loop();
                }
            }
            _ => {
                // CPU time excludes time when a busy runner does not schedule the child.
                let mut child = recovery_quote_child("parse");
                let status = wait_for_recovery_quote_cpu(&mut child)
                    .expect("the recovered syntax probe exits within its CPU budget");
                assert_eq!(
                    status.code(),
                    Some(super::test_child_deadline::TEST_CHILD_PASSED),
                    "the recovered syntax probe failed: {status}"
                );
                return;
            }
        }

        #[cfg(unix)]
        limit_recovery_quote_cpu(10);
        let probe = recovered_syntax_probe("lu mi ku i do li'u i mi klama");
        assert_eq!(probe.error_byte_starts.len(), 1);
        assert_eq!(
            probe.valid_tokens,
            ["lu", "mi", "i", "do", "li'u", "i", "mi", "kláma"]
        );
        assert_eq!(probe.recovery_spans, [(6, 8)]);
        std::process::exit(super::test_child_deadline::TEST_CHILD_PASSED);
    }

    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[requires(seconds > 0)]
    #[ensures(true)]
    fn limit_recovery_quote_cpu(seconds: libc::rlim_t) {
        let mut limit = libc::rlimit {
            rlim_cur: 0,
            rlim_max: 0,
        };
        // The test child has no descendants and exits after this probe.
        assert_eq!(unsafe { libc::getrlimit(libc::RLIMIT_CPU, &mut limit) }, 0);
        limit.rlim_cur = limit.rlim_cur.min(seconds);
        limit.rlim_max = limit.rlim_max.min(seconds);
        limit.rlim_cur = limit.rlim_cur.min(limit.rlim_max);
        assert_eq!(unsafe { libc::setrlimit(libc::RLIMIT_CPU, &limit) }, 0);
    }

    #[cfg(all(unix, not(target_arch = "wasm32")))]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_quote_cpu_budget_stops_a_busy_child() {
        use std::os::unix::process::ExitStatusExt;
        let status = wait_for_recovery_quote_cpu(&mut recovery_quote_child("spin"))
            .expect("collect the CPU-limited child");
        assert!(
            matches!(status.signal(), Some(libc::SIGKILL | libc::SIGXCPU)),
            "{status}"
        );
    }

    #[cfg(all(not(target_arch = "wasm32"), unix))]
    #[requires(true)]
    #[ensures(true)]
    fn wait_for_recovery_quote_cpu(
        child: &mut std::process::Child,
    ) -> std::io::Result<std::process::ExitStatus> {
        loop {
            match child.wait() {
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
                result => return result,
            }
        }
    }

    #[cfg(windows)]
    #[requires(true)]
    #[ensures(true)]
    fn wait_for_recovery_quote_cpu(
        child: &mut std::process::Child,
    ) -> std::io::Result<std::process::ExitStatus> {
        use std::os::windows::io::AsRawHandle;
        use windows_sys::Win32::Foundation::FILETIME;
        use windows_sys::Win32::System::Threading::GetProcessTimes;
        let mut created = FILETIME::default();
        let mut exited = FILETIME::default();
        let mut kernel = FILETIME::default();
        let mut user = FILETIME::default();
        loop {
            if let Some(status) = child.try_wait()? {
                return Ok(status);
            }
            let ok = unsafe {
                GetProcessTimes(
                    child.as_raw_handle() as _,
                    &mut created,
                    &mut exited,
                    &mut kernel,
                    &mut user,
                )
            };
            if ok == 0 {
                let error = std::io::Error::last_os_error();
                let _ = child.kill();
                let _ = child.wait();
                return Err(error);
            }
            let ticks = |time: FILETIME| {
                (u64::from(time.dwHighDateTime) << 32) | u64::from(time.dwLowDateTime)
            };
            if ticks(kernel).saturating_add(ticks(user)) >= 100_000_000 {
                child.kill()?;
                return child.wait();
            }
            std::thread::sleep(std::time::Duration::from_millis(20));
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[requires(matches!(mode, "parse" | "hold") || (cfg!(unix) && mode == "spin"))]
    #[ensures(true)]
    fn recovery_quote_child(mode: &str) -> std::process::Child {
        std::process::Command::new(std::env::current_exe().expect("test executable"))
            .args([
                "--exact",
                "tests::recovered_syntax_quote_internal_error_terminates",
                "--nocapture",
            ])
            .env(RECOVERY_QUOTE_CHILD, mode)
            .stdin(std::process::Stdio::piped())
            .spawn()
            .expect("start the recovered syntax probe")
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_quote_timeout_reaps_the_child() {
        let mut child = recovery_quote_child("hold");
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let error = super::test_child_deadline::wait_for_test_child(
                &mut child,
                std::time::Duration::ZERO,
            )
            .expect_err("the child with an open input pipe reaches its deadline");
            assert_eq!(error.kind(), std::io::ErrorKind::TimedOut);
            let status = child
                .try_wait()
                .expect("read the reaped status")
                .expect("the timeout helper reaps the child");
            // A normal exit on stdin EOF gives code 0 or the child code.
            // Forced termination gives neither, and Unix gives the kill
            // signal. The deadline helper must kill, not just wait.
            assert_ne!(status.code(), Some(0));
            assert_ne!(
                status.code(),
                Some(super::test_child_deadline::TEST_CHILD_PASSED)
            );
            #[cfg(unix)]
            {
                use std::os::unix::process::ExitStatusExt;
                assert_eq!(status.signal(), Some(9));
            }
        }));
        // The fixture can exit on stdin EOF even if the timeout helper fails.
        let cleanup = child.wait();
        if let Err(panic) = result {
            std::panic::resume_unwind(panic);
        }
        cleanup.expect("collect the recovered syntax fixture");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_quote_internal_error_without_inner_anchor_closes_quote() {
        let probe = recovered_syntax_probe("lu mi ku do li'u i mi klama");

        assert_eq!(probe.error_byte_starts.len(), 1);
        assert_eq!(probe.valid_tokens, ["lu", "mi", "li'u", "i", "mi", "kláma"]);
        assert_eq!(probe.recovery_spans, [(6, 8), (9, 11)]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_degraded_fallback_accounts_for_input_tokens() {
        // The error is at the first token, so no construct was open before it
        // and neither selector has anything to claim: degraded text is the
        // only recovery, and it must still account for every input token.
        let probe = recovered_syntax_probe("ku gi do");

        assert_eq!(probe.error_byte_starts, [0]);
        assert!(
            probe.valid_tokens.is_empty(),
            "an error at the first token leaves nothing to retain, got {:?}",
            probe.valid_tokens
        );
        assert_eq!(probe.recovery_spans, [(0, 2), (3, 5), (6, 8)]);
        assert_eq!(probe.missing_count, 0);
    }

    /// Recovers `source` and checks that the strict parse fails where the
    /// recovered parse reports its first error, so the recovered tree is
    /// compared against an unchanged error position.
    #[requires(true)]
    #[ensures(ret.error_byte_starts.first() == Some(&strict_error_byte_start))]
    fn recovered_syntax_probe_at_strict_error(
        source: &str,
        strict_error_byte_start: usize,
    ) -> RecoveredSyntaxProbe {
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let strict =
            parse_syntax_tree_with_source_and_options(&words, source, &ParseOptions::default())
                .expect_err("the strict parse should fail");
        assert_eq!(syntax_error_byte_start(&strict), strict_error_byte_start);
        recovered_syntax_probe(source)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_preserves_bridi_before_failed_sentence_trailer() {
        let probe = recovered_syntax_probe_at_strict_error("mi broda .e pu cu brode", 15);

        assert_eq!(probe.error_byte_starts, [15]);
        assert_eq!(probe.valid_tokens, ["mi", "bróda"]);
        assert_eq!(
            probe.recovery_spans,
            [(10, 11), (12, 14), (15, 17), (18, 23)]
        );
        assert_eq!(probe.missing_count, 0);
    }

    // The forethought and later-error tests below need the final recovery
    // candidates after the first phase fails. Each keeps a valid prefix.
    // Without the fallback, each input degrades to one invalid item (#927).

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_rejected_first_phase_retains_forethought_connective() {
        let probe = recovered_syntax_probe_at_strict_error("ga pu ke'e mi klama gi do cadzu", 6);

        assert_eq!(probe.error_byte_starts, [6]);
        assert_eq!(probe.valid_tokens, ["ga", "pu"]);
        assert_eq!(
            probe.recovery_spans,
            [
                (6, 10),
                (11, 13),
                (14, 19),
                (20, 22),
                (23, 25),
                (26, 31),
                (6, 6),
                (6, 6)
            ]
        );
        assert_eq!(
            probe.missing_count, 2,
            "the forethought connection keeps `ga pu` and marks both missing operands"
        );
    }

    /// `ga pu bo mi klama gi do cadzu` recovers in the first phase: recovery inserts the
    /// missing connective and tag of a BO term connection before `bo`, as in the valid
    /// `ga pu .e ca bo mi klama gi do cadzu`. Before #979, recovery saw this claim only when
    /// the parser happened to reach the term connection rules first through this path.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_inserts_a_missing_term_connection_before_bo() {
        let probe = recovered_syntax_probe_at_strict_error("ga pu bo mi klama gi do cadzu", 6);

        assert_eq!(probe.error_byte_starts, [6]);
        assert_eq!(
            probe.valid_tokens,
            ["ga", "pu", "bo", "mi", "kláma", "gi", "do", "cádzu"]
        );
        assert_eq!(probe.recovery_spans, [(6, 6), (6, 6)]);
        assert_eq!(
            probe.missing_count, 2,
            "the connective and the tag are missing"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_rejected_first_phase_falls_back_at_later_error() {
        // The first error (`ku`) recovers from the first phase; the fallback
        // is needed only at a later error, so this pins that the final
        // selector is consulted at every error, not just the first. With the
        // fallback disabled, the whole text degrades.
        let probe = recovered_syntax_probe_at_strict_error("mi ku .i mi broda ke'e be be'o", 3);

        assert_eq!(probe.error_byte_starts, [3, 18, 26]);
        assert_eq!(probe.valid_tokens, ["mi", "i", "mi", "bróda", "ke'e"]);
        assert_eq!(
            probe.recovery_spans,
            [(3, 5), (18, 18), (18, 18), (18, 18), (23, 25), (26, 30)]
        );
        assert_eq!(probe.missing_count, 3);
    }

    // A natural-stop trial can recover the first error without changing earlier input.
    // Recovery must keep this late success (#935). This input degrades when that rule is disabled.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_late_natural_stop_retains_first_error_structure() {
        let source = "lo mi cu";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let options = ParseOptions::default();
        let strict_error = parse_syntax_tree_with_source_and_options(&words, source, &options)
            .expect_err("the description has no selbri");
        let recovered =
            parse_syntax_tree_recovered_with_source_and_options(&words, source, &options)
                .expect("an uninterrupted recovered parse returns a tree");
        let mut visitor = RecoveredTokenAndErrorVisitor::default();
        generated_model::recovered::TreeNode::visit_in_order(
            recovered.parse_tree.as_ref(),
            &mut visitor,
        );

        assert_eq!(recovered.errors, vec![strict_error]);
        assert_eq!(visitor.valid_tokens, ["lo", "mi"]);
        assert!(recovered_syntax_parse_conserves_word_spans(
            &words, &recovered
        ));
    }

    // A resume-at-end directive (the final selector's shape) abandons the rest of its instance.
    // Its skipped region must be consumed where it is claimed: each of these once reported the
    // region's tokens as skipped while an enclosing frame parsed them again (a closer such as
    // `ku`, `li'u`, `toi` or `se'u`, or the following bridi material).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_resume_at_end_skip_consumes_what_it_claims() {
        for source in [
            "lenumakumokau",
            " cusku lu se se li'u",
            ".i xu cazi sarcu fa lenu tolcurmi lenu la kif. cu jdicmima (to vote toi)",
            " i lu mi na go'i sei la cipnrlori sutra co cusku li'u",
            " i lu la'e di'u cu vajrai lei datni poi se tirna ca le cabdei sei la noltrunau noi simymosra lei xance cu cusku i seki'ubo ei le pairkanmi li'o li'u ",
            "le nu ma ku",
            "le se ku",
            "lu mi sei se se'u li'u",
        ] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
            let recovered = parse_syntax_tree_recovered_with_source_and_options(
                &words,
                source,
                &ParseOptions::default(),
            )
            .expect("an uninterrupted recovered parse returns a tree");
            assert!(
                recovered_syntax_parse_conserves_word_spans(&words, &recovered),
                "recovered syntax must account for every input token exactly once for {source:?}"
            );
        }

        // The skipped region runs to the end, so `le`'s terminator is elided rather than taken
        // back out of it, and nothing after it is parsed twice.
        let probe = recovered_syntax_probe("lenumakumokau");
        assert_eq!(probe.error_byte_starts, [6]);
        assert_eq!(probe.valid_tokens, ["le", "nu", "ma"]);
        assert_eq!(probe.recovery_spans, [(6, 8), (8, 10), (10, 13)]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_first_phase_success_does_not_consult_final_selector() {
        // Control: the first phase already recovers these, so the final
        // candidates must not be tried. Any of them winning instead would
        // replace the in-place skip with a skip to the end of the text. The
        // first two recover outright at their only error; the third makes
        // progress past its first error, which the final candidates must not
        // preempt either.
        let probe = recovered_syntax_probe_at_strict_error("mi jai ke ko'a ke'e", 10);
        assert_eq!(probe.error_byte_starts, [10]);
        assert_eq!(probe.valid_tokens, ["mi", "jaĭ", "ke", "ke'e"]);
        assert_eq!(probe.recovery_spans, [(10, 14), (10, 10)]);
        assert_eq!(probe.missing_count, 1);

        let probe = recovered_syntax_probe_at_strict_error("lu mi ku do li'u i mi klama", 6);
        assert_eq!(probe.error_byte_starts, [6]);
        assert_eq!(probe.valid_tokens, ["lu", "mi", "li'u", "i", "mi", "kláma"]);
        assert_eq!(probe.recovery_spans, [(6, 8), (9, 11)]);
        assert_eq!(probe.missing_count, 0);

        let probe = recovered_syntax_probe_at_strict_error("mi viska lo .i mi klama le", 13);
        assert_eq!(probe.error_byte_starts, [13, 26]);
        assert_eq!(
            probe.valid_tokens,
            ["mi", "víska", "i", "mi", "kláma", "le"]
        );
        assert_eq!(probe.recovery_spans, [(9, 11), (26, 26)]);
        assert_eq!(probe.missing_count, 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_required_child_unwind_preserves_following_statement() {
        let source = "mi zo'u do .i mi klama";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let recovered = parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("an uninterrupted recovered parse returns a tree");
        let mut visitor = RecoveredTokenAndErrorVisitor::default();
        generated_model::recovered::TreeNode::visit_in_order(
            recovered.parse_tree.as_ref(),
            &mut visitor,
        );

        assert_eq!(recovered.errors.len(), 1);
        assert_eq!(
            jbotci_tree::RecoveredFieldState::recovery_error_slots(recovered.parse_tree.as_ref()),
            1,
        );
        assert_eq!(
            visitor.valid_tokens,
            ["mi", "zo'u", "i", "mi", "kláma"],
            "the broken first statement retains its valid prenex and the second statement is intact",
        );
        assert_eq!(visitor.recovery_spans, [(8, 10)]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn repeated_failures_before_one_boundary_form_one_resync_group() {
        let source = "mi zo'u do ku ko'a ku .i mi klama";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let recovered = parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("an uninterrupted recovered parse returns a tree");
        let mut visitor = RecoveredTokenAndErrorVisitor::default();
        generated_model::recovered::TreeNode::visit_in_order(
            recovered.parse_tree.as_ref(),
            &mut visitor,
        );

        assert_eq!(recovered.errors.len(), 1);
        assert_eq!(
            jbotci_tree::RecoveredFieldState::recovery_error_slots(recovered.parse_tree.as_ref()),
            1,
        );
        assert_eq!(visitor.valid_tokens, ["mi", "zo'u", "i", "mi", "kláma"],);
        assert_eq!(
            visitor.recovery_spans,
            [(8, 10), (11, 13), (14, 18), (19, 21)],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_recovery_error_policy_defaults_to_two_tier_limits() {
        let policy = ParseOptions::default().recovery_error_policy;
        assert_eq!(policy.per_statement().get(), 4);
        assert_eq!(policy.global_hard_cap().get(), 128);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completed_boundary_resync_resets_per_statement_budget() {
        let source = "mi zo'u do .i mi zo'u do .i mi klama";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let recovered = parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions {
                recovery_error_policy: SyntaxRecoveryErrorPolicy::default()
                    .with_per_statement_limit(1),
                ..ParseOptions::default()
            },
        )
        .expect("an uninterrupted recovered parse returns a tree");
        let mut visitor = RecoveredTokenAndErrorVisitor::default();
        generated_model::recovered::TreeNode::visit_in_order(
            recovered.parse_tree.as_ref(),
            &mut visitor,
        );

        assert_eq!(recovered.errors.len(), 2);
        assert_eq!(
            jbotci_tree::RecoveredFieldState::recovery_error_slots(recovered.parse_tree.as_ref()),
            2,
        );
        assert_eq!(
            visitor.valid_tokens,
            ["mi", "zo'u", "i", "mi", "zo'u", "i", "mi", "kláma"],
        );
        assert_eq!(visitor.recovery_spans, [(8, 10), (22, 24)]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_error_cap_preserves_accepted_directive_prefix() {
        let source = "mi ku .i do ku .i mi tavla";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let recovered = parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default().with_max_recovery_errors(2),
        )
        .expect("an uninterrupted recovered parse returns a tree");
        let mut visitor = RecoveredTokenAndErrorVisitor::default();
        generated_model::recovered::TreeNode::visit_in_order(
            recovered.parse_tree.as_ref(),
            &mut visitor,
        );

        assert_eq!(recovered.errors.len(), 2);
        assert_eq!(
            visitor.valid_tokens,
            ["mi", "i", "do"],
            "terminal recovery must append at the second failure instead of discarding the accepted first-error prefix",
        );
        assert!(
            recovered_syntax_parse_conserves_word_spans(&words, &recovered),
            "prefix-preserving terminal recovery must still account for every input token exactly once",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_eof_error_preserves_prefix_tree() {
        let probe = recovered_syntax_probe("mi viska lo");

        assert_eq!(probe.error_byte_starts.len(), 1);
        assert!(
            probe.valid_tokens.iter().any(|token| token == "mi")
                && probe.valid_tokens.iter().any(|token| token.contains("ska"))
                && probe.valid_tokens.iter().any(|token| token == "lo"),
            "EOF recovery should preserve the valid statement prefix, got {:?}",
            probe.valid_tokens
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_mid_input_errors_conserve_tokens_and_prefix() {
        for (source, expected_error_count) in [
            ("mi viska lo .i do klama le zarci", 1),
            ("mi viska lo .i mi klama le", 2),
        ] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
            let recovered = parse_syntax_tree_recovered_with_source_and_options(
                &words,
                source,
                &ParseOptions::default(),
            )
            .expect("an uninterrupted recovered parse returns a tree");

            assert_eq!(recovered.errors.len(), expected_error_count, "{source:?}");
            assert!(
                recovered_syntax_parse_conserves_word_spans(&words, &recovered),
                "recovered syntax must account for every input token exactly once for {source:?}"
            );

            let mut visitor = RecoveredTokenAndErrorVisitor::default();
            generated_model::recovered::TreeNode::visit_in_order(
                recovered.parse_tree.as_ref(),
                &mut visitor,
            );
            assert!(
                visitor
                    .valid_tokens
                    .iter()
                    .take(2)
                    .map(String::as_str)
                    .eq(["mi", "víska"]),
                "the valid prefix must retain its normal syntax constructs for {source:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn prefixed_prenex_keeps_valid_terms_before_a_failed_term() {
        let source = "ju'a nai cy no nu do gleki kei\n.i do gleki\n.i ma goi ko'a se ki'u cy no pu ku ze'u ku zo'u do zukte ko'a";
        let words = jbotci_morphology::segment_words_with_modifiers(source).unwrap();
        let dialect = jbotci_dialect::parse_dialect_definition("(+split-number-lerfu)").unwrap();
        let options = ParseOptions::default().with_dialect_definition(&dialect);
        let recovered =
            parse_syntax_tree_recovered_with_source_and_options(&words, source, &options)
                .expect("an uninterrupted recovered parse returns a tree");
        assert_eq!(recovered.errors.len(), 1);
        assert!(recovered_syntax_parse_conserves_word_spans(
            &words, &recovered
        ));
        let mut visitor = RecoveredTokenAndErrorVisitor::default();
        generated_model::recovered::TreeNode::visit_in_order(
            recovered.parse_tree.as_ref(),
            &mut visitor,
        );
        let prenex_spans = words
            .iter()
            .filter_map(WordLike::byte_range)
            .filter(|span| span.start >= 46 && span.end <= 68)
            .map(|span| (span.start, span.end))
            .collect::<Vec<_>>();
        assert_eq!(prenex_spans.len(), 6);
        for span in prenex_spans {
            assert!(
                visitor.valid_spans.contains(&span),
                "the valid prenex word remains a tree atom at {span:?}"
            );
        }
        assert_eq!(visitor.recovery_spans, [(69, 71), (72, 74), (75, 77)]);
        assert_eq!(visitor.missing_count, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_literal_run_anchors_keep_tree_content() {
        for source in ["le ku do"] {
            let probe = recovered_syntax_probe(source);
            assert_eq!(probe.error_byte_starts.len(), 1, "{source:?}");
            assert!(
                !probe.valid_tokens.is_empty(),
                "literal-run recovery for {source:?} should not degrade to an empty tree"
            );
            assert!(
                !probe.recovery_spans.is_empty(),
                "literal-run recovery for {source:?} should include a recovery slot"
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn segment_text(segments: &[DiagnosticTextSegment]) -> String {
        segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<String>()
    }

    #[invariant(true)]
    #[derive(Default)]
    struct RecoveredTokenAndErrorVisitor {
        valid_tokens: Vec<String>,
        valid_spans: Vec<(usize, usize)>,
        recovery_spans: Vec<(usize, usize)>,
        missing_count: usize,
        ordered_kinds: Vec<String>,
        missing_spans: Vec<(usize, usize)>,
        ordered_starts: Vec<usize>,
    }

    #[invariant(valid_tokens.iter().all(|token| !token.is_empty()))]
    #[invariant(error_byte_starts.is_empty() -> recovery_spans.is_empty() && *missing_count == 0)]
    #[invariant(recovery_spans.iter().all(|(start, end)| start <= end))]
    #[derive(Debug)]
    struct RecoveredSyntaxProbe {
        error_byte_starts: Vec<usize>,
        valid_tokens: Vec<String>,
        recovery_spans: Vec<(usize, usize)>,
        missing_count: usize,
        ordered_kinds: Vec<String>,
        missing_spans: Vec<(usize, usize)>,
        ordered_starts: Vec<usize>,
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_probe(source: &str) -> RecoveredSyntaxProbe {
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let recovered = parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("an uninterrupted recovered parse returns a tree");
        let mut visitor = RecoveredTokenAndErrorVisitor::default();
        generated_model::recovered::TreeNode::visit_in_order(
            recovered.parse_tree.as_ref(),
            &mut visitor,
        );
        new!(RecoveredSyntaxProbe {
            error_byte_starts: recovered
                .errors
                .iter()
                .map(syntax_error_byte_start)
                .collect(),
            valid_tokens: visitor.valid_tokens,
            recovery_spans: visitor.recovery_spans,
            missing_count: visitor.missing_count,
            ordered_kinds: visitor.ordered_kinds,
            missing_spans: visitor.missing_spans,
            ordered_starts: visitor.ordered_starts,
        })
    }

    impl<'tree> TreeVisitor<'tree> for RecoveredTokenAndErrorVisitor {
        type Node = generated_model::recovered::NodeRef<'tree>;
        type Atom = generated_model::recovered::AtomRef<'tree>;

        #[requires(true)]
        #[ensures(true)]
        fn visit_atom(&mut self, atom: Self::Atom) {
            let generated_model::recovered::AtomRef::Token(token) = atom;
            if let Some(span) = token.core_word().byte_range() {
                self.valid_spans.push((span.start, span.end));
            }
            // The token's full span start, in tree order: this is the byte
            // a renderer sorts this item by, so a core-start position on a
            // neighbouring recovery item shows up here as a decrease.
            let full_start = token
                .source_spans()
                .iter()
                .map(|span| span.byte_start)
                .min()
                .unwrap_or_default();
            let token = token.core_word().to_string();
            let token = token
                .split_once(':')
                .map_or(token.as_str(), |(_kind, text)| text)
                .to_owned();
            self.ordered_kinds.push(format!("token:{token}"));
            self.ordered_starts.push(full_start);
            self.valid_tokens.push(token);
        }

        #[requires(true)]
        #[ensures(true)]
        fn visit_recovered_error(
            &mut self,
            item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
        ) {
            let kind = item.recovery_item_kind();
            if kind == jbotci_tree::RecoveryItemKind::Missing {
                self.missing_count += 1;
            }
            let mut spans = Vec::new();
            item.visit_source_spans(&mut |span| {
                spans.push((span.byte_start, span.byte_end));
            });
            self.ordered_kinds.push(match kind {
                jbotci_tree::RecoveryItemKind::Missing => "missing".to_owned(),
                jbotci_tree::RecoveryItemKind::Invalid => "invalid".to_owned(),
            });
            self.ordered_starts.push(
                spans
                    .first()
                    .map(|(start, _end)| *start)
                    .unwrap_or_default(),
            );
            if kind == jbotci_tree::RecoveryItemKind::Missing {
                self.missing_spans.extend(spans.iter().copied());
            }
            self.recovery_spans.extend(spans);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn run_on_fixture_worker_stack(test: impl FnOnce() + Send + 'static) {
        let handle = std::thread::Builder::new()
            .stack_size(8 * 1024 * 1024)
            .spawn(test)
            .expect("fixture worker stack test thread should spawn");
        if let Err(panic) = handle.join() {
            std::panic::resume_unwind(panic);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn parser_source_wires_construct(parser_source: &str, construct: &str) -> bool {
        let normalized = parser_source
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>();
        let normalized_construct = construct
            .chars()
            .filter(|ch| !ch.is_whitespace())
            .collect::<String>();
        [
            format!("rule\"{normalized_construct}\""),
            format!("alias\"{normalized_construct}\""),
            format!("terminal\"{normalized_construct}\""),
            format!("context\"{normalized_construct}\""),
            format!("syntax_context(\"{normalized_construct}\""),
            format!("Some(\"{normalized_construct}\")"),
            format!("syntax_label(\"{normalized_construct}\""),
            format!(".labelled(\"{normalized_construct}\""),
        ]
        .into_iter()
        .any(|pattern| normalized.contains(&pattern))
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn assert_error_mentions_construct(source: &str, construct: &str) {
        let error = syntax_error_for_source(source);
        assert!(
            syntax_error_mentions_construct(&error, construct),
            "syntax error for {source:?} did not mention construct {construct:?}: {error:?}",
        );
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn assert_error_kind(source: &str, expected_kind: SyntaxErrorKind) {
        let error = syntax_error_for_source(source);
        let SyntaxError::Parse { kind, .. } = &error else {
            panic!("expected syntax parse error for {source:?}");
        };
        assert_eq!(*kind, expected_kind, "unexpected kind for {source:?}");

        let diagnostic = error.to_diagnostic(None, source);
        assert_eq!(diagnostic.code, expected_kind.code(), "{source:?}");
        assert_eq!(diagnostic.message, expected_kind.message(), "{source:?}");
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn syntax_error_for_source(source: &str) -> SyntaxError {
        let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
        parse_syntax_tree(&words).expect_err("source should have a syntax error")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_progress_suhi_records_errors_and_strict_rejects() {
        for source in ["su'i", "su'i re"] {
            let words =
                jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
            assert!(
                parse_syntax_tree(&words).is_err(),
                "strict parser rejects {source:?}"
            );
            let recovered = parse_syntax_tree_recovered_with_source_and_options(
                &words,
                source,
                &ParseOptions::default(),
            )
            .expect("recovered parse succeeds without empty-repetition panic");
            assert!(
                !recovered.errors.is_empty(),
                "recovered parse of {source:?} records syntax errors"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_syntax_parses_and_drops_on_2_mib_thread() {
        let handle = std::thread::Builder::new()
            .name("syntax-nested-2mib".to_owned())
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                for copies in [32usize, 128] {
                    let source = format!("mi klama {}ku", "lo nu mi klama ".repeat(copies));
                    let words = jbotci_morphology::segment_words_with_modifiers(&source)
                        .expect("nested input has valid morphology");
                    let strict =
                        parse_syntax_tree(&words).expect("strict nested parse returns a tree");
                    drop(strict);
                    let recovered = parse_syntax_tree_recovered_with_source_and_options(
                        &words,
                        &source,
                        &ParseOptions::default(),
                    )
                    .expect("recovered nested parse returns a tree");
                    assert!(
                        recovered.errors.is_empty(),
                        "valid nested input at n={copies} has zero recovery errors"
                    );
                    drop(recovered);
                }

                let cadga = "cadga fa lo nu ro lo prenu goi ko'a cu troci lo nu ko'a tarti lo lo ka ce'u xendo ije cnikansa ro lo jmive kei ta'i lo racli";
                let words = jbotci_morphology::segment_words_with_modifiers(cadga)
                    .expect("cadga input has valid morphology");
                let strict_err = parse_syntax_tree(&words).expect_err("strict cadga fails");
                drop(strict_err);

                let recovered = parse_syntax_tree_recovered_with_source_and_options(
                    &words,
                    cadga,
                    &ParseOptions::default(),
                )
                .expect("recovered cadga parse succeeds");
                assert_eq!(recovered.errors.len(), 2);
                drop(recovered);

                let token = CancellationToken::trip_after_checks(100);
                let cancelled = parse_syntax_entry_with_recovery_indexed(crate::SyntaxParseEntry::Text, &words, &jbotci_source::IndexedSource::borrowed(cadga), &ParseOptions::default().with_cancellation(&token));
                assert!(matches!(
                    cancelled.result.as_data(),
                    SyntaxRecoveryParseData::Interrupted
                ));
                drop(cancelled);
            })
            .expect("spawn 2 MiB thread for nested syntax parser test");
        handle
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    }

    #[requires(!construct.is_empty())]
    #[ensures(true)]
    fn syntax_error_mentions_construct(error: &SyntaxError, construct: &str) -> bool {
        let SyntaxError::Parse {
            expectations,
            contexts,
            ..
        } = error
        else {
            return false;
        };
        contexts
            .iter()
            .any(|context| context.construct == construct)
            || expectations
                .iter()
                .any(|expectation| expectation.reason.construct() == construct)
    }
}
