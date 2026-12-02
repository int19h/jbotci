//! Lojban syntax model and parser facade.

#![recursion_limit = "512"]

pub mod tree;
pub use tree::{
    SyntaxRecoveryItem, Token, WithIndicators, WithIndicatorsData,
    elidable_terminator_for_absent_field_ref,
};

mod grammar;

#[cfg(test)]
mod cancellation_tests;
#[cfg(feature = "expensive_contracts")]
#[doc(hidden)]
pub use grammar::with_recovery_reachability_instrumentation;
#[doc(hidden)]
pub use grammar::{RecoveryReachabilityKindTelemetry, RecoveryReachabilityTelemetry};

extern crate self as jbotci_syntax;

use std::{cmp::Ordering, num::NonZeroUsize, time::Duration};

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, expensive_invariant, invariant, new, requires};
use jbotci_diagnostics::{
    Diagnostic, DiagnosticLabel, DiagnosticNoteMode, DiagnosticPhase, DiagnosticSeverity,
    DiagnosticStyledNote, DiagnosticTextRole, DiagnosticTextSegment, source_span_from_byte_offsets,
};
pub use jbotci_diagnostics::{
    TraceEventKind, TraceFilter, TraceLevel, TraceOptions, TracePhase, TraceReplayOutcome,
    TraceReport,
};
use jbotci_dialect::DialectDefinition;
use jbotci_interrupt::CancellationToken;
use jbotci_morphology::{Cmavo, Selmaho, Word, WordLike};
use jbotci_source::{SourceId, SourceSpan};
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
/// The product still passes its own limit. This clock replaces the elapsed
/// time that the limit compares. Drop restores the previous value. A normal
/// build does not compile the clock.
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
    #[ensures(true)]
    pub fn elapsed(elapsed: Duration) -> Self {
        let previous = grammar::replace_continuation_test_elapsed(Some(elapsed));
        Self { previous }
    }
}

#[cfg(feature = "continuation_test_clock")]
impl Drop for ContinuationTestClock {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let previous = self.previous;
        let _ = grammar::replace_continuation_test_elapsed(previous);
    }
}

/// Parser work since the last read.
///
/// `trials` counts recovery trials. `recovery_memo_stores` counts stores into
/// the recovery memo. `syntax_memo_stores` counts syntax-memo stores. The next
/// read starts at zero. A normal build does not compile the counters.
#[cfg(any(test, feature = "parser_work_counters"))]
#[doc(hidden)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
pub struct ParserWork {
    pub trials: u64,
    pub recovery_memo_stores: u64,
    pub syntax_memo_stores: u64,
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[doc(hidden)]
#[requires(true)]
#[ensures(true)]
pub fn take_parser_work() -> ParserWork {
    let (trials, recovery_memo_stores) = grammar::take_recovery_work();
    ParserWork {
        trials,
        recovery_memo_stores,
        syntax_memo_stores: grammar::take_syntax_memo_stores(),
    }
}

pub const SYNTAX_TRACE_FILTERS: &[&str] = &[
    "text",
    "statement",
    "subbridi",
    "selbri",
    "term",
    "sumti",
    "free modifier",
    "token",
    "rewind",
];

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
#[invariant(::ContainerOpen { opener, .. } => matches!(
    *opener,
    Cmavo::Lu | Cmavo::Tuhe | Cmavo::To
))]
#[invariant(::ContainerClose { closer, .. } => matches!(
    *closer,
    Cmavo::Lihu | Cmavo::Tuhu | Cmavo::Toi
))]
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

/// Normalize morphology words into the exact token stream consumed by syntax parsing.
#[requires(true)]
#[ensures(true)]
pub fn syntax_tokens(words: &[WordLike]) -> Vec<Token> {
    grammar::syntax_tokens(words)
}

/// Partition syntax tokens at formal top-level text boundaries.
///
/// Text containers are tracked structurally, so I and NIhO inside LU/LIhU,
/// TUhE/TUhU, or TO/TOI never split the surrounding text.
#[requires(true)]
#[ensures(ret.iter().all(|unit| unit.token_end <= tokens.len()))]
pub fn partition_syntax_text_units(
    tokens: &[Token],
    granularity: SyntaxTextUnitGranularity,
) -> Vec<SyntaxTextUnit> {
    let mut units = Vec::new();
    let mut unit_start = 0;
    let mut text_closers = Vec::new();
    for (index, token) in tokens.iter().enumerate() {
        if text_closers
            .last()
            .is_some_and(|closer| token.is_cmavo(*closer))
        {
            text_closers.pop();
            continue;
        }
        if let Some(closer) = token.cmavo().and_then(syntax_text_closer_for_opener) {
            text_closers.push(closer);
            continue;
        }
        if !text_closers.is_empty() {
            continue;
        }
        let split = token.is_selmaho(Selmaho::Niho)
            || (granularity == SyntaxTextUnitGranularity::Statement
                && token.is_cmavo(Cmavo::I)
                && unit_start < index);
        if !split {
            continue;
        }
        push_syntax_text_unit(&mut units, unit_start, index);
        unit_start = if token.is_selmaho(Selmaho::Niho) {
            index + 1
        } else {
            index
        };
    }
    push_syntax_text_unit(&mut units, unit_start, tokens.len());
    units
}

/// Return the formal boundary/container event sequence for one token slice.
///
/// Offsets are intentionally absent: callers compare this typed sequence while
/// separately proving exact word-stream flank equality.
#[requires(true)]
#[ensures(true)]
pub fn syntax_text_structure(tokens: &[Token]) -> Vec<SyntaxTextStructureEvent> {
    let mut events = Vec::new();
    let mut text_closers = Vec::new();
    for token in tokens {
        if let Some(closer) = token.cmavo() {
            if text_closers
                .last()
                .is_some_and(|expected| *expected == closer)
            {
                let depth = text_closers.len() - 1;
                text_closers.pop();
                events.push(new!(SyntaxTextStructureEvent::ContainerClose {
                    closer,
                    depth,
                    matched: true,
                }));
                continue;
            }
            if let Some(expected_closer) = syntax_text_closer_for_opener(closer) {
                let depth = text_closers.len();
                text_closers.push(expected_closer);
                events.push(new!(SyntaxTextStructureEvent::ContainerOpen {
                    opener: closer,
                    depth,
                }));
                continue;
            }
            if matches!(closer, Cmavo::Lihu | Cmavo::Tuhu | Cmavo::Toi) {
                events.push(new!(SyntaxTextStructureEvent::ContainerClose {
                    closer,
                    depth: text_closers.len(),
                    matched: false,
                }));
                continue;
            }
        }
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
                depth: text_closers.len(),
            }));
        }
    }
    events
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

#[requires(true)]
#[ensures(ret == match opener {
    Cmavo::Lu => Some(Cmavo::Lihu),
    Cmavo::Tuhe => Some(Cmavo::Tuhu),
    Cmavo::To => Some(Cmavo::Toi),
    _ => None,
})]
fn syntax_text_closer_for_opener(opener: Cmavo) -> Option<Cmavo> {
    match opener {
        Cmavo::Lu => Some(Cmavo::Lihu),
        Cmavo::Tuhe => Some(Cmavo::Tuhu),
        Cmavo::To => Some(Cmavo::Toi),
        _ => None,
    }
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
    fn visit_recovered_error<E: jbotci_tree::RecoveryItemState + Serialize>(
        &mut self,
        item: &'tree E,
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
        data!(SyntaxRecoveryParse::Interrupted) => true,
    }
}

#[requires(true)]
#[ensures(true)]
fn is_indicator_word(word: &Word) -> bool {
    word.cmavo().is_some_and(|cmavo| {
        cmavo.is_selmaho(Selmaho::Ui) || cmavo.is_selmaho(Selmaho::Cai) || cmavo == Cmavo::Y
    })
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
#[expensive_invariant(recovered_syntax_error_indices_in_range(&parse_tree, errors.len()))]
#[derive(Debug, Clone)]
pub struct RecoveredSyntaxParse {
    pub parse_tree: Box<generated_model::recovered::TextSyntax>,
    pub errors: Vec<SyntaxError>,
    pub warnings: Vec<SyntaxWarning>,
}

#[derive(Debug, Clone)]
#[invariant(true)]
pub struct RecoveredSyntaxParseAttempt {
    /// `Err(SyntaxError::Interrupted)` when the flag stopped the parse.
    /// A tree API cannot invent a recovered tree for that outcome.
    pub result: Result<RecoveredSyntaxParse, SyntaxError>,
    pub trace: Option<TraceReport>,
}

#[invariant(::Valid => parse.warnings.iter().all(|warning| !warning.anchor.source_spans().is_empty()))]
#[invariant(::Recovered => !parse.errors.is_empty())]
#[invariant(::Interrupted => true)]
#[derive(Debug, Clone)]
pub enum SyntaxRecoveryParse {
    Valid {
        parse: SyntaxParse,
    },
    Recovered {
        parse: RecoveredSyntaxParse,
    },
    /// The cancellation flag stopped the parse. There is no tree and no syntax error.
    Interrupted,
}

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

#[requires(true)]
#[ensures(true)]
fn recovered_syntax_error_indices_in_range(
    parse_tree: &generated_model::recovered::TextSyntax,
    error_count: usize,
) -> bool {
    let mut visitor = RecoveredSyntaxErrorIndexVisitor {
        error_count,
        indices_in_range: true,
    };
    generated_model::recovered::TreeNode::visit_in_order(parse_tree, &mut visitor);
    visitor.indices_in_range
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
    fn visit_recovered_error<E: jbotci_tree::RecoveryItemState + Serialize>(
        &mut self,
        item: &'tree E,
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
#[invariant(true)]
#[invariant(::Parse => true)]
#[invariant(::Interrupted => true)]
pub enum SyntaxError {
    #[error("syntax parsing is not implemented yet")]
    NotImplemented,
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
        match self {
            Self::NotImplemented => {
                let span = source_span_from_byte_offsets(source_id, source, 0, 0)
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
            Self::Parse {
                kind,
                byte_start,
                byte_end,
                reason,
                expected,
                expectations,
                contexts,
            } => {
                let span = source_span_from_byte_offsets(
                    source_id.clone(),
                    source,
                    *byte_start,
                    *byte_end,
                )
                .expect("syntax errors store offsets derived from the same source text");
                let mut labels = vec![DiagnosticLabel::new(span, reason.clone(), true)];
                for context in contexts {
                    let context_span = source_span_from_byte_offsets(
                        source_id.clone(),
                        source,
                        context.byte_start,
                        context.byte_end,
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
                let span = source_span_from_byte_offsets(source_id, source, 0, 0)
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

#[requires(true)]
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
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ContinuationError {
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
    pub fn to_diagnostic(&self, source_id: Option<SourceId>, source: &str) -> Diagnostic {
        let (byte_start, byte_end) = warning_byte_selection(self);
        let span = source_span_from_byte_offsets(source_id, source, byte_start, byte_end)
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
    let mut spans = warning.anchor.source_spans();
    spans.sort_by_key(|span| span.byte_start);
    let Some(first) = spans.first() else {
        return (0, 0);
    };
    let last = spans.last().expect("first span exists");
    (first.byte_start, last.byte_end)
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
#[ensures(!ret.source_label.is_empty())]
pub fn syntax_warning_display(
    source_label: &str,
    source: &str,
    words: &[Token],
    warning: &SyntaxWarning,
) -> SyntaxWarningDisplay {
    let (selection_start, selection_length) = warning_selection(warning);
    let (line, column) = char_offset_to_line_column(source, selection_start);
    let experimental_cmavo = experimental_cmavo_text(warning);
    let message = warning_message(warning);
    new!(SyntaxWarningDisplay {
        source_label: source_label.to_owned(),
        kind: warning.kind,
        message: message,
        line: line,
        column: column,
        selection_start: selection_start,
        selection_length: selection_length,
        experimental_cmavo: experimental_cmavo,
        context: warning_context(words, warning.anchor_index),
    })
}

#[requires(true)]
#[ensures(ret.0 >= 1 && ret.1 >= 1)]
fn char_offset_to_line_column(source: &str, char_offset: usize) -> (usize, usize) {
    let mut line = 1usize;
    let mut column = 1usize;
    for (index, ch) in source.chars().enumerate() {
        if index == char_offset {
            break;
        }
        if ch == '\n' {
            line += 1;
            column = 1;
        } else {
            column += 1;
        }
    }
    (line, column)
}

#[requires(true)]
#[ensures(true)]
fn warning_selection(warning: &SyntaxWarning) -> (usize, usize) {
    let mut spans = warning.anchor.source_spans();
    spans.sort_by_key(|span| span.char_start);
    let Some(first) = spans.first() else {
        return (0, 0);
    };
    let last = spans.last().expect("first span exists");
    (
        first.char_start,
        last.char_end.saturating_sub(first.char_start),
    )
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
    Err(error) => matches!(error, SyntaxError::Interrupted),
})]
pub fn parse_syntax_tree_recovered_with_source_and_options(
    words: &[WordLike],
    source: &str,
    options: &ParseOptions,
) -> Result<RecoveredSyntaxParse, SyntaxError> {
    parse_syntax_tree_recovered_with_source_and_options_attempt(words, source, options).result
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(match &ret.result {
    Ok(recovered) => {
        recovered.errors.is_empty() == recovered_syntax_tree_has_no_error_slots(&recovered.parse_tree)
            && recovered_syntax_parse_conserves_word_spans(words, recovered)
    }
    Err(error) => matches!(error, SyntaxError::Interrupted),
})]
pub fn parse_syntax_tree_recovered_with_source_and_options_attempt(
    words: &[WordLike],
    source: &str,
    options: &ParseOptions,
) -> RecoveredSyntaxParseAttempt {
    grammar::parse_recovered_generated_model_syntax_tree_with_source_attempt(
        words,
        Some(source),
        options,
    )
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(syntax_recovery_parse_conserves_word_spans(words, &ret.result))]
pub fn parse_syntax_tree_with_recovery_with_source_and_options_attempt(
    words: &[WordLike],
    source: &str,
    options: &ParseOptions,
) -> SyntaxRecoveryParseAttempt {
    parse_syntax_entry_with_recovery_with_source_and_options_attempt(
        SyntaxParseEntry::Text,
        words,
        source,
        options,
    )
}

/// Parse `words` from the grammar rule `entry`, strictly and then with recovery, as
/// [`parse_syntax_tree_with_recovery_with_source_and_options_attempt`] does for a text.
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(syntax_recovery_parse_conserves_word_spans(words, &ret.result))]
pub fn parse_syntax_entry_with_recovery_with_source_and_options_attempt(
    entry: SyntaxParseEntry,
    words: &[WordLike],
    source: &str,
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

/// Parse an already-normalized syntax-token slice with recovery.
///
/// This preserves attached BAhE and indicator structure when a recovered tree
/// reparses a skipped token run. Callers starting from morphology words should
/// use [`parse_syntax_tree_with_recovery_with_source_and_options_attempt`].
#[requires(true)]
#[ensures(true)]
pub fn parse_syntax_tokens_with_recovery_with_source_and_options_attempt(
    tokens: &[Token],
    source: &str,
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

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    #[allow(unused_imports)]
    use bityzba::{data, ensures, expensive_requires, new, requires};
    use jbotci_morphology::WordLikeData;

    use super::*;
    use crate::tree::SyntaxRecoveryItemData;

    #[requires(true)]
    #[ensures(true)]
    fn formal_tokens(source: &str) -> Vec<Token> {
        let words = jbotci_morphology::segment_words_with_modifiers(source)
            .expect("formal-boundary fixture has valid morphology");
        syntax_tokens(&words)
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
        let paragraphs = partition_syntax_text_units(&tokens, SyntaxTextUnitGranularity::Paragraph);
        assert_eq!(paragraphs.len(), 3);

        let structure = syntax_text_structure(&tokens);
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
            partition_syntax_text_units(&quoted_i, SyntaxTextUnitGranularity::Statement).len(),
            2,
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
        for source in ["mi klama le bar", "mí klama le bar"] {
            let segmentation = jbotci_morphology::segment_words_with_modifiers_recovered(source);
            let words = segmentation.into_data().words;
            let expectations = expected_continuations(&words, &ParseOptions::default())
                .expect("complete grammar query");
            assert!(!expectations.is_empty(), "{source}");
        }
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
        // Regression for #1089 round 6: with the sensitivity reasons split
        // the wrong way, traced recovery reclassified trial memo entries
        // and these connective inputs did not finish in 60 seconds; on
        // main each takes well under a second.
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
            let started = std::time::Instant::now();
            let traced = parse_syntax_tree_recovered_with_source_and_options(
                &words,
                source,
                &traced_options,
            )
            .expect("traced recovered parse");
            assert!(
                started.elapsed() < std::time::Duration::from_secs(60),
                "{source} took {:?}",
                started.elapsed(),
            );
            let untraced = parse_syntax_tree_recovered_with_source_and_options(
                &words,
                source,
                &ParseOptions::default(),
            )
            .expect("untraced recovered parse");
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
        let traced_options = ParseOptions::default().with_trace_options(TraceOptions::enabled(
            TraceLevel::Top,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        let mut words =
            jbotci_morphology::segment_words_with_modifiers("mi klama").expect("valid words");
        words.extend(jbotci_morphology::segment_words_with_modifiers("do").expect("valid words"));
        // Drive the generated attempt directly: the public `SyntaxParse`
        // wrapper's expensive invariant requires ordered source
        // attribution, which an unordered slice cannot satisfy, while the
        // trace itself is well-defined for it.
        let tokens = grammar::syntax_tokens(&words);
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
    fn generated_elidable_terminators_drive_absent_field_lookup() {
        let mut seen = BTreeSet::new();
        for terminator in generated_model::GENERATED_MODEL_ELIDABLE_TERMINATORS {
            assert!(
                seen.insert(terminator.field),
                "duplicate elidable terminator field {:?}",
                terminator.field
            );
            assert_eq!(
                elidable_terminator_for_absent_field_ref(jbotci_tree::FieldRef::new(
                    Some(terminator.field),
                    0,
                    false,
                )),
                Some(terminator.cmavo)
            );
        }

        assert_eq!(
            elidable_terminator_for_absent_field_ref(jbotci_tree::FieldRef::new(
                Some("kuhoi"),
                0,
                false,
            )),
            Some(Cmavo::Kuhoi)
        );
        assert_eq!(
            elidable_terminator_for_absent_field_ref(jbotci_tree::FieldRef::new(
                Some("liau"),
                0,
                false,
            )),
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

        let attempt = parse_syntax_tree_with_recovery_with_source_and_options_attempt(
            &words, source, &options,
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

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_syntax_quote_internal_error_terminates() {
        let source = "lu mi ku i do li'u i mi klama".to_owned();
        let (sender, receiver) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            let probe = recovered_syntax_probe(&source);
            let _ = sender.send(probe);
        });

        // The 10 s figure detects a hang. It is not a speed budget.
        // It applies to both profiles.
        let probe = receiver
            .recv_timeout(std::time::Duration::from_secs(10))
            .expect("recovered syntax parse should terminate for quote-contained syntax errors");
        assert_eq!(probe.error_byte_starts.len(), 1);
        assert_eq!(
            probe.valid_tokens,
            ["lu", "mi", "i", "do", "li'u", "i", "mi", "kláma"]
        );
        assert_eq!(probe.recovery_spans, [(6, 8)]);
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

    /// Nested syntax and the cadga sentence stay on the default test stack.
    ///
    /// The thread is the libtest thread. A debug build and a release build both
    /// parse 32, 128, and 512 copies. Strict cadga returns an error. Recovered
    /// cadga returns a tree.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_syntax_parses_on_the_default_test_stack() {
        for copies in [32usize, 128, 512] {
            let mut source = String::from("mi klama ");
            for _ in 0..copies {
                source.push_str("lo nu mi klama ");
            }
            source.push_str("ku");
            let words = jbotci_morphology::segment_words_with_modifiers(&source)
                .expect("nested input has valid morphology");
            parse_syntax_tree(&words).expect("strict nested parse returns a tree");
            let recovered = parse_syntax_tree_recovered_with_source_and_options(
                &words,
                &source,
                &ParseOptions::default(),
            )
            .expect("recovered nested parse returns a tree");
            assert_eq!(
                jbotci_tree::RecoveredFieldState::recovery_error_slots(
                    recovered.parse_tree.as_ref()
                ),
                0,
                "a valid nested recovered tree reports zero error slots"
            );
            assert_eq!(
                jbotci_tree::RecoveredFieldState::missing_error_slots(
                    recovered.parse_tree.as_ref()
                ),
                0,
                "a valid nested recovered tree reports zero missing slots"
            );
            assert_eq!(
                jbotci_tree::RecoveredFieldState::invalid_error_slots(
                    recovered.parse_tree.as_ref()
                ),
                0,
                "a valid nested recovered tree reports zero invalid slots"
            );
        }
        let cadga = "cadga fa lo nu ro lo prenu goi ko'a cu troci lo nu ko'a tarti lo lo ka ce'u xendo ije cnikansa ro lo jmive kei ta'i lo racli";
        let words = jbotci_morphology::segment_words_with_modifiers(cadga)
            .expect("cadga input has valid morphology");
        assert!(
            parse_syntax_tree(&words).is_err(),
            "strict cadga parse returns an error"
        );
        parse_syntax_tree_recovered_with_source_and_options(
            &words,
            cadga,
            &ParseOptions::default(),
        )
        .expect("recovered cadga parse returns a tree");
    }

    /// A 512-deep recovered sumti reports its error slots on the default test stack.
    ///
    /// The thread is the libtest thread. Each layer is one recovered sumti. The
    /// layer holds one missing child and one grouped tail, and the tail holds the
    /// next layer. The innermost node is a missing sumti. The valid nested test
    /// parses the same depth. A parsed error on that sentence spends its time in
    /// recovery.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_recovered_syntax_counts_error_slots_on_the_default_test_stack() {
        let sumti = deep_recovered_sumti(512);
        let slots = jbotci_tree::RecoveredFieldState::recovery_error_slots(&sumti);
        let missing = jbotci_tree::RecoveredFieldState::missing_error_slots(&sumti);
        let invalid = jbotci_tree::RecoveredFieldState::invalid_error_slots(&sumti);
        let unconsumed = jbotci_tree::RecoveredFieldState::unconsumed_missing_error_slots(&sumti);
        assert!(
            slots >= 1,
            "the innermost missing sumti occupies at least one slot"
        );
        assert_eq!(
            invalid,
            slots.saturating_sub(missing),
            "invalid slots are the error slots that are not missing"
        );
        assert_eq!(unconsumed, missing);
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_sumti_item() -> SyntaxRecoveryItem {
        let span =
            source_span_from_byte_offsets(None, "", 0, 0).expect("valid zero-width source span");
        new!(SyntaxRecoveryItem::MissingRequiredField {
            error_index: 0,
            span: std::sync::Arc::new(span),
            expected: "sumti".to_owned(),
        })
    }

    #[requires(!text.is_empty())]
    #[ensures(true)]
    fn one_syntax_token(text: &str) -> Token {
        let words =
            jbotci_morphology::segment_words_with_modifiers(text).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let [token] = tokens.as_slice() else {
            panic!("text must be exactly one word");
        };
        token.clone()
    }

    /// One more recovered sumti around `inner`. The new layer has its own missing child.
    #[requires(true)]
    #[ensures(true)]
    fn wrap_deep_recovered_sumti(
        inner: generated_model::recovered::SumtiSyntax,
        missing: &SyntaxRecoveryItem,
        connective_word: &Token,
        group_word: &Token,
    ) -> generated_model::recovered::SumtiSyntax {
        let connective = generated_model::recovered::SumtiConnectiveSyntax::EkConnective(
            std::sync::Arc::new(generated_model::recovered::Recovered::valid(
                generated_model::recovered::EkConnectiveSyntax {
                    na: None,
                    se: None,
                    a: generated_model::recovered::WithFreeModifiers {
                        value: generated_model::recovered::Recovered::valid(
                            connective_word.clone(),
                        ),
                        free_modifiers: Vec::new(),
                    },
                    nai: None,
                },
            )),
        );
        let tail = generated_model::recovered::GroupedSumtiTailSyntax {
            connective: std::sync::Arc::new(generated_model::recovered::Recovered::valid(
                connective,
            )),
            tense_modal: None,
            ke: generated_model::recovered::WithFreeModifiers {
                value: generated_model::recovered::Recovered::valid(group_word.clone()),
                free_modifiers: Vec::new(),
            },
            inner_sumti: std::sync::Arc::new(generated_model::recovered::Recovered::valid(inner)),
            kehe: None,
        };
        generated_model::recovered::SumtiSyntax {
            base_sumti: std::sync::Arc::new(generated_model::recovered::Recovered::valid(
                generated_model::recovered::SumtiGroupedSyntax {
                    leading_sumti: std::sync::Arc::new(
                        generated_model::recovered::Recovered::Error(missing.clone()),
                    ),
                    grouped_tail: Some(std::sync::Arc::new(
                        generated_model::recovered::Recovered::valid(tail),
                    )),
                },
            )),
            vuho_attachment: None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn deep_recovered_sumti(layers: usize) -> generated_model::recovered::SumtiSyntax {
        let missing = missing_sumti_item();
        let connective_word = one_syntax_token(".e");
        let group_word = one_syntax_token("ke");
        let mut sumti = generated_model::recovered::SumtiSyntax {
            base_sumti: std::sync::Arc::new(generated_model::recovered::Recovered::Error(
                missing.clone(),
            )),
            vuho_attachment: None,
        };
        for _ in 0..layers {
            sumti = wrap_deep_recovered_sumti(sumti, &missing, &connective_word, &group_word);
        }
        sumti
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
        fn visit_recovered_error<E>(&mut self, item: &'tree E)
        where
            E: jbotci_tree::RecoveryItemState + serde::Serialize,
        {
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

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_bu_zei_and_ui_inputs_parse_and_drop_on_2_mib_stack() {
        let handle = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let time_limit = std::time::Duration::from_secs(30);
                for (label, source) in [
                    ("20k bu", format!("a{} klama", " bu".repeat(20_000))),
                    (
                        "20k zei broda",
                        format!("mi broda{}", " zei broda".repeat(20_000)),
                    ),
                    ("20k ui", format!("mi{} klama", " ui".repeat(20_000))),
                ] {
                    let started = std::time::Instant::now();
                    let words = jbotci_morphology::segment_words_with_modifiers(&source)
                        .unwrap_or_else(|error| panic!("{label}: morphology failed: {error}"));
                    let strict = parse_syntax_tree_with_source_and_options(
                        &words,
                        &source,
                        &ParseOptions::default(),
                    )
                    .unwrap_or_else(|error| panic!("{label}: strict parse failed: {error:?}"));
                    let cloned_tree = strict.parse_tree.clone();
                    assert_eq!(strict.parse_tree, cloned_tree, "{label}");
                    let debug_text = format!("{:?}", strict.parse_tree);
                    assert!(!debug_text.is_empty(), "{label}");
                    drop(cloned_tree);
                    drop(strict);

                    let recovered = parse_syntax_tree_recovered_with_source_and_options(
                        &words,
                        &source,
                        &ParseOptions::default(),
                    )
                    .unwrap_or_else(|error| panic!("{label}: recovered parse failed: {error:?}"));
                    assert!(recovered.errors.is_empty(), "{label}");
                    let cloned_recovered = recovered.parse_tree.clone();
                    assert_eq!(recovered.parse_tree, cloned_recovered, "{label}");
                    drop(cloned_recovered);
                    drop(recovered);
                    drop(words);

                    let elapsed = started.elapsed();
                    assert!(
                        elapsed < time_limit,
                        "{label} took {elapsed:?}, exceeding {time_limit:?}"
                    );
                }
            })
            .expect("spawn 2 MiB thread");
        handle
            .join()
            .expect("2 MiB thread completed 20k bu/zei/ui parses and drops without stack overflow");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_with_indicators_and_with_free_modifiers_survive_2_mib_stack() {
        #[requires(true)]
        #[ensures(true)]
        fn assert_traits<T: std::fmt::Debug + Clone + PartialEq + Eq>() {}
        assert_traits::<tree::WithIndicators<WordLike>>();
        assert_traits::<tree::WithIndicatorsData<WordLike>>();
        assert_traits::<tree::WithFreeModifiers<tree::Token, tree::Token>>();

        let handle = std::thread::Builder::new()
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                let started = std::time::Instant::now();
                let words = jbotci_morphology::segment_words_with_modifiers("mi ui ba'e")
                    .expect("valid morphology");
                let base_word = words[0].clone();
                let ui = words[1].bare_word().expect("ui word").clone();
                let bahe = words[2].bare_word().expect("ba'e word").clone();

                let mut token = tree::Token::bare(base_word);
                for _ in 0..20_000 {
                    token = tree::Token::with_indicator(token, ui.clone(), None);
                }
                let build_elapsed = started.elapsed();
                assert!(
                    build_elapsed < std::time::Duration::from_secs(10),
                    "20k indicator attachment took {build_elapsed:?} (must stay linear)"
                );

                assert_eq!(
                    token.core_word().bare_word().unwrap().phonemes().as_str(),
                    "mi"
                );
                assert_eq!(token.source_spans().len(), 20_001);
                let expected_prefix = format!("{}-{ui}", words[0]);
                let display = token.to_string();
                assert!(
                    display.starts_with(&expected_prefix),
                    "expected prefix {expected_prefix:?}, got {:?}",
                    &display[..display.len().min(40)]
                );
                let debug_text = format!("{token:?}");
                assert!(debug_text.starts_with("WithIndicator {"));

                let cloned = token.clone();
                assert_eq!(token, cloned);
                assert_eq!(token.as_indicators(), cloned.as_indicators());
                assert_eq!(
                    token.as_indicators().as_data(),
                    cloned.as_indicators().as_data()
                );

                let emphasized = token.with_prepended_bahe(bahe);
                assert_eq!(emphasized.source_spans().len(), 20_002);
                drop(emphasized);

                let wrapped = tree::WithFreeModifiers::new(token, vec![cloned]);
                let wrapped_clone = wrapped.clone();
                assert_eq!(wrapped, wrapped_clone);
                let wrapped_debug = format!("{wrapped:?}");
                assert!(wrapped_debug.starts_with("WithFreeModifiers {"));
                drop(wrapped_clone);
                drop(wrapped);
            })
            .expect("spawn 2 MiB thread");
        handle
            .join()
            .expect("2 MiB thread completed deep WithIndicators/WithFreeModifiers test");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_generated_model_serde_survives_2_mib_stack() {
        let handle = std::thread::Builder::new()
            .name("syntax-serde-2mib".to_owned())
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                // 1. Strict + recovered serde on 2,000 nested `lu ... li'u` quotes.
                let depth = 2_000usize;
                let mut input = String::with_capacity(depth * 8 + 8);
                for _ in 0..depth {
                    input.push_str("lu ");
                }
                input.push_str("mi klama");
                for _ in 0..depth {
                    input.push_str(" li'u");
                }

                let quote_words = jbotci_morphology::segment_words_with_modifiers(&input)
                    .expect("2,000 nested lu...li'u quotes segment");
                let strict = parse_syntax_tree_with_source_and_options(
                    &quote_words,
                    &input,
                    &ParseOptions::default(),
                )
                .expect("2,000 nested lu...li'u quotes parse strictly");
                let strict_json = serde_json::to_string(&strict.parse_tree)
                    .expect("strict generated model serializes on 2 MiB stack");
                assert!(!strict_json.is_empty());
                drop(strict_json);

                let recovered_tree = crate::generated_model::recovered::TextSyntax::from_valid(
                    *strict.into_data().parse_tree,
                );
                let recovered_json = serde_json::to_string(&recovered_tree)
                    .expect("recovered generated model serializes on 2 MiB stack");
                let decoded_recovered: crate::generated_model::recovered::TextSyntax =
                    jbotci_tree::deserialize_json_str(&recovered_json)
                        .expect("recovered generated model deserializes on 2 MiB stack");
                assert_eq!(decoded_recovered, recovered_tree);
                drop(decoded_recovered);
                drop(recovered_json);
                drop(recovered_tree);
                drop(quote_words);

                // 2. Direct `SyntaxRecoveryItem::SkippedTokens` with deep `bu` and
                // `ui` tokens in strict source order round-trips without `#[serde(tag)]`
                // Content buffering.
                let deep_bu_ui_input = format!("a{}{}", " bu".repeat(4_000), " ui".repeat(4_000));
                let words = jbotci_morphology::segment_words_with_modifiers(&deep_bu_ui_input)
                    .expect("deep bu+ui segments");
                assert_eq!(words.len(), 4_001);
                let mut token = tree::Token::bare(words[0].clone());
                for indicator_word in &words[1..] {
                    let ui = indicator_word.bare_word().expect("ui word").clone();
                    token = tree::Token::with_indicator(token, ui, None);
                }
                let item = new!(tree::SyntaxRecoveryItem::SkippedTokens {
                    error_index: 0,
                    tokens: vec1::vec1![token],
                });
                let item_json = serde_json::to_string(&item)
                    .expect("deep SyntaxRecoveryItem serializes on 2 MiB stack");
                let decoded_item: tree::SyntaxRecoveryItem =
                    jbotci_tree::deserialize_json_str(&item_json)
                        .expect("deep SyntaxRecoveryItem deserializes on 2 MiB stack");
                assert_eq!(decoded_item, item);
                drop(decoded_item);
                drop(item);
                drop(words);
            })
            .expect("spawn 2 MiB syntax serde thread");
        handle
            .join()
            .expect("2 MiB syntax serde thread completed without stack overflow");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn omitted_option_fields_decode_as_none_for_with_indicator_and_recovered_models() {
        // 1. A `WithIndicator` object with no `"nai"` key decodes with `nai: None`,
        // matching serde's derived `Deserialize` on main.
        let words =
            jbotci_morphology::segment_words_with_modifiers("mi ui").expect("mi ui segments");
        assert_eq!(words.len(), 2);
        let ui = words[1].bare_word().expect("ui word").clone();
        let token = tree::Token::with_indicator(tree::Token::bare(words[0].clone()), ui, None);
        let mut value = serde_json::to_value(token.as_indicators()).expect("serialize indicator");
        let indicator_obj = value
            .as_object_mut()
            .and_then(|map| map.get_mut("WithIndicator"))
            .and_then(serde_json::Value::as_object_mut)
            .expect("WithIndicator object");
        assert!(indicator_obj.remove("nai").is_some());
        let without_nai = serde_json::to_string(&value).expect("serialize without nai");
        let decoded_indicator: tree::WithIndicators<jbotci_morphology::WordLike> =
            jbotci_tree::deserialize_json_str(&without_nai)
                .expect("WithIndicator without nai key decodes as None");
        assert_eq!(&decoded_indicator, token.as_indicators());

        // 2. A generated recovered syntax node with an omitted `Option` field decodes
        // with `None`, matching derived `Deserialize` on main.
        let sentence_words =
            jbotci_morphology::segment_words_with_modifiers("mi klama").expect("mi klama segments");
        let parsed = parse_syntax_tree(&sentence_words).expect("mi klama parses");
        let recovered = crate::generated_model::recovered::TextSyntax::from_valid(
            *parsed.into_data().parse_tree,
        );
        let mut tree_value = serde_json::to_value(&recovered).expect("serialize recovered tree");
        let obj = tree_value.as_object_mut().expect("TextSyntax JSON object");
        let mut removed_null_field = false;
        let null_keys: Vec<String> = obj
            .iter()
            .filter_map(|(key, value)| value.is_null().then(|| key.clone()))
            .collect();
        for key in null_keys {
            obj.remove(&key);
            removed_null_field = true;
        }
        assert!(
            removed_null_field,
            "TextSyntax should have at least one None Option field to omit"
        );
        let omitted_json = serde_json::to_string(&tree_value).expect("serialize omitted fields");
        let decoded_tree: crate::generated_model::recovered::TextSyntax =
            jbotci_tree::deserialize_json_str(&omitted_json)
                .expect("recovered TextSyntax with omitted Option fields decodes as None");
        assert_eq!(decoded_tree, recovered);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_recovery_item_decoder_matches_main_derived_tagged_enum() {
        #[invariant(true)]
        #[invariant(::SkippedTokens { .. } => true)]
        #[invariant(::MissingRequiredField { .. } => true)]
        #[derive(Debug, PartialEq, Eq, serde::Deserialize)]
        #[serde(tag = "kind", rename_all = "kebab-case")]
        enum MainDerivedSyntaxRecoveryItemData {
            SkippedTokens {
                error_index: usize,
                tokens: vec1::Vec1<tree::Token>,
            },
            MissingRequiredField {
                error_index: usize,
                span: std::sync::Arc<jbotci_source::SourceSpan>,
                expected: String,
            },
        }

        #[requires(true)]
        #[ensures(true)]
        fn into_item(value: MainDerivedSyntaxRecoveryItemData) -> Option<tree::SyntaxRecoveryItem> {
            let data = match value {
                MainDerivedSyntaxRecoveryItemData::SkippedTokens {
                    error_index,
                    tokens,
                } => tree::SyntaxRecoveryItemData::SkippedTokens {
                    error_index,
                    tokens,
                },
                MainDerivedSyntaxRecoveryItemData::MissingRequiredField {
                    error_index,
                    span,
                    expected,
                } => tree::SyntaxRecoveryItemData::MissingRequiredField {
                    error_index,
                    span,
                    expected,
                },
            };
            tree::SyntaxRecoveryItem::try_from_data(data).ok()
        }

        let empty_span = jbotci_source::SourceSpan::new(None, 0, 0, 0, 0).expect("empty span");
        let span_json = serde_json::to_string(&empty_span).expect("span json");
        let words = jbotci_morphology::segment_words_with_modifiers("mi").expect("mi");
        let token = tree::Token::bare(words[0].clone());
        let tokens_json = serde_json::to_string(&vec![token]).expect("tokens json");
        let ui_tokens = crate::tokenize_syntax_words(
            &jbotci_morphology::segment_words_with_modifiers("mi ui").expect("mi ui"),
        )
        .expect("mi ui tokens");
        let ui_tokens_json = serde_json::to_string(&ui_tokens).expect("ui tokens json");
        let ui_tokens_dup_json = ui_tokens_json.replacen(
            r#""indicator_bahe":[]"#,
            r#""indicator_bahe":[],"indicator_bahe":[]"#,
            1,
        );
        assert_ne!(ui_tokens_json, ui_tokens_dup_json);
        let plain_token_json =
            serde_json::to_string(&tree::Token::bare(words[0].clone())).expect("plain token json");
        let inner_plain = plain_token_json
            .strip_prefix('{')
            .and_then(|rest| rest.strip_suffix('}'))
            .expect("externally tagged Plain object");
        let dup_enum_tokens_json = format!("[{{{inner_plain},{inner_plain}}}]");

        let cases = vec![
            // Wrong-variant empty `tokens: []` on MissingRequiredField after tag (Astra finding 3).
            format!(
                r#"{{"kind":"missing-required-field","error_index":0,"span":{span_json},"expected":"selbri","tokens":[]}}"#
            ),
            // Wrong-variant wrong-type and duplicate `tokens` before tag.
            format!(
                r#"{{"tokens":[],"tokens":0,"span":{span_json},"expected":"selbri","error_index":0,"kind":"missing-required-field"}}"#
            ),
            // Wrong-variant wrong-type `span`/`expected` on SkippedTokens before and after tag.
            format!(
                r#"{{"span":123,"expected":false,"expected":true,"tokens":{tokens_json},"error_index":1,"kind":"skipped-tokens"}}"#
            ),
            format!(
                r#"{{"kind":"skipped-tokens","error_index":1,"tokens":{tokens_json},"span":"bad","expected":0}}"#
            ),
            // Duplicate selected-variant fields before, straddling, and after tag -> Err.
            format!(
                r#"{{"error_index":0,"error_index":1,"span":{span_json},"expected":"selbri","kind":"missing-required-field"}}"#
            ),
            format!(
                r#"{{"error_index":0,"kind":"missing-required-field","error_index":1,"span":{span_json},"expected":"selbri"}}"#
            ),
            format!(
                r#"{{"kind":"skipped-tokens","error_index":0,"tokens":{tokens_json},"tokens":{tokens_json}}}"#
            ),
            // Duplicate or unknown tag -> Err.
            format!(
                r#"{{"kind":"missing-required-field","kind":"missing-required-field","error_index":0,"span":{span_json},"expected":"selbri"}}"#
            ),
            format!(
                r#"{{"kind":"unknown","error_index":0,"span":{span_json},"expected":"selbri"}}"#
            ),
            format!(r#"{{"error_index":0,"span":{span_json},"expected":"selbri"}}"#),
            // Nested duplicate in buffered `span`, both tag orders -> Err.
            String::from(
                r#"{"span":{"byte_start":0,"byte_start":0,"byte_end":0,"char_start":0,"char_end":0},"error_index":0,"expected":"selbri","kind":"missing-required-field"}"#,
            ),
            String::from(
                r#"{"kind":"missing-required-field","span":{"byte_start":0,"byte_start":0,"byte_end":0,"char_start":0,"char_end":0},"error_index":0,"expected":"selbri"}"#,
            ),
            // Valid verbose `span` without duplicate succeeds in both tag orders.
            String::from(
                r#"{"span":{"byte_start":0,"byte_end":0,"char_start":0,"char_end":0},"error_index":0,"expected":"selbri","kind":"missing-required-field"}"#,
            ),
            String::from(
                r#"{"kind":"missing-required-field","span":{"byte_start":0,"byte_end":0,"char_start":0,"char_end":0},"error_index":0,"expected":"selbri"}"#,
            ),
            // Valid `WithIndicator` token vs nested duplicate `indicator_bahe` and duplicate
            // externally-tagged `Plain` key in buffered `tokens`, both tag orders.
            format!(r#"{{"tokens":{ui_tokens_json},"error_index":1,"kind":"skipped-tokens"}}"#),
            format!(r#"{{"kind":"skipped-tokens","tokens":{ui_tokens_json},"error_index":1}}"#),
            format!(r#"{{"tokens":{ui_tokens_dup_json},"error_index":1,"kind":"skipped-tokens"}}"#),
            format!(r#"{{"kind":"skipped-tokens","tokens":{ui_tokens_dup_json},"error_index":1}}"#),
            format!(
                r#"{{"tokens":{dup_enum_tokens_json},"error_index":1,"kind":"skipped-tokens"}}"#
            ),
            format!(
                r#"{{"kind":"skipped-tokens","tokens":{dup_enum_tokens_json},"error_index":1}}"#
            ),
        ];

        for json in &cases {
            let actual = jbotci_tree::deserialize_json_str::<tree::SyntaxRecoveryItem>(json).ok();
            let expected =
                jbotci_tree::deserialize_json_str::<MainDerivedSyntaxRecoveryItemData>(json)
                    .ok()
                    .and_then(into_item);
            assert_eq!(
                actual, expected,
                "SyntaxRecoveryItem decoder diverged from main derived serde on {json}"
            );
        }

        // Deep wrong-variant `tokens` and deep nested duplicate error buffered before `kind`
        // both survive a 2 MiB stack.
        let handle = std::thread::Builder::new()
            .name("syntax-recovery-item-compat-2mib".to_owned())
            .stack_size(2 * 1024 * 1024)
            .spawn(move || {
                use jbotci_tree::RecoveryItemState as _;

                let deep = format!("{}null{}", "[".repeat(50_000), "]".repeat(50_000));
                let json = format!(
                    r#"{{"tokens":{deep},"error_index":0,"span":{span_json},"expected":"selbri","kind":"missing-required-field"}}"#
                );
                let decoded: tree::SyntaxRecoveryItem = jbotci_tree::deserialize_json_str(&json)
                    .expect("deep ignored wrong-variant tokens before kind decodes");
                assert_eq!(
                    decoded.recovery_item_kind(),
                    jbotci_tree::RecoveryItemKind::Missing
                );

                let deep_nested_dup = format!(
                    r#"{{"tokens":[{{"WithIndicator":{{"indicator_bahe":[],"indicator_bahe":{deep}}}}}],"error_index":0,"kind":"skipped-tokens"}}"#
                );
                assert!(
                    jbotci_tree::deserialize_json_str::<tree::SyntaxRecoveryItem>(&deep_nested_dup)
                        .is_err(),
                    "deep nested duplicate in buffered tokens must error and drop iteratively"
                );
            })
            .expect("spawn 2 MiB thread");
        handle
            .join()
            .expect("2 MiB syntax recovery item compatibility thread completed");
    }
}
