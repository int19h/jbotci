#[allow(unused_imports)]
use bityzba::{
    data, ensures, expensive_ensures, expensive_invariant, expensive_requires, invariant, new,
    requires,
};
use std::{
    any::Any,
    cell::{Cell, OnceCell, RefCell},
    collections::{HashMap, HashSet},
    fmt,
    marker::PhantomData,
    num::NonZeroUsize,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant},
};

use jbotci_diagnostics::{
    TraceEventKind, TraceLevel, TracePhase, TraceRecorder, TraceReplayOutcome, TraceReport,
};
use jbotci_dialect::DialectFeature;
use jbotci_interrupt::CancellationToken;
use jbotci_morphology::{
    Cmavo, Phonemes, Selmaho, SourceAttributionOrder, Word, WordKind, WordLike,
};
use jbotci_source::{ByteOffset, IndexedSource, SourceSpan};
use jbotci_tree::{RecoveryItemState, TreeVisitor};
use rustc_hash::{FxHashMap, FxHashSet};
use vec1::Vec1;

use crate::tree::{
    SyntaxRecoveryItem, SyntaxRecoveryItemData, TokenIdentity, TokenSourceAttributionOrder,
};
use crate::{
    ContinuationError, ExperimentalConstruct, ParseOptions, PreparedTokenOrderError,
    RecoveredSyntaxParse, RecoveredSyntaxParseAttempt, SyntaxError, SyntaxExpectation, SyntaxParse,
    SyntaxParseAttempt, SyntaxParseEntry, SyntaxRecoveryParse, SyntaxRecoveryParseAttempt,
    SyntaxRecoveryParseData, SyntaxWarning, Token, WithIndicators, WithIndicatorsData,
};

mod trace_filters;
pub(crate) use trace_filters::trace_filter_registry;
mod baseline_quantifier;
mod baseline_relative;
mod baseline_tag;
mod baseline_termset;
mod closing_words;
mod description_leading;
mod diagnostic_payload;
mod failure;
#[cfg(test)]
mod failure_tests;
mod generated;
mod generated_runtime;
mod link_payload;
mod location;
mod parse_error;
mod parser_core;
mod peho_forethought;
mod rank;
pub(crate) mod replacement;
mod sumti_operand_tier;
pub(crate) mod tokens;
use failure::{Failure, FailureData, MemoSite, StrictFailureMemo};
use generated::generated_model::{
    GeneratedParsedTextDetailedAttemptData, GeneratedRecoveredParsedTextAttemptData,
    GeneratedRecoveredTextRecognitionAttemptData,
};
use location::{CompletionCut, FailureSite, RuleInstance, TokenLocation};
use parse_error::{
    MovedRulePath, RulePath, RulePathData, SharedStack, SharedStackNode, SyntaxFound,
    SyntaxFoundData, SyntaxParseCustomKind, SyntaxParseError,
};
use parser_core::{Boxed, Checkpoint, Cursor, Inspector, MappedInput, SimpleSpan, Spanned};

#[doc(hidden)]
pub mod generated_model {
    pub use super::generated::generated_model::*;
}

type Span = SimpleSpan;
type SpannedToken = Spanned<Token, Span>;
type ParserInput<'tokens> = MappedInput<'tokens>;
type BoxedParser<'tokens, O> = Boxed<'tokens, O>;

// Candidate directives are already sorted by the spec's priority order. Keep
// the legacy bound and ordering intact for inputs that already recover. The
// fallback phase needs a wider search because only some owning-rule candidates
// encounter a natural stop before the declared failure position.
const LEGACY_RECOVERY_DIRECTIVE_TRIALS_PER_ERROR: usize = 8;
const MAX_NATURAL_STOP_DIRECTIVE_TRIALS_PER_ERROR: usize = 64;

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn issue_1180_test_options() -> ParseOptions {
    ParseOptions::default().with_cancellation(&CancellationToken::trip_after_checks(1_000_000))
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecoveryReachabilityKindTelemetry {
    pub exact_considered: u64,
    pub exact_run: u64,
    pub exact_skipped: u64,
    pub exact_wins: u64,
    pub natural_wins: u64,
    pub both_fail: u64,
    pub exact_run_rejected: u64,
    pub skip_verified_rejected: u64,
    pub skip_false_positive: u64,
    pub cap_retained_away: u64,
}

impl RecoveryReachabilityKindTelemetry {
    #[requires(true)]
    #[ensures(true)]
    pub fn add_assign(&mut self, other: Self) {
        self.exact_considered += other.exact_considered;
        self.exact_run += other.exact_run;
        self.exact_skipped += other.exact_skipped;
        self.exact_wins += other.exact_wins;
        self.natural_wins += other.natural_wins;
        self.both_fail += other.both_fail;
        self.exact_run_rejected += other.exact_run_rejected;
        self.skip_verified_rejected += other.skip_verified_rejected;
        self.skip_false_positive += other.skip_false_positive;
        self.cap_retained_away += other.cap_retained_away;
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RecoveryReachabilityTelemetry {
    pub local: RecoveryReachabilityKindTelemetry,
    pub boundary_resync: RecoveryReachabilityKindTelemetry,
}

impl RecoveryReachabilityTelemetry {
    #[requires(true)]
    #[ensures(true)]
    pub fn add_assign(&mut self, other: Self) {
        self.local.add_assign(other.local);
        self.boundary_resync.add_assign(other.boundary_resync);
    }
}

// Test-only reference mode: with memo lookups switched off, every caller evaluates a rule
// itself, so the recorded failures are by definition independent of which caller reached a
// rule first. Tests compare the memoized parse with it.
#[cfg(test)]
thread_local! {
    static SYNTAX_MEMO_LOOKUPS_DISABLED: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn without_syntax_memo_lookups<T>(operation: impl FnOnce() -> T) -> T {
    assert!(
        !SYNTAX_MEMO_LOOKUPS_DISABLED.with(|disabled| disabled.replace(true)),
        "memo lookups are switched off once at a time"
    );
    let result = operation();
    SYNTAX_MEMO_LOOKUPS_DISABLED.with(|disabled| disabled.set(false));
    result
}

/// One `rule_enter` early return, recorded test-only so a test can assert
/// that the trace holds exactly one matching replay event per return. The
/// `outcome` is the branch: a memoized success, a memoized failure, or the
/// in-progress recursion guard (#1168).
#[cfg(test)]
#[invariant(!rule.is_empty() && !label.is_empty() && byte_start <= byte_end)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct RuleEnterReturnRecord {
    pub rule: String,
    pub label: String,
    pub byte_start: usize,
    pub byte_end: usize,
    pub outcome: TraceReplayOutcome,
}

#[cfg(test)]
thread_local! {
    static RULE_ENTER_RETURNS: RefCell<Vec<RuleEnterReturnRecord>> =
        const { RefCell::new(Vec::new()) };
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn reset_rule_enter_returns() {
    RULE_ENTER_RETURNS.with(|records| records.borrow_mut().clear());
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn take_rule_enter_returns() -> Vec<RuleEnterReturnRecord> {
    RULE_ENTER_RETURNS.with(|records| std::mem::take(&mut *records.borrow_mut()))
}

#[cfg(test)]
thread_local! {
    static RULE_ENTER_STOPPED_RETURNS: Cell<usize> = const { Cell::new(0) };
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn reset_rule_enter_stopped_returns() {
    RULE_ENTER_STOPPED_RETURNS.with(|count| count.set(0));
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn take_rule_enter_stopped_returns() -> usize {
    RULE_ENTER_STOPPED_RETURNS.with(|count| count.replace(0))
}

#[cfg(test)]
thread_local! {
    static SUPPRESSED_REPLAY_RULE: RefCell<Option<String>> =
        const { RefCell::new(None) };
}

/// Test-only negative control for the exactness test (#1168): while a rule
/// is named here, `rule_enter` still records its early returns but the
/// emitter drops the replay event for that rule, so the exactness test must
/// fail. Pass `None` to clear.
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn set_replay_event_suppression(rule: Option<String>) {
    SUPPRESSED_REPLAY_RULE.with(|suppressed| *suppressed.borrow_mut() = rule);
}

#[requires(true)]
#[ensures(true)]
fn syntax_memo_lookups_disabled() -> bool {
    #[cfg(test)]
    {
        SYNTAX_MEMO_LOOKUPS_DISABLED.with(Cell::get)
    }
    #[cfg(not(test))]
    {
        false
    }
}

#[cfg(any(test, feature = "parser_work_counters"))]
thread_local! {
    static SYNTAX_SHARED_MEMO_LOOKUPS_DISABLED: Cell<bool> = const { Cell::new(false) };
}

#[cfg(feature = "parser_work_counters")]
thread_local! {
    static FORCE_RECOVERED_SUCCESSES_SENSITIVE: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn without_shared_memo_lookups<T>(operation: impl FnOnce() -> T) -> T {
    assert!(
        !SYNTAX_SHARED_MEMO_LOOKUPS_DISABLED.with(|disabled| disabled.replace(true)),
        "shared memo lookups are switched off once at a time"
    );
    let result = operation();
    SYNTAX_SHARED_MEMO_LOOKUPS_DISABLED.with(|disabled| disabled.set(false));
    result
}

#[requires(true)]
#[ensures(true)]
fn shared_memo_lookups_disabled() -> bool {
    #[cfg(any(test, feature = "parser_work_counters"))]
    {
        SYNTAX_SHARED_MEMO_LOOKUPS_DISABLED.with(Cell::get)
    }
    #[cfg(not(any(test, feature = "parser_work_counters")))]
    {
        false
    }
}

#[cfg(feature = "parser_work_counters")]
#[invariant(true)]
#[derive(Debug)]
pub(super) struct RecoveryMemoProbeScope {
    previous_shared_lookups_disabled: bool,
    previous_force_sensitive: bool,
}

#[cfg(feature = "parser_work_counters")]
impl RecoveryMemoProbeScope {
    #[requires(true)]
    #[ensures(SYNTAX_SHARED_MEMO_LOOKUPS_DISABLED.with(Cell::get) == matches!(control, crate::RecoveryMemoProbe::SharedLookupsOff))]
    #[ensures(FORCE_RECOVERED_SUCCESSES_SENSITIVE.with(Cell::get) == matches!(control, crate::RecoveryMemoProbe::ForceSensitiveSuccesses))]
    pub(super) fn new(control: crate::RecoveryMemoProbe) -> Self {
        let previous_shared_lookups_disabled =
            SYNTAX_SHARED_MEMO_LOOKUPS_DISABLED.with(|disabled| {
                disabled.replace(matches!(
                    control,
                    crate::RecoveryMemoProbe::SharedLookupsOff
                ))
            });
        let previous_force_sensitive = FORCE_RECOVERED_SUCCESSES_SENSITIVE.with(|forced| {
            forced.replace(matches!(
                control,
                crate::RecoveryMemoProbe::ForceSensitiveSuccesses
            ))
        });
        Self {
            previous_shared_lookups_disabled,
            previous_force_sensitive,
        }
    }
}

#[cfg(feature = "parser_work_counters")]
impl Drop for RecoveryMemoProbeScope {
    #[requires(true)]
    #[ensures(SYNTAX_SHARED_MEMO_LOOKUPS_DISABLED.with(Cell::get) == self.previous_shared_lookups_disabled)]
    #[ensures(FORCE_RECOVERED_SUCCESSES_SENSITIVE.with(Cell::get) == self.previous_force_sensitive)]
    fn drop(&mut self) {
        SYNTAX_SHARED_MEMO_LOOKUPS_DISABLED.with(|disabled| {
            disabled.set(self.previous_shared_lookups_disabled);
        });
        FORCE_RECOVERED_SUCCESSES_SENSITIVE.with(|forced| {
            forced.set(self.previous_force_sensitive);
        });
    }
}

#[cfg(feature = "expensive_contracts")]
thread_local! {
    static RECOVERY_REACHABILITY_FILTER_DISABLED: Cell<bool> = const { Cell::new(false) };
    static RECOVERY_REACHABILITY_TELEMETRY:
        RefCell<Option<RecoveryReachabilityTelemetry>> = const { RefCell::new(None) };
}

#[cfg(feature = "expensive_contracts")]
#[requires(true)]
#[ensures(true)]
pub fn with_recovery_reachability_instrumentation<T>(
    filter_enabled: bool,
    operation: impl FnOnce() -> T,
) -> (T, RecoveryReachabilityTelemetry) {
    RECOVERY_REACHABILITY_FILTER_DISABLED.with(|disabled| {
        assert!(
            !disabled.replace(!filter_enabled),
            "recovery reachability instrumentation cannot be nested"
        );
    });
    RECOVERY_REACHABILITY_TELEMETRY.with(|telemetry| {
        assert!(
            telemetry
                .replace(Some(RecoveryReachabilityTelemetry::default()))
                .is_none(),
            "recovery reachability telemetry capture cannot be nested"
        );
    });
    let result = operation();
    let telemetry = RECOVERY_REACHABILITY_TELEMETRY.with(|telemetry| {
        telemetry
            .take()
            .expect("recovery reachability telemetry capture is active")
    });
    RECOVERY_REACHABILITY_FILTER_DISABLED.with(|disabled| disabled.set(false));
    (result, telemetry)
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecoveryReachabilityTelemetryEvent {
    ExactConsidered,
    ExactRun,
    ExactSkipped,
    ExactWins,
    NaturalWins,
    BothFail,
    ExactRunRejected,
    #[cfg(feature = "expensive_contracts")]
    SkipVerifiedRejected,
    #[cfg(feature = "expensive_contracts")]
    SkipFalsePositive,
    CapRetainedAway,
}

#[requires(true)]
#[ensures(true)]
fn record_recovery_reachability_telemetry(
    kind: RecoveryDirectiveKind,
    event: RecoveryReachabilityTelemetryEvent,
    count: usize,
) {
    #[cfg(feature = "expensive_contracts")]
    RECOVERY_REACHABILITY_TELEMETRY.with(|telemetry| {
        let mut telemetry = telemetry.borrow_mut();
        let Some(telemetry) = telemetry.as_mut() else {
            return;
        };
        let counters = match kind {
            RecoveryDirectiveKind::Local => &mut telemetry.local,
            RecoveryDirectiveKind::BoundaryResync => &mut telemetry.boundary_resync,
        };
        let count = u64::try_from(count).expect("telemetry counts fit in u64");
        let counter = match event {
            RecoveryReachabilityTelemetryEvent::ExactConsidered => &mut counters.exact_considered,
            RecoveryReachabilityTelemetryEvent::ExactRun => &mut counters.exact_run,
            RecoveryReachabilityTelemetryEvent::ExactSkipped => &mut counters.exact_skipped,
            RecoveryReachabilityTelemetryEvent::ExactWins => &mut counters.exact_wins,
            RecoveryReachabilityTelemetryEvent::NaturalWins => &mut counters.natural_wins,
            RecoveryReachabilityTelemetryEvent::BothFail => &mut counters.both_fail,
            RecoveryReachabilityTelemetryEvent::ExactRunRejected => {
                &mut counters.exact_run_rejected
            }
            RecoveryReachabilityTelemetryEvent::SkipVerifiedRejected => {
                &mut counters.skip_verified_rejected
            }
            RecoveryReachabilityTelemetryEvent::SkipFalsePositive => {
                &mut counters.skip_false_positive
            }
            RecoveryReachabilityTelemetryEvent::CapRetainedAway => &mut counters.cap_retained_away,
        };
        *counter = counter
            .checked_add(count)
            .expect("recovery reachability telemetry does not overflow");
    });

    #[cfg(not(feature = "expensive_contracts"))]
    let _ = (kind, event, count);
}

#[invariant(!duration.is_zero(), "an active continuation time limit is nonzero")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ContinuationTimeLimit {
    started: Instant,
    duration: Duration,
}

impl ContinuationTimeLimit {
    #[requires(!duration.is_zero())]
    #[ensures(ret.duration == duration)]
    fn new(duration: Duration) -> Self {
        new!(ContinuationTimeLimit {
            started: Instant::now(),
            duration,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn exhausted(self) -> bool {
        // The test clock replaces elapsed time while keeping the product deadline.
        if let Some(elapsed) = continuation_test_elapsed() {
            return elapsed >= self.duration;
        }
        self.started.elapsed() >= self.duration
    }
}

#[cfg(feature = "continuation_test_clock")]
thread_local! {
    static CONTINUATION_TEST_ELAPSED: Cell<Option<Duration>> = const { Cell::new(None) };
}

#[cfg(feature = "continuation_test_clock")]
#[requires(true)]
#[ensures(true)]
pub(crate) fn continuation_test_elapsed() -> Option<Duration> {
    CONTINUATION_TEST_ELAPSED.with(|cell| cell.get())
}

#[cfg(not(feature = "continuation_test_clock"))]
#[requires(true)]
#[ensures(ret.is_none())]
fn continuation_test_elapsed() -> Option<Duration> {
    None
}

/// Store the test elapsed time and return the previous value.
#[cfg(feature = "continuation_test_clock")]
#[requires(true)]
#[ensures(continuation_test_elapsed() == elapsed)]
#[ensures(ret == old(continuation_test_elapsed()))]
pub(crate) fn replace_continuation_test_elapsed(elapsed: Option<Duration>) -> Option<Duration> {
    CONTINUATION_TEST_ELAPSED.with(|cell| cell.replace(elapsed))
}

/// Outcome of entering a rule instance for memoization: the instance was
/// entered, the same instance is already in progress (a recursive entry),
/// or the parse is stopping (cancellation or a continuation deadline). The
/// three cases used to share one `bool`, and the trace read every `false`
/// as recursion (#1168).
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SyntaxMemoRuleEntry {
    Entered,
    AlreadyInProgress,
    Stopped,
}

/// Why a parse should stop, or that it should continue.
///
/// One predicate consults the cancellation flag and, only when a completion
/// limit is armed, the clock. The parser does not keep a second check beside it.
#[invariant(true)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum ParseStop {
    Continue,
    TimeLimit,
    Cancelled,
}

#[cfg(any(test, feature = "parse_stop_counter"))]
thread_local! {
    static PARSE_STOPS: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("parse stop") };
}

/// Run one call with a limit on parser checks that continue.
/// Return the result and the number of checks that continued.
/// Outside a budget scope the counter is uncapped and unread; a normal build leaves it off.
#[cfg(any(test, feature = "parse_stop_counter"))]
#[requires(true)]
#[ensures(ret.1 <= limit)]
pub fn with_parse_stop_budget<R>(limit: usize, run: impl FnOnce() -> R) -> (R, usize) {
    jbotci_budget::WorkCounter::with_usize_budget(&PARSE_STOPS, limit, run)
}

#[requires(true)]
#[ensures(true)]
fn parse_stop(
    cancellation: &CancellationToken,
    time_limit: Option<ContinuationTimeLimit>,
) -> ParseStop {
    parse_stop_load(cancellation.is_cancelled(), time_limit)
}

/// The entry form of [`parse_stop`]: the load is an entry poll, so it
/// never fires a work trigger and never records work.
#[requires(true)]
#[ensures(true)]
fn parse_stop_entry(
    cancellation: &CancellationToken,
    time_limit: Option<ContinuationTimeLimit>,
) -> ParseStop {
    parse_stop_load(cancellation.is_cancelled_entry(), time_limit)
}

/// The exit form of [`parse_stop`]: the load is an exit poll, so it
/// never fires a work trigger and never records work.
#[requires(true)]
#[ensures(true)]
fn parse_stop_exit(
    cancellation: &CancellationToken,
    time_limit: Option<ContinuationTimeLimit>,
) -> ParseStop {
    parse_stop_load(cancellation.is_cancelled_exit(), time_limit)
}

#[requires(true)]
#[ensures(true)]
fn parse_stop_load(cancelled: bool, time_limit: Option<ContinuationTimeLimit>) -> ParseStop {
    // `is_some_and` does not read the clock when no completion limit is armed.
    // A server parse passes None, so this stays one acquire load.
    let timed_out = time_limit.is_some_and(ContinuationTimeLimit::exhausted);
    // Completion keeps its existing timeout when the flag and the clock
    // both say stop.
    let stop = if timed_out {
        ParseStop::TimeLimit
    } else if cancelled {
        ParseStop::Cancelled
    } else {
        ParseStop::Continue
    };
    // Count a continuation after the poll that guards it. A missing poll
    // keeps returning Continue, and an installed test budget then fails.
    #[cfg(any(test, feature = "parse_stop_counter"))]
    if matches!(stop, ParseStop::Continue) {
        PARSE_STOPS.with(jbotci_budget::WorkCounter::charge);
    }
    stop
}

/// Record a stop and report whether the caller should leave its loop.
#[requires(true)]
#[ensures(true)]
fn observe_parse_stop(
    cancellation: &CancellationToken,
    time_limit: Option<ContinuationTimeLimit>,
    time_exhausted: &mut bool,
    cancelled: &mut bool,
) -> bool {
    match parse_stop(cancellation, time_limit) {
        ParseStop::Continue => false,
        ParseStop::TimeLimit => {
            *time_exhausted = true;
            true
        }
        ParseStop::Cancelled => {
            *cancelled = true;
            true
        }
    }
}

/// Exit-boundary form of [`observe_parse_stop`].
#[requires(true)]
#[ensures(true)]
fn observe_parse_stop_exit(
    cancellation: &CancellationToken,
    time_limit: Option<ContinuationTimeLimit>,
    time_exhausted: &mut bool,
    cancelled: &mut bool,
) -> bool {
    match parse_stop_exit(cancellation, time_limit) {
        ParseStop::Continue => false,
        ParseStop::TimeLimit => {
            *time_exhausted = true;
            true
        }
        ParseStop::Cancelled => {
            *cancelled = true;
            true
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ParserRecoveryEmissionSite {
    PreFieldPrefix,
    PayloadReplacement,
    AfterFieldTrailing,
    DegradedRootTrailing,
}

#[cfg(any(test, feature = "fixture-test-support"))]
mod construction_trace_sink {
    use super::*;

    #[invariant(true)]
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct AcceptedConstructionTraceStart {
        pub occurrence_start: usize,
        pub emission_start: usize,
        pub entered_struct_occurrence: bool,
    }

    #[invariant(*active || (*occurrence_start == 0 && *emission_start == 0 && *step_depth == 0))]
    #[derive(Debug, Clone, Copy)]
    pub(crate) struct AcceptedConstructionTraceScope {
        pub active: bool,
        pub occurrence_start: usize,
        pub emission_start: usize,
        pub step_depth: usize,
    }

    #[invariant(true)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(in crate::grammar) struct AcceptedConstructionTraceCheckpoint {
        pub accepted_recovery_emission_count: usize,
        pub accepted_rule_occurrence_count: usize,
        pub active_struct_occurrence_count: usize,
        pub active_struct_field_step_count: usize,
    }

    #[invariant(true)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub struct AcceptedRuleParentLink {
        pub parent_occurrence_id: usize,
        pub parent_parser_field_index: usize,
        pub parent_sequence_index: Option<usize>,
    }

    #[invariant(!rule.is_empty())]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct AcceptedRuleOccurrence {
        pub rule: &'static str,
        pub parent: Option<AcceptedRuleParentLink>,
    }

    #[invariant(!rule.is_empty())]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub struct AcceptedParserRecoveryEmission {
        pub owner_occurrence_id: Option<usize>,
        pub rule: &'static str,
        pub parser_field_index: usize,
        pub sequence_index: Option<usize>,
        pub site: ParserRecoveryEmissionSite,
        pub item: SyntaxRecoveryItem,
    }

    #[invariant(true)]
    #[derive(Debug, Clone, Default, PartialEq, Eq)]
    pub struct AcceptedParserConstructionTrace {
        pub occurrences: Vec<AcceptedRuleOccurrence>,
        pub emissions: Vec<AcceptedParserRecoveryEmission>,
    }

    #[invariant(!rule.is_empty())]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(in crate::grammar) struct MemoAcceptedRuleOccurrence {
        pub rule: &'static str,
        pub internal_parent: Option<AcceptedRuleParentLink>,
    }

    #[invariant(::None => true)]
    #[invariant(::InternalOffset(_) => true)]
    #[invariant(::CallerStruct => true)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(in crate::grammar) enum MemoEmissionOwner {
        None,
        InternalOffset(usize),
        CallerStruct,
    }

    #[invariant(!rule.is_empty())]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(in crate::grammar) struct MemoAcceptedRecoveryEmission {
        pub owner: MemoEmissionOwner,
        pub rule: &'static str,
        pub parser_field_index: usize,
        pub sequence_index: Option<usize>,
        pub site: ParserRecoveryEmissionSite,
        pub item: SyntaxRecoveryItem,
    }

    #[invariant(true)]
    #[derive(Debug, Clone, Default)]
    pub(crate) struct MemoAcceptedConstructionTrace {
        occurrences: Rc<[MemoAcceptedRuleOccurrence]>,
        emissions: Rc<[MemoAcceptedRecoveryEmission]>,
    }

    #[invariant(true)]
    #[derive(Debug, Clone, Default)]
    struct ActiveConstructionTraceCapture {
        prepared_tokens: Vec<Token>,
        trace: AcceptedParserConstructionTrace,
    }

    thread_local! {
        static ACTIVE_CONSTRUCTION_TRACE_CAPTURE: RefCell<Option<ActiveConstructionTraceCapture>> =
            const { RefCell::new(None) };
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn with_captured_parse_construction_trace<R>(
        f: impl FnOnce() -> R,
    ) -> (R, Vec<Token>, AcceptedParserConstructionTrace) {
        let prev = ACTIVE_CONSTRUCTION_TRACE_CAPTURE
            .with(|cell| cell.replace(Some(ActiveConstructionTraceCapture::default())));
        let result = f();
        let captured = ACTIVE_CONSTRUCTION_TRACE_CAPTURE
            .with(|cell| cell.replace(prev))
            .expect("construction trace capture scope initialized");
        (result, captured.prepared_tokens, captured.trace)
    }

    #[requires(true)]
    #[ensures(true)]
    #[inline]
    pub(in crate::grammar) fn record_captured_prepared_tokens(tokens: &[Token]) {
        ACTIVE_CONSTRUCTION_TRACE_CAPTURE.with(|cell| {
            if let Some(active) = cell.borrow_mut().as_mut() {
                active.prepared_tokens = tokens.to_vec();
            }
        });
    }

    #[requires(true)]
    #[ensures(true)]
    #[inline]
    pub(in crate::grammar) fn record_captured_construction_trace(
        trace: AcceptedParserConstructionTrace,
    ) {
        ACTIVE_CONSTRUCTION_TRACE_CAPTURE.with(|cell| {
            if let Some(active) = cell.borrow_mut().as_mut() {
                active.trace = trace;
            }
        });
    }

    #[requires(true)]
    #[ensures(true)]
    #[inline]
    pub(in crate::grammar) fn record_degraded_root_construction_trace(
        site: ParserRecoveryEmissionSite,
        item: &SyntaxRecoveryItem,
    ) {
        record_captured_construction_trace(AcceptedParserConstructionTrace {
            occurrences: vec![new!(AcceptedRuleOccurrence {
                rule: "text",
                parent: None,
            })],
            emissions: vec![new!(AcceptedParserRecoveryEmission {
                owner_occurrence_id: Some(0),
                rule: "text",
                parser_field_index: 0,
                sequence_index: None,
                site,
                item: item.clone(),
            })],
        });
    }

    #[invariant(true)]
    #[derive(Debug, Clone, Default)]
    pub(in crate::grammar) struct ConstructionTraceSink {
        capture_construction_trace: bool,
        accepted_recovery_emissions: Vec<AcceptedParserRecoveryEmission>,
        accepted_rule_occurrences: Vec<AcceptedRuleOccurrence>,
        active_struct_occurrences: Vec<(&'static str, usize)>,
        active_struct_field_steps: Vec<AcceptedRuleParentLink>,
    }

    impl ConstructionTraceSink {
        #[requires(true)]
        #[ensures(true)]
        #[inline]
        pub(in crate::grammar) fn new_from_thread_local() -> Self {
            Self {
                capture_construction_trace: ACTIVE_CONSTRUCTION_TRACE_CAPTURE
                    .with(|cell| cell.borrow().is_some()),
                accepted_recovery_emissions: Vec::new(),
                accepted_rule_occurrences: Vec::new(),
                active_struct_occurrences: Vec::new(),
                active_struct_field_steps: Vec::new(),
            }
        }

        #[requires(true)]
        #[ensures(true)]
        #[inline]
        pub(in crate::grammar) fn disable(&mut self) {
            self.capture_construction_trace = false;
        }

        #[requires(true)]
        #[ensures(true)]
        #[inline]
        pub(in crate::grammar) fn into_accepted_trace(self) -> AcceptedParserConstructionTrace {
            AcceptedParserConstructionTrace {
                occurrences: self.accepted_rule_occurrences,
                emissions: self.accepted_recovery_emissions,
            }
        }

        #[requires(true)]
        #[ensures(true)]
        #[inline]
        pub(in crate::grammar) fn save_checkpoint(&self) -> AcceptedConstructionTraceCheckpoint {
            AcceptedConstructionTraceCheckpoint {
                accepted_recovery_emission_count: self.accepted_recovery_emissions.len(),
                accepted_rule_occurrence_count: self.accepted_rule_occurrences.len(),
                active_struct_occurrence_count: self.active_struct_occurrences.len(),
                active_struct_field_step_count: self.active_struct_field_steps.len(),
            }
        }

        #[requires(true)]
        #[ensures(true)]
        #[inline]
        pub(in crate::grammar) fn rewind_checkpoint(
            &mut self,
            checkpoint: AcceptedConstructionTraceCheckpoint,
        ) {
            self.accepted_recovery_emissions
                .truncate(checkpoint.accepted_recovery_emission_count);
            self.accepted_rule_occurrences
                .truncate(checkpoint.accepted_rule_occurrence_count);
            self.active_struct_occurrences
                .truncate(checkpoint.active_struct_occurrence_count);
            self.active_struct_field_steps
                .truncate(checkpoint.active_struct_field_step_count);
        }

        #[requires(true)]
        #[ensures(true)]
        #[inline]
        pub(in crate::grammar) fn replay_memo(
            &mut self,
            memo_trace: &MemoAcceptedConstructionTrace,
        ) {
            if !self.capture_construction_trace {
                return;
            }
            let base = self.accepted_rule_occurrences.len();
            let caller_parent = self.active_struct_field_steps.last().copied();
            for memo_occ in memo_trace.occurrences.iter() {
                let parent = match memo_occ.internal_parent {
                    Some(rel) => Some(AcceptedRuleParentLink {
                        parent_occurrence_id: base + rel.parent_occurrence_id,
                        parent_parser_field_index: rel.parent_parser_field_index,
                        parent_sequence_index: rel.parent_sequence_index,
                    }),
                    None => caller_parent,
                };
                self.accepted_rule_occurrences
                    .push(new!(AcceptedRuleOccurrence {
                        rule: memo_occ.rule,
                        parent,
                    }));
            }
            for memo_em in memo_trace.emissions.iter() {
                let owner_occurrence_id = match memo_em.owner {
                    MemoEmissionOwner::None => None,
                    MemoEmissionOwner::InternalOffset(offset) => Some(base + offset),
                    MemoEmissionOwner::CallerStruct => {
                        self.current_active_struct_occurrence_id(memo_em.rule)
                    }
                };
                self.accepted_recovery_emissions
                    .push(new!(AcceptedParserRecoveryEmission {
                        owner_occurrence_id,
                        rule: memo_em.rule,
                        parser_field_index: memo_em.parser_field_index,
                        sequence_index: memo_em.sequence_index,
                        site: memo_em.site,
                        item: memo_em.item.clone(),
                    }));
            }
        }

        #[requires(!name.is_empty())]
        #[ensures(true)]
        #[inline]
        pub(in crate::grammar) fn enter_rule(
            &mut self,
            name: &'static str,
        ) -> AcceptedConstructionTraceStart {
            let occurrence_start = self.accepted_rule_occurrences.len();
            let emission_start = self.accepted_recovery_emissions.len();
            if !self.capture_construction_trace {
                return AcceptedConstructionTraceStart {
                    occurrence_start,
                    emission_start,
                    entered_struct_occurrence: false,
                };
            }
            let entered_struct_occurrence =
                generated::generated_model::syntax_grammar_rule_by_name(name)
                    .is_some_and(|rule| rule.kind == "struct");
            if entered_struct_occurrence {
                self.enter_struct_rule_occurrence(name);
            }
            AcceptedConstructionTraceStart {
                occurrence_start,
                emission_start,
                entered_struct_occurrence,
            }
        }

        #[requires(!name.is_empty())]
        #[ensures(true)]
        #[inline]
        pub(in crate::grammar) fn finish_rule_success(
            &mut self,
            name: &'static str,
            start: AcceptedConstructionTraceStart,
        ) -> MemoAcceptedConstructionTrace {
            if start.entered_struct_occurrence {
                self.exit_struct_rule_occurrence(name);
            }
            self.trace_since(start.occurrence_start, start.emission_start)
        }

        #[requires(!target_rule.is_empty())]
        #[ensures(true)]
        #[inline]
        pub(in crate::grammar) fn enter_synthetic_struct_field(
            &mut self,
            target_rule: &'static str,
            explicit_field_index: Option<usize>,
        ) -> AcceptedConstructionTraceScope {
            if !self.capture_construction_trace {
                return new!(AcceptedConstructionTraceScope {
                    active: false,
                    occurrence_start: 0,
                    emission_start: 0,
                    step_depth: 0,
                });
            }
            let field_index = explicit_field_index.unwrap_or_else(|| {
                generated::generated_model::syntax_grammar_rule_by_name(target_rule)
                    .and_then(|rule| {
                        (rule.kind == "struct").then(|| {
                            rule.fields
                                .iter()
                                .filter(|f| f.kind == "field" || f.kind == "require")
                                .position(|f| f.kind == "field")
                        })
                    })
                    .flatten()
                    .expect("mapped struct rule must have a stored field")
            });
            let occurrence_start = self.accepted_rule_occurrences.len();
            let emission_start = self.accepted_recovery_emissions.len();
            self.enter_struct_rule_occurrence(target_rule);
            let step_depth = self.push_struct_field_step(target_rule, field_index, None);
            new!(AcceptedConstructionTraceScope {
                active: true,
                occurrence_start,
                emission_start,
                step_depth,
            })
        }

        #[requires(!target_rule.is_empty())]
        #[ensures(true)]
        #[inline]
        pub(in crate::grammar) fn exit_synthetic_struct_field(
            &mut self,
            target_rule: &'static str,
            scope: AcceptedConstructionTraceScope,
            succeeded: bool,
        ) {
            if scope.active {
                self.truncate_struct_field_steps(scope.step_depth);
                self.exit_struct_rule_occurrence(target_rule);
                if !succeeded {
                    self.truncate_rule_occurrences(scope.occurrence_start);
                    self.truncate_recovery_emissions(scope.emission_start);
                }
            }
        }

        #[requires(true)]
        #[ensures(ret == self.accepted_recovery_emissions.len())]
        #[inline]
        pub(in crate::grammar) fn recovery_emission_count(&self) -> usize {
            self.accepted_recovery_emissions.len()
        }

        #[requires(true)]
        #[ensures(ret == self.accepted_rule_occurrences.len())]
        #[inline]
        pub(in crate::grammar) fn rule_occurrence_count(&self) -> usize {
            self.accepted_rule_occurrences.len()
        }

        #[requires(!rule.is_empty())]
        #[ensures(true)]
        fn enter_struct_rule_occurrence(&mut self, rule: &'static str) {
            if !self.capture_construction_trace {
                return;
            }
            let occ_id = self.accepted_rule_occurrences.len();
            let parent = self.active_struct_field_steps.last().copied();
            self.accepted_rule_occurrences
                .push(new!(AcceptedRuleOccurrence { rule, parent }));
            self.active_struct_occurrences.push((rule, occ_id));
        }

        #[requires(!rule.is_empty())]
        #[ensures(true)]
        fn exit_struct_rule_occurrence(&mut self, rule: &'static str) {
            if !self.capture_construction_trace {
                return;
            }
            let popped = self.active_struct_occurrences.pop();
            debug_assert!(
                popped.is_some_and(|(popped_rule, _)| popped_rule == rule),
                "mismatched struct rule occurrence exit for `{rule}`: popped={popped:?}"
            );
        }

        #[requires(!rule.is_empty())]
        #[ensures(true)]
        fn current_active_struct_occurrence_id(&self, rule: &'static str) -> Option<usize> {
            if !self.capture_construction_trace {
                return None;
            }
            self.active_struct_occurrences
                .iter()
                .rev()
                .find_map(|&(active_rule, occ_id)| (active_rule == rule).then_some(occ_id))
        }

        #[requires(!rule.is_empty())]
        #[ensures(ret <= self.active_struct_field_steps.len())]
        #[inline]
        pub(in crate::grammar) fn push_struct_field_step(
            &mut self,
            rule: &'static str,
            parser_field_index: usize,
            sequence_index: Option<usize>,
        ) -> usize {
            let depth = self.active_struct_field_steps.len();
            if let Some(occ_id) = self.current_active_struct_occurrence_id(rule) {
                self.active_struct_field_steps.push(AcceptedRuleParentLink {
                    parent_occurrence_id: occ_id,
                    parent_parser_field_index: parser_field_index,
                    parent_sequence_index: sequence_index,
                });
            }
            depth
        }

        #[requires(true)]
        #[ensures(ret <= self.active_struct_field_steps.len())]
        #[inline]
        pub(in crate::grammar) fn push_sequence_element_step(
            &mut self,
            sequence_index: usize,
        ) -> usize {
            let depth = self.active_struct_field_steps.len();
            if !self.capture_construction_trace {
                return depth;
            }
            if let Some(top) = self.active_struct_field_steps.last().copied()
                && top.parent_sequence_index.is_none()
            {
                self.active_struct_field_steps.push(AcceptedRuleParentLink {
                    parent_occurrence_id: top.parent_occurrence_id,
                    parent_parser_field_index: top.parent_parser_field_index,
                    parent_sequence_index: Some(sequence_index),
                });
            }
            depth
        }

        #[requires(true)]
        #[ensures(ret <= self.active_struct_field_steps.len())]
        #[inline]
        pub(in crate::grammar) fn push_chain_element_step(&mut self, chain_index: usize) -> usize {
            let depth = self.active_struct_field_steps.len();
            if !self.capture_construction_trace {
                return depth;
            }
            if let Some(top) = self.active_struct_field_steps.last().copied() {
                self.active_struct_field_steps.push(AcceptedRuleParentLink {
                    parent_occurrence_id: top.parent_occurrence_id,
                    parent_parser_field_index: top.parent_parser_field_index,
                    parent_sequence_index: Some(chain_index),
                });
            }
            depth
        }

        #[requires(len <= self.active_struct_field_steps.len())]
        #[ensures(self.active_struct_field_steps.len() == len)]
        #[inline]
        pub(in crate::grammar) fn truncate_struct_field_steps(&mut self, len: usize) {
            self.active_struct_field_steps.truncate(len);
        }

        #[requires(occurrence_start <= self.accepted_rule_occurrences.len())]
        #[requires(emission_start <= self.accepted_recovery_emissions.len())]
        #[ensures(true)]
        fn trace_since(
            &self,
            occurrence_start: usize,
            emission_start: usize,
        ) -> MemoAcceptedConstructionTrace {
            if !self.capture_construction_trace {
                return MemoAcceptedConstructionTrace::default();
            }
            let occurrences: Vec<MemoAcceptedRuleOccurrence> = self.accepted_rule_occurrences
                [occurrence_start..]
                .iter()
                .map(|occ| {
                    let internal_parent = occ.parent.and_then(|parent| {
                        parent
                            .parent_occurrence_id
                            .checked_sub(occurrence_start)
                            .map(|rel_offset| AcceptedRuleParentLink {
                                parent_occurrence_id: rel_offset,
                                parent_parser_field_index: parent.parent_parser_field_index,
                                parent_sequence_index: parent.parent_sequence_index,
                            })
                    });
                    new!(MemoAcceptedRuleOccurrence {
                        rule: occ.rule,
                        internal_parent,
                    })
                })
                .collect();
            let emissions: Vec<MemoAcceptedRecoveryEmission> = self.accepted_recovery_emissions
                [emission_start..]
                .iter()
                .map(|em| {
                    let owner = match em.owner_occurrence_id {
                        None => MemoEmissionOwner::None,
                        Some(id) => match id.checked_sub(occurrence_start) {
                            Some(offset) => MemoEmissionOwner::InternalOffset(offset),
                            None => MemoEmissionOwner::CallerStruct,
                        },
                    };
                    new!(MemoAcceptedRecoveryEmission {
                        owner,
                        rule: em.rule,
                        parser_field_index: em.parser_field_index,
                        sequence_index: em.sequence_index,
                        site: em.site,
                        item: em.item.clone(),
                    })
                })
                .collect();
            MemoAcceptedConstructionTrace {
                occurrences: occurrences.into(),
                emissions: emissions.into(),
            }
        }

        #[requires(len <= self.accepted_recovery_emissions.len())]
        #[ensures(self.accepted_recovery_emissions.len() == len)]
        #[inline]
        pub(in crate::grammar) fn truncate_recovery_emissions(&mut self, len: usize) {
            self.accepted_recovery_emissions.truncate(len);
        }

        #[requires(len <= self.accepted_rule_occurrences.len())]
        #[ensures(self.accepted_rule_occurrences.len() == len)]
        #[inline]
        pub(in crate::grammar) fn truncate_rule_occurrences(&mut self, len: usize) {
            self.accepted_rule_occurrences.truncate(len);
        }

        #[requires(!rule.is_empty())]
        #[ensures(true)]
        #[inline]
        pub(in crate::grammar) fn record_recovery_emission(
            &mut self,
            rule: &'static str,
            parser_field_index: usize,
            sequence_index: Option<usize>,
            site: ParserRecoveryEmissionSite,
            item: &SyntaxRecoveryItem,
        ) {
            if self.capture_construction_trace {
                let owner_occurrence_id = self.current_active_struct_occurrence_id(rule);
                self.accepted_recovery_emissions
                    .push(new!(AcceptedParserRecoveryEmission {
                        owner_occurrence_id,
                        rule,
                        parser_field_index,
                        sequence_index,
                        site,
                        item: item.clone(),
                    }));
            }
        }
    }
}

#[cfg(not(any(test, feature = "fixture-test-support")))]
mod construction_trace_sink {
    use super::*;

    pub(crate) type AcceptedConstructionTraceStart = ();
    pub(crate) type AcceptedConstructionTraceScope = ();
    pub(in crate::grammar) type AcceptedConstructionTraceCheckpoint = ();
    pub(crate) type MemoAcceptedConstructionTrace = ();
    pub(crate) type AcceptedParserConstructionTrace = ();

    #[requires(true)]
    #[ensures(true)]
    #[inline(always)]
    pub(in crate::grammar) fn record_captured_prepared_tokens(_tokens: &[Token]) {}

    #[requires(true)]
    #[ensures(true)]
    #[inline(always)]
    pub(in crate::grammar) fn record_captured_construction_trace(
        _trace: AcceptedParserConstructionTrace,
    ) {
    }

    #[requires(true)]
    #[ensures(true)]
    #[inline(always)]
    pub(in crate::grammar) fn record_degraded_root_construction_trace(
        _site: ParserRecoveryEmissionSite,
        _item: &SyntaxRecoveryItem,
    ) {
    }

    #[invariant(true)]
    #[derive(Debug, Clone, Copy, Default)]
    pub(in crate::grammar) struct ConstructionTraceSink;

    impl ConstructionTraceSink {
        #[requires(true)]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn new_from_thread_local() -> Self {
            Self
        }

        #[requires(true)]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn disable(&mut self) {}

        #[requires(true)]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn into_accepted_trace(self) -> AcceptedParserConstructionTrace {}

        #[requires(true)]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn save_checkpoint(&self) -> AcceptedConstructionTraceCheckpoint {}

        #[requires(true)]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn rewind_checkpoint(
            &mut self,
            _checkpoint: AcceptedConstructionTraceCheckpoint,
        ) {
        }

        #[requires(true)]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn replay_memo(
            &mut self,
            _memo_trace: &MemoAcceptedConstructionTrace,
        ) {
        }

        #[requires(!_name.is_empty())]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn enter_rule(
            &mut self,
            _name: &'static str,
        ) -> AcceptedConstructionTraceStart {
        }

        #[requires(!_name.is_empty())]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn finish_rule_success(
            &mut self,
            _name: &'static str,
            _start: AcceptedConstructionTraceStart,
        ) -> MemoAcceptedConstructionTrace {
        }

        #[requires(!_target_rule.is_empty())]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn enter_synthetic_struct_field(
            &mut self,
            _target_rule: &'static str,
            _explicit_field_index: Option<usize>,
        ) -> AcceptedConstructionTraceScope {
        }

        #[requires(!_target_rule.is_empty())]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn exit_synthetic_struct_field(
            &mut self,
            _target_rule: &'static str,
            _scope: AcceptedConstructionTraceScope,
            _succeeded: bool,
        ) {
        }

        #[requires(true)]
        #[ensures(ret == 0)]
        #[inline(always)]
        pub(in crate::grammar) fn recovery_emission_count(&self) -> usize {
            0
        }

        #[requires(true)]
        #[ensures(ret == 0)]
        #[inline(always)]
        pub(in crate::grammar) fn rule_occurrence_count(&self) -> usize {
            0
        }

        #[requires(!_rule.is_empty())]
        #[ensures(ret == 0)]
        #[inline(always)]
        pub(in crate::grammar) fn push_struct_field_step(
            &mut self,
            _rule: &'static str,
            _parser_field_index: usize,
            _sequence_index: Option<usize>,
        ) -> usize {
            0
        }

        #[requires(true)]
        #[ensures(ret == 0)]
        #[inline(always)]
        pub(in crate::grammar) fn push_sequence_element_step(
            &mut self,
            _sequence_index: usize,
        ) -> usize {
            0
        }

        #[requires(true)]
        #[ensures(ret == 0)]
        #[inline(always)]
        pub(in crate::grammar) fn push_chain_element_step(&mut self, _chain_index: usize) -> usize {
            0
        }

        #[requires(true)]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn truncate_struct_field_steps(&mut self, _len: usize) {}

        #[requires(true)]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn truncate_recovery_emissions(&mut self, _len: usize) {}

        #[requires(true)]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn truncate_rule_occurrences(&mut self, _len: usize) {}

        #[requires(!_rule.is_empty())]
        #[ensures(true)]
        #[inline(always)]
        pub(in crate::grammar) fn record_recovery_emission(
            &mut self,
            _rule: &'static str,
            _parser_field_index: usize,
            _sequence_index: Option<usize>,
            _site: ParserRecoveryEmissionSite,
            _item: &SyntaxRecoveryItem,
        ) {
        }
    }
}

#[cfg(not(any(test, feature = "fixture-test-support")))]
pub(crate) use construction_trace_sink::AcceptedParserConstructionTrace;
#[cfg(any(test, feature = "fixture-test-support"))]
pub(crate) use construction_trace_sink::with_captured_parse_construction_trace;
use construction_trace_sink::{
    AcceptedConstructionTraceCheckpoint, AcceptedConstructionTraceScope,
    AcceptedConstructionTraceStart, ConstructionTraceSink, MemoAcceptedConstructionTrace,
    record_captured_construction_trace, record_captured_prepared_tokens,
    record_degraded_root_construction_trace,
};
#[cfg(any(test, feature = "fixture-test-support"))]
pub use construction_trace_sink::{
    AcceptedParserConstructionTrace, AcceptedParserRecoveryEmission,
    AcceptedParserRecoveryEmissionData, AcceptedRuleOccurrence, AcceptedRuleOccurrenceData,
    AcceptedRuleParentLink,
};

#[invariant(true)]
#[derive(Debug, Clone)]
pub(super) struct ParserStateFinish {
    pub warnings: Vec<SyntaxWarning>,
    pub accepted_construction_trace: AcceptedParserConstructionTrace,
    pub trace: Option<TraceReport>,
    pub unconsumed_recovery_directives: usize,
    pub recovery_directives: Vec<RecoveryDirective>,
    pub effective_fail_token_indices: Vec<TokenLocation>,
    pub completed_recovery_boundaries: Vec<CompletedRecoveryBoundary>,
    pub recovery_checkpoints: RecoveryCheckpointStorage,
}

impl ParserStateFinish {
    /// Take the checkpoints of a tracked state for a failure that recovery
    /// will read. Untracked states finish without checkpoints and must
    /// never reach a `GeneratedParseFailure` construction.
    #[requires(matches!(self.recovery_checkpoints, RecoveryCheckpointStorage::Strict(_)))]
    #[ensures(self.recovery_checkpoints.is_none())]
    fn tracked_recovery_checkpoints(&mut self) -> RecoveryCheckpointIndex {
        match std::mem::take(&mut self.recovery_checkpoints) {
            RecoveryCheckpointStorage::Strict(index) => index,
            _ => panic!("a strict failure must carry its own checkpoint index"),
        }
    }

    #[requires(matches!(self.recovery_checkpoints, RecoveryCheckpointStorage::Full(_)))]
    #[ensures(self.recovery_checkpoints.is_some())]
    fn recovery_checkpoints_for_positions(
        &self,
        recovery_location: TokenLocation,
        reported_location: TokenLocation,
    ) -> Vec<RecoveryCheckpoint> {
        self.recovery_checkpoints
            .full()
            .expect("a failure that recovery reads comes from a tracked state")
            .checkpoints_for_positions(recovery_location, reported_location)
    }
}

/// Strict retries never receive memo entries from a repair trial. Full trials
/// need the observation graph because their memo entries can come from an
/// earlier trial.
#[invariant(::None => true)]
#[invariant(::Strict(_) => true)]
#[invariant(::Full(_) => true)]
#[derive(Debug, Clone, Default)]
pub(super) enum RecoveryCheckpointStorage {
    #[default]
    None,
    Strict(RecoveryCheckpointIndex),
    Full(RecoveryCheckpointCollection),
}

impl RecoveryCheckpointStorage {
    #[requires(true)]
    #[ensures(ret == matches!(self, Self::None))]
    fn is_none(&self) -> bool {
        matches!(self, Self::None)
    }

    #[requires(true)]
    #[ensures(ret == !self.is_none())]
    fn is_some(&self) -> bool {
        !self.is_none()
    }

    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self, Self::Full(_)))]
    fn full(&self) -> Option<&RecoveryCheckpointCollection> {
        match self {
            Self::Full(collection) => Some(collection),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(ret.is_some() == old(matches!(self, Self::Full(_))))]
    fn full_mut(&mut self) -> Option<&mut RecoveryCheckpointCollection> {
        match self {
            Self::Full(collection) => Some(collection),
            _ => None,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ParserCheckpoint {
    warning_count: usize,
    warning_history: WarningHistory,
    construction_trace: AcceptedConstructionTraceCheckpoint,
    syntax_context_count: usize,
    syntax_rule_count: usize,
    recovery: Option<ParserRecoveryCheckpoint>,
    trace_save: bool,
}

/// The tokens of one complete item of a `#[recovery_boundary]` repetition.
#[invariant(start <= end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct CompletedRecoveryBoundary {
    pub(super) start: TokenLocation,
    pub(super) end: TokenLocation,
}

#[invariant(active_recovery_directive.as_ref().is_none_or(|active| active.directive.fail_token_index <= active.directive.resume_token_index))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ParserRecoveryCheckpoint {
    consumed_recovery_directives: usize,
    active_recovery_directive: Option<ActiveRecoveryDirective>,
    abandoned_range_count: usize,
    completed_boundary_count: usize,
}

#[invariant(!construct.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct SyntaxContextFrame {
    construct: &'static str,
    start_location: TokenLocation,
    byte_start: usize,
}

impl std::hash::Hash for SyntaxContextFrame {
    #[requires(true)]
    #[ensures(true)]
    fn hash<H: std::hash::Hasher>(&self, state: &mut H) {
        std::hash::Hash::hash(&self.construct, state);
        std::hash::Hash::hash(&self.byte_start, state);
    }
}

impl SyntaxContextFrame {
    #[requires(!construct.is_empty())]
    #[ensures(ret.construct == construct)]
    #[ensures(ret.byte_start == byte_start)]
    pub(super) fn new(
        construct: &'static str,
        start_location: TokenLocation,
        byte_start: usize,
    ) -> Self {
        new!(SyntaxContextFrame {
            construct,
            start_location,
            byte_start,
        })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub(super) fn construct(&self) -> &'static str {
        self.construct
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn byte_start(&self) -> usize {
        self.byte_start
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct SyntaxRuleFrame {
    pub(super) instance: RuleInstance,
    recovery_enabled: bool,
}

impl SyntaxRuleFrame {
    #[requires(true)]
    #[ensures(ret.instance == instance && ret.recovery_enabled == recovery_enabled)]
    pub(super) fn new(instance: RuleInstance, recovery_enabled: bool) -> Self {
        Self {
            instance,
            recovery_enabled,
        }
    }

    #[requires(true)]
    #[ensures(ret == self.instance.rule)]
    pub(super) fn rule(&self) -> &'static str {
        self.instance.rule
    }

    #[requires(true)]
    #[ensures(ret == self.recovery_enabled)]
    pub(super) fn recovery_enabled(&self) -> bool {
        self.recovery_enabled
    }
}

/// Where a rule continues after a recovery directive moves over its tokens.
///
/// A return sorts after each field: at one token, recovery tries the sites that can still read
/// the token before the sites that only leave the rule.
#[invariant(::Field => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub(super) enum ResumeTarget {
    /// Parse the field at this parser step, and leave out the fields before it.
    Field { step: usize },
    /// Leave out all the remaining fields, and return to the enclosing rule.
    Return,
}

impl ResumeTarget {
    /// True when the rule still parses or passes the field at `step` under this directive.
    #[requires(true)]
    #[ensures(self == Self::Return -> ret)]
    fn reaches(self, step: usize) -> bool {
        match self {
            Self::Field { step: target } => step <= target,
            Self::Return => true,
        }
    }

    #[requires(true)]
    #[ensures(ret -> self.reaches(step))]
    fn resumes_at(self, step: usize) -> bool {
        self == Self::Field { step }
    }

    /// True when the directive leaves out the field at `step`.
    #[requires(true)]
    #[ensures(ret == (self.reaches(step) && !self.resumes_at(step)))]
    fn passes(self, step: usize) -> bool {
        self.reaches(step) && !self.resumes_at(step)
    }
}

#[invariant(!instance.rule.is_empty())]
#[invariant(fail_token_index <= resume_token_index)]
#[invariant(match (kind, boundary_unwind_start_token_index) {
    (RecoveryDirectiveKind::Local, None) => true,
    (RecoveryDirectiveKind::BoundaryResync, Some(start)) => *start < *resume_token_index,
    _ => false,
})]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RecoveryDirective {
    kind: RecoveryDirectiveKind,
    boundary_unwind_start_token_index: Option<TokenLocation>,
    instance: RuleInstance,
    fail_token_index: TokenLocation,
    natural_stop_enabled: bool,
    resume_token_index: TokenLocation,
    resume_target: ResumeTarget,
    error_index: usize,
    error: Rc<SyntaxError>,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum RecoveryDirectiveKind {
    Local,
    BoundaryResync,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum RecoveryCheckpointKind {
    FieldStart,
    Trailing,
}

#[invariant(!instance.rule.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct RecoveryCheckpoint {
    instance: RuleInstance,
    token_index: TokenLocation,
    field_index: usize,
    kind: RecoveryCheckpointKind,
}

impl RecoveryCheckpoint {
    #[requires(true)]
    #[ensures(ret.instance == instance)]
    #[ensures(ret.token_index == token_index)]
    #[ensures(ret.field_index == field_index)]
    #[ensures(ret.kind == kind)]
    fn new(
        instance: RuleInstance,
        token_index: TokenLocation,
        field_index: usize,
        kind: RecoveryCheckpointKind,
    ) -> Self {
        new!(RecoveryCheckpoint {
            instance,
            token_index,
            field_index,
            kind,
        })
    }

    #[requires(true)]
    #[ensures(ret.instance == self.instance)]
    #[ensures(ret.token_index == self.token_index)]
    fn site(&self) -> RecoveryCheckpointSite {
        new!(RecoveryCheckpointSite {
            instance: self.instance,
            token_index: self.token_index,
        })
    }
}

#[invariant(!instance.rule.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct RecoveryCheckpointSite {
    instance: RuleInstance,
    token_index: TokenLocation,
}

#[invariant(true)]
#[derive(Debug, Clone, Default)]
pub(super) struct RecoveryCheckpointIndex {
    minimum_field_indices: FxHashMap<RecoveryCheckpointSite, usize>,
    #[cfg(any(test, feature = "expensive_contracts"))]
    checkpoints: Vec<RecoveryCheckpoint>,
    #[cfg(any(test, feature = "expensive_contracts"))]
    checkpoint_set: FxHashSet<RecoveryCheckpoint>,
}

impl RecoveryCheckpointIndex {
    #[requires(true)]
    #[ensures(self.minimum_field_indices.get(&old(checkpoint.site())).is_some_and(|minimum| *minimum <= old(checkpoint.field_index)))]
    fn record(&mut self, checkpoint: RecoveryCheckpoint) {
        self.minimum_field_indices
            .entry(checkpoint.site())
            .and_modify(|minimum| *minimum = (*minimum).min(checkpoint.field_index))
            .or_insert(checkpoint.field_index);
        #[cfg(any(test, feature = "expensive_contracts"))]
        if self.checkpoint_set.insert(checkpoint.clone()) {
            self.checkpoints.push(checkpoint);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    #[cfg_attr(feature = "expensive_contracts", expensive_ensures(
        ret.checkpoints.iter().all(|checkpoint| {
            ret.minimum_field_indices
                .get(&checkpoint.site())
                .is_some_and(|minimum| *minimum <= checkpoint.field_index)
        })
    ))]
    pub(super) fn from_checkpoints(checkpoints: Vec<RecoveryCheckpoint>) -> Self {
        let mut index = Self::default();
        for checkpoint in checkpoints {
            index.record(checkpoint);
        }
        index
    }

    #[requires(true)]
    #[ensures(true)]
    #[cfg_attr(feature = "expensive_contracts", expensive_ensures(
        ret == self.contains_witness(instance, token_index, resume_target)
    ))]
    fn contains_local_exact_site(
        &self,
        instance: RuleInstance,
        token_index: TokenLocation,
        resume_target: ResumeTarget,
    ) -> bool {
        let site = new!(RecoveryCheckpointSite {
            instance,
            token_index,
        });
        let found = self
            .minimum_field_indices
            .get(&site)
            .is_some_and(|minimum| resume_target.reaches(*minimum));
        #[cfg(all(test, not(feature = "expensive_contracts")))]
        assert_eq!(
            found,
            self.contains_witness(instance, token_index, resume_target)
        );
        found
    }

    #[cfg(any(test, feature = "expensive_contracts"))]
    #[requires(true)]
    #[ensures(true)]
    fn contains_witness(
        &self,
        instance: RuleInstance,
        token_index: TokenLocation,
        resume_target: ResumeTarget,
    ) -> bool {
        self.checkpoints.iter().any(|checkpoint| {
            checkpoint.instance == instance
                && checkpoint.token_index == token_index
                && resume_target.reaches(checkpoint.field_index)
        })
    }

    #[cfg(feature = "expensive_contracts")]
    #[requires(true)]
    #[ensures(true)]
    fn iter(&self) -> impl Iterator<Item = &RecoveryCheckpoint> {
        self.checkpoints.iter()
    }
}

#[invariant(*effective_fail_token_index <= directive.fail_token_index)]
#[invariant(*effective_fail_token_index <= directive.resume_token_index)]
#[invariant(matches!(directive.kind, RecoveryDirectiveKind::Local) || *effective_fail_token_index < directive.resume_token_index)]
#[invariant(*skipped_item_emitted -> directive.error_index < usize::MAX)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ActiveRecoveryDirective {
    directive: RecoveryDirective,
    effective_fail_token_index: TokenLocation,
    skipped_item_emitted: bool,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum RecoveryFieldActionKind {
    Abandon,
    /// Consume the active directive's claimed range, then abandon the field with a skipped item
    /// built from the range the input actually moved over.
    SkipThrough,
    BoundaryResync,
    Resume,
}

#[invariant(item.as_ref().is_none_or(|item| item.recovery_error_index().is_some()))]
#[invariant(match kind {
    RecoveryFieldActionKind::Abandon => resume_token_index.is_none(),
    RecoveryFieldActionKind::SkipThrough => item.is_none()
        && resume_token_index.is_some_and(|index| index < TokenLocation::eof(usize::MAX)),
    RecoveryFieldActionKind::BoundaryResync => item.is_some()
        && resume_token_index.is_some_and(|index| index < TokenLocation::eof(usize::MAX)),
    RecoveryFieldActionKind::Resume =>
        resume_token_index.is_some_and(|index| index < TokenLocation::eof(usize::MAX)),
})]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RecoveryFieldAction {
    kind: RecoveryFieldActionKind,
    item: Option<SyntaxRecoveryItem>,
    resume_token_index: Option<TokenLocation>,
}

impl RecoveryFieldAction {
    #[requires(true)]
    #[ensures(ret.kind == RecoveryFieldActionKind::Abandon)]
    pub(super) fn abandon(item: Option<SyntaxRecoveryItem>) -> Self {
        new!(RecoveryFieldAction {
            kind: RecoveryFieldActionKind::Abandon,
            item,
            resume_token_index: None,
        })
    }

    /// The item is deliberately absent: it is built after the caller has advanced, from the
    /// range the input actually covered (see `ParserState::skipped_item_for_advance`).
    #[requires(resume_token_index < TokenLocation::eof(usize::MAX))]
    #[ensures(ret.kind == RecoveryFieldActionKind::SkipThrough)]
    pub(super) fn skip_through(resume_token_index: TokenLocation) -> Self {
        new!(RecoveryFieldAction {
            kind: RecoveryFieldActionKind::SkipThrough,
            item: None,
            resume_token_index: Some(resume_token_index),
        })
    }

    #[requires(resume_token_index < TokenLocation::eof(usize::MAX))]
    #[ensures(ret.kind == RecoveryFieldActionKind::BoundaryResync)]
    pub(super) fn boundary_resync(
        item: SyntaxRecoveryItem,
        resume_token_index: TokenLocation,
    ) -> Self {
        new!(RecoveryFieldAction {
            kind: RecoveryFieldActionKind::BoundaryResync,
            item: Some(item),
            resume_token_index: Some(resume_token_index),
        })
    }

    #[requires(resume_token_index < TokenLocation::eof(usize::MAX))]
    #[ensures(ret.kind == RecoveryFieldActionKind::Resume)]
    pub(super) fn resume(
        item: Option<SyntaxRecoveryItem>,
        resume_token_index: TokenLocation,
    ) -> Self {
        new!(RecoveryFieldAction {
            kind: RecoveryFieldActionKind::Resume,
            item,
            resume_token_index: Some(resume_token_index),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn into_parts(
        self,
    ) -> (
        RecoveryFieldActionKind,
        Option<SyntaxRecoveryItem>,
        Option<TokenLocation>,
    ) {
        let data!(RecoveryFieldAction {
            kind,
            item,
            resume_token_index,
        }) = self.into_data();
        (kind, item, resume_token_index)
    }
}

impl RecoveryDirective {
    #[requires(fail_token_index <= resume_token_index)]
    #[ensures(ret.instance == instance)]
    #[ensures(ret.fail_token_index == fail_token_index)]
    #[ensures(ret.resume_token_index == resume_token_index)]
    #[allow(clippy::too_many_arguments)]
    pub(super) fn new(
        instance: RuleInstance,
        fail_token_index: TokenLocation,
        resume_token_index: TokenLocation,
        resume_target: ResumeTarget,
        error_index: usize,
        error: SyntaxError,
    ) -> Self {
        Self::new_shared(
            instance,
            fail_token_index,
            resume_token_index,
            resume_target,
            error_index,
            Rc::new(error),
        )
    }

    #[requires(fail_token_index <= resume_token_index)]
    #[ensures(ret.instance == instance)]
    #[ensures(Rc::ptr_eq(&ret.error, &old(error.clone())))]
    #[allow(clippy::too_many_arguments)]
    fn new_shared(
        instance: RuleInstance,
        fail_token_index: TokenLocation,
        resume_token_index: TokenLocation,
        resume_target: ResumeTarget,
        error_index: usize,
        error: Rc<SyntaxError>,
    ) -> Self {
        new!(RecoveryDirective {
            kind: RecoveryDirectiveKind::Local,
            boundary_unwind_start_token_index: None,
            instance,
            fail_token_index,
            natural_stop_enabled: false,
            resume_token_index,
            resume_target,
            error_index,
            error,
        })
    }

    #[requires(unwind_start_token_index < self.resume_token_index)]
    #[ensures(ret.kind == RecoveryDirectiveKind::BoundaryResync)]
    #[ensures(ret.boundary_unwind_start_token_index == Some(unwind_start_token_index))]
    fn into_boundary_resync(self, unwind_start_token_index: TokenLocation) -> Self {
        self.with_data(data! {
            kind: RecoveryDirectiveKind::BoundaryResync,
            boundary_unwind_start_token_index: Some(unwind_start_token_index),
        })
    }

    /// The place of this directive, without its trial mode and its error.
    #[requires(true)]
    #[ensures(ret.instance == self.instance && ret.resume_token_index == self.resume_token_index)]
    fn site(&self) -> RecoverySiteKey {
        new!(RecoverySiteKey {
            kind: self.kind,
            boundary_unwind_start_token_index: self.boundary_unwind_start_token_index,
            instance: self.instance,
            fail_token_index: self.fail_token_index,
            resume_token_index: self.resume_token_index,
            resume_target: self.resume_target,
        })
    }

    #[requires(true)]
    #[ensures(ret.natural_stop_enabled)]
    fn with_natural_stop_enabled(self) -> Self {
        self.with_data(data! { natural_stop_enabled: true })
    }

    #[requires(true)]
    #[ensures(ret -> input_location <= self.fail_token_index)]
    #[ensures(ret -> (self.resume_token_index > input_location || (self.resume_token_index == self.fail_token_index && input_location == self.fail_token_index)))]
    fn can_fire_at(&self, input_location: TokenLocation) -> bool {
        input_location <= self.fail_token_index
            && (self.fail_token_index < self.resume_token_index
                || input_location == self.fail_token_index)
    }
}

#[derive(Clone)]
#[invariant(true)]
pub(super) struct SyntaxMemoValue {
    value: Rc<dyn Any>,
}

type StrictSyntaxMemoKey = RuleInstance;
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct RecoverySyntaxMemoKey {
    instance: RuleInstance,
    trial_id: usize,
    recovery_index: usize,
}
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct RecoverySyntaxMemoInProgressKey {
    instance: RuleInstance,
    recovery_index: usize,
}

impl fmt::Debug for SyntaxMemoValue {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("SyntaxMemoValue(..)")
    }
}

impl SyntaxMemoValue {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn from_shared(value: Rc<dyn Any>) -> Self {
        Self { value }
    }
}

#[requires(true)]
#[ensures(true)]
fn new_history_serial() -> usize {
    #[cfg(test)]
    {
        recovery_history_tests::fresh_history_serial()
    }
    #[cfg(not(test))]
    {
        0
    }
}

#[invariant(start_location <= end_location, "memo success must not rewind input")]
#[invariant(end_location <= observed_failure_upper_bound)]
#[invariant(recovery_index <= consumed_recovery_directives)]
#[invariant(effective_fail_token_indices.len() == consumed_recovery_directives - recovery_index)]
#[derive(Debug, Clone)]
pub(super) struct SyntaxMemoSuccess<'tokens> {
    // The invariant macro does not propagate field-level cfg attributes to its generated data
    // type. The serial therefore stays in non-test builds, where it is always zero.
    #[cfg_attr(not(test), allow(dead_code))]
    history_serial: usize,
    start_location: TokenLocation,
    end_location: TokenLocation,
    observed_failure_upper_bound: TokenLocation,
    recovery_index: usize,
    consumed_recovery_directives: usize,
    effective_fail_token_indices: Vec<TokenLocation>,
    value: SyntaxMemoValue,
    side_effects: SyntaxMemoSideEffects<'tokens>,
    rule_observation_node: Option<Rc<SyntaxRuleObservationNode>>,
}

#[invariant(start_location <= end_location)]
#[invariant(start_location <= exit_location)]
#[invariant(end_location <= observed_failure_upper_bound)]
#[derive(Debug, Clone)]
struct SyntaxMemoFailure<'tokens> {
    // The invariant macro does not propagate field-level cfg attributes to its generated data
    // type. The serial therefore stays in non-test builds, where it is always zero.
    #[cfg_attr(not(test), allow(dead_code))]
    history_serial: usize,
    start_location: TokenLocation,
    end_location: TokenLocation,
    observed_failure_upper_bound: TokenLocation,
    /// The cursor location the live rule had reached when it failed: the
    /// end of the span its live failure exit reported. `end_location`
    /// stays the (wider) extent the failure looked at, which
    /// `memo_range_is_reusable` needs (#1168).
    exit_location: TokenLocation,
    /// The rule stack of the caller that evaluated the rule. The rule stack of the error and
    /// of the diagnostic observations extend it.
    caller_rules: SharedStack<SyntaxRuleFrame>,
    error: SyntaxParseError<'tokens>,
    recovery_checkpoint_observations: Option<Rc<SyntaxRecoveryCheckpointObservations>>,
    diagnostic_observations: Option<SyntaxDiagnosticReplay<'tokens>>,
    rule_observation_node: Option<Rc<SyntaxRuleObservationNode>>,
}

impl<'tokens> SyntaxMemoFailure<'tokens> {
    /// The memoized error as the rule reports it to the caller whose rule stack is
    /// `caller_rules`.
    #[requires(true)]
    #[ensures(true)]
    pub(in crate::grammar) fn into_error_for(
        self,
        caller_rules: &SharedStack<SyntaxRuleFrame>,
    ) -> SyntaxParseError<'tokens> {
        let data = self.into_data();
        data.error
            .with_rule_stack_moved(data.caller_rules.len(), caller_rules)
    }
}

#[invariant(start_location < end_location)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct BoundaryAbandonedRange {
    start_location: TokenLocation,
    end_location: TokenLocation,
}

impl BoundaryAbandonedRange {
    #[requires(start_location < end_location)]
    #[ensures(ret.start_location == start_location)]
    #[ensures(ret.end_location == end_location)]
    fn new(start_location: TokenLocation, end_location: TokenLocation) -> Self {
        new!(BoundaryAbandonedRange {
            start_location,
            end_location,
        })
    }

    #[requires(start_location <= end_location)]
    #[ensures(true)]
    fn intersects(self, start_location: TokenLocation, end_location: TokenLocation) -> bool {
        if start_location == end_location {
            self.start_location <= start_location && start_location < self.end_location
        } else {
            start_location < self.end_location && self.start_location < end_location
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone)]
struct WarningHistory {
    head: Option<Rc<WarningHistoryNode>>,
    len: usize,
}

#[invariant(true)]
#[derive(Debug)]
struct WarningHistoryNode {
    warning: SyntaxWarning,
    parent: Option<Rc<WarningHistoryNode>>,
}

#[invariant(self.head.is_some() == (self.len > 0))]
impl WarningHistory {
    #[requires(true)]
    #[ensures(ret.len == 0 && ret.head.is_none())]
    fn empty() -> Self {
        Self { head: None, len: 0 }
    }

    #[requires(true)]
    #[ensures(self.len == old(self.len) + 1)]
    fn push(&mut self, warning: SyntaxWarning) {
        self.head = Some(Rc::new(WarningHistoryNode {
            warning,
            parent: self.head.take(),
        }));
        self.len += 1;
    }

    #[requires(true)]
    #[ensures(ret == self.len)]
    fn len(&self) -> usize {
        self.len
    }

    #[requires(true)]
    #[ensures(true)]
    fn iter(&self) -> impl Iterator<Item = &SyntaxWarning> {
        std::iter::successors(self.head.as_deref(), |node| node.parent.as_deref())
            .map(|node| &node.warning)
    }

    #[requires(start <= end && end <= self.len)]
    #[ensures(ret.len() == end - start)]
    fn slice(&self, start: usize, end: usize) -> Vec<SyntaxWarning> {
        let mut warnings = self
            .iter()
            .skip(self.len - end)
            .take(end - start)
            .cloned()
            .collect::<Vec<_>>();
        warnings.reverse();
        warnings
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret.len == old(warnings.len()))]
    fn from_vec(warnings: Vec<SyntaxWarning>) -> Self {
        let mut history = Self::empty();
        for warning in warnings {
            history.push(warning);
        }
        history
    }
}

impl PartialEq for WarningHistory {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        self.len == other.len && self.iter().eq(other.iter())
    }
}

impl Eq for WarningHistory {}

impl Drop for WarningHistory {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.len = 0;
        let mut current = self.head.take();
        while let Some(node) = current {
            let Ok(node) = Rc::try_unwrap(node) else {
                break;
            };
            current = node.parent;
        }
    }
}

#[invariant(start <= end && *end <= history.len)]
#[derive(Debug, Clone)]
pub(super) struct WarningSegment {
    history: WarningHistory,
    start: usize,
    end: usize,
}

impl WarningSegment {
    #[requires(start <= end && end <= history.len)]
    #[ensures(ret.start == start && ret.end == end)]
    fn new(history: WarningHistory, start: usize, end: usize) -> Self {
        new!(WarningSegment {
            history,
            start,
            end,
        })
    }

    #[requires(true)]
    #[ensures(ret.len() == self.end - self.start)]
    fn to_vec(&self) -> Vec<SyntaxWarning> {
        #[cfg(any(test, feature = "parser_work_counters"))]
        note_recovery_warning_copies(self.len());
        self.history.slice(self.start, self.end)
    }

    #[requires(true)]
    #[ensures(ret == self.end - self.start)]
    fn len(&self) -> usize {
        self.end - self.start
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret.len() == old(warnings.len()))]
    fn from_vec(warnings: Vec<SyntaxWarning>) -> Self {
        let end = warnings.len();
        Self::new(WarningHistory::from_vec(warnings), 0, end)
    }
}

#[invariant(true)]
#[derive(Debug, Clone)]
struct SyntaxMemoSideEffects<'tokens> {
    warnings: WarningSegment,
    accepted_construction_trace: MemoAcceptedConstructionTrace,
    recovery_checkpoint_observations: Option<Rc<SyntaxRecoveryCheckpointObservations>>,
    /// The rule stack of the caller that evaluated the rule; the rule stacks of the
    /// diagnostic observations extend it.
    caller_rules: SharedStack<SyntaxRuleFrame>,
    diagnostic_observations: Option<SyntaxDiagnosticReplay<'tokens>>,
}

#[invariant(minimum_start <= maximum_start)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RuleObservationBounds {
    minimum_start: TokenLocation,
    maximum_start: TokenLocation,
}

impl RuleObservationBounds {
    #[requires(minimum_start <= maximum_start)]
    #[ensures(ret.minimum_start == minimum_start && ret.maximum_start == maximum_start)]
    fn new(minimum_start: TokenLocation, maximum_start: TokenLocation) -> Self {
        new!(RuleObservationBounds {
            minimum_start,
            maximum_start,
        })
    }

    #[requires(true)]
    #[ensures(ret.minimum_start <= self.minimum_start && ret.maximum_start >= self.maximum_start)]
    fn include(self, other: Self) -> Self {
        new!(RuleObservationBounds {
            minimum_start: self.minimum_start.min(other.minimum_start),
            maximum_start: self.maximum_start.max(other.maximum_start),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_disjoint_from(self, other: Self) -> bool {
        self.maximum_start < other.minimum_start || other.maximum_start < self.minimum_start
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SyntaxRuleObservationNodeId(NonZeroUsize);

#[invariant(true)]
struct SyntaxRuleObservationChildren {
    children: Box<[Rc<SyntaxRuleObservationNode>]>,
}

impl SyntaxRuleObservationChildren {
    #[requires(true)]
    #[ensures(true)]
    fn from_vec(children: Vec<Rc<SyntaxRuleObservationNode>>) -> Self {
        Self {
            children: children.into_boxed_slice(),
        }
    }

    #[requires(true)]
    #[ensures(self.children.is_empty())]
    fn take(&mut self) -> Vec<Rc<SyntaxRuleObservationNode>> {
        std::mem::take(&mut self.children).into_vec()
    }
}

impl std::ops::Deref for SyntaxRuleObservationChildren {
    type Target = [Rc<SyntaxRuleObservationNode>];

    #[requires(true)]
    #[ensures(true)]
    fn deref(&self) -> &Self::Target {
        &self.children
    }
}

impl fmt::Debug for SyntaxRuleObservationChildren {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SyntaxRuleObservationChildren")
            .field("len", &self.children.len())
            .finish()
    }
}

impl Drop for SyntaxRuleObservationChildren {
    #[requires(true)]
    #[ensures(self.children.is_empty())]
    fn drop(&mut self) {
        if self.children.is_empty() {
            return;
        }
        let mut pending = vec![self.take()];
        while let Some(children) = pending.pop() {
            for child in children {
                if let Some(node) = Rc::into_inner(child) {
                    let mut descendants = node.into_data().children;
                    pending.push(descendants.take());
                }
            }
        }
    }
}

#[invariant(observed_bounds.minimum_start <= observation.start && observation.start <= observed_bounds.maximum_start)]
#[derive(Debug)]
struct SyntaxRuleObservationNode {
    id: SyntaxRuleObservationNodeId,
    observation: RuleInstance,
    observed_bounds: RuleObservationBounds,
    children: SyntaxRuleObservationChildren,
}

#[invariant(::Strict { .. } => true)]
#[invariant(::Recovered { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum SyntaxDiagnosticObservationId {
    // Strict nodes never cross states; frame counters are state-local.
    Strict {
        frame_id: NonZeroUsize,
    },
    // Trial IDs are unique across states sharing the recovery memo store.
    Recovered {
        trial_id: NonZeroUsize,
        frame_id: NonZeroUsize,
    },
}

#[invariant(frame_depth > &0)]
#[derive(Debug)]
struct SyntaxDiagnosticFrameMark {
    frame_id: SyntaxDiagnosticObservationId,
    frame_depth: usize,
    observation_len: usize,
}

#[invariant(true)]
#[derive(Debug, Clone, Default)]
struct DiagnosticCandidateGeneration<'tokens> {
    furthest: Option<TokenLocation>,
    candidates: Vec<SyntaxParseError<'tokens>>,
    hash_buckets: HashMap<u64, Vec<usize>>,
}

#[invariant(::Push { .. } => true)]
#[invariant(::Extent { .. } => true)]
#[invariant(::ReplaceGeneration(_) => true)]
#[derive(Debug, Clone)]
enum DiagnosticCandidateUndo<'tokens> {
    Push {
        hash: Option<u64>,
        previous_furthest: Option<TokenLocation>,
    },
    Extent {
        index: usize,
        previous: SyntaxParseError<'tokens>,
    },
    ReplaceGeneration(Box<DiagnosticCandidateGeneration<'tokens>>),
}

/// Ordered diagnostic candidates with transactional generations. The undo log
/// retains the old generation only when a farther failure replaces it, so a
/// checkpoint never clones the candidate vector or its hash buckets.
#[invariant(true)]
#[derive(Debug, Clone, Default)]
struct DiagnosticCandidateCollection<'tokens> {
    generation: DiagnosticCandidateGeneration<'tokens>,
    undo: Vec<DiagnosticCandidateUndo<'tokens>>,
}

impl<'tokens> DiagnosticCandidateCollection<'tokens> {
    #[requires(true)]
    #[ensures(ret == self.undo.len())]
    fn mark(&self) -> usize {
        self.undo.len()
    }

    #[requires(true)]
    #[ensures(ret == self.generation.candidates.len())]
    fn len(&self) -> usize {
        self.generation.candidates.len()
    }

    #[requires(true)]
    #[ensures(ret == self.generation.furthest)]
    fn furthest(&self) -> Option<TokenLocation> {
        self.generation.furthest
    }

    #[requires(true)]
    #[ensures(ret.len() == self.len())]
    fn snapshot(&self) -> Vec<SyntaxParseError<'tokens>> {
        self.generation.candidates.clone()
    }

    #[requires(true)]
    #[ensures(true)]
    fn iter(&self) -> std::slice::Iter<'_, SyntaxParseError<'tokens>> {
        self.generation.candidates.iter()
    }

    #[requires(true)]
    #[ensures(self.generation.furthest == old(self.generation.furthest).max(Some(old(error.failure_location()))))]
    fn merge(&mut self, error: SyntaxParseError<'tokens>) {
        let location = error.failure_location();
        match self.generation.furthest.cmp(&Some(location)) {
            std::cmp::Ordering::Less => {
                let previous = std::mem::take(&mut self.generation);
                self.undo
                    .push(DiagnosticCandidateUndo::ReplaceGeneration(Box::new(
                        previous,
                    )));
                self.generation.furthest = Some(location);
                self.push(error);
            }
            std::cmp::Ordering::Equal => {
                let hash = error.parser_candidate_hash_for_dedup();
                let duplicate = hash.and_then(|hash| {
                    self.generation.hash_buckets.get(&hash).and_then(|indices| {
                        indices.iter().copied().find(|index| {
                            self.generation.candidates[*index].same_parser_candidate(&error)
                        })
                    })
                });
                if let Some(index) = duplicate {
                    let previous = self.generation.candidates[index].clone();
                    let old_site = previous.site();
                    self.generation.candidates[index].keep_larger_extent(error.site());
                    if self.generation.candidates[index].site() != old_site {
                        self.undo
                            .push(DiagnosticCandidateUndo::Extent { index, previous });
                    }
                } else {
                    self.push(error);
                }
            }
            std::cmp::Ordering::Greater => {}
        }
    }

    #[requires(Some(error.failure_location()) == self.generation.furthest)]
    #[ensures(self.len() == old(self.len()) + 1)]
    fn push(&mut self, error: SyntaxParseError<'tokens>) {
        let hash = error.parser_candidate_hash_for_dedup();
        let previous_furthest = self.generation.furthest;
        let index = self.generation.candidates.len();
        self.generation.candidates.push(error);
        if let Some(hash) = hash {
            self.generation
                .hash_buckets
                .entry(hash)
                .or_default()
                .push(index);
        }
        self.undo.push(DiagnosticCandidateUndo::Push {
            hash,
            previous_furthest,
        });
        #[cfg(any(test, feature = "parser_work_counters"))]
        note_recovery_candidate_insertion(self.generation.candidates.len());
    }

    #[requires(mark <= self.undo.len())]
    #[ensures(self.undo.len() == mark)]
    fn restore(&mut self, mark: usize) {
        while self.undo.len() > mark {
            match self.undo.pop().expect("checked undo mark") {
                DiagnosticCandidateUndo::Push {
                    hash,
                    previous_furthest,
                } => {
                    let index = self.generation.candidates.len() - 1;
                    self.generation.candidates.pop();
                    if let Some(hash) = hash {
                        let remove_bucket = {
                            let indices = self
                                .generation
                                .hash_buckets
                                .get_mut(&hash)
                                .expect("pushed candidate has a hash bucket");
                            assert_eq!(indices.pop(), Some(index));
                            indices.is_empty()
                        };
                        if remove_bucket {
                            self.generation.hash_buckets.remove(&hash);
                        }
                    }
                    self.generation.furthest = previous_furthest;
                }
                DiagnosticCandidateUndo::Extent { index, previous } => {
                    self.generation.candidates[index] = previous;
                }
                DiagnosticCandidateUndo::ReplaceGeneration(previous) => {
                    self.generation = *previous;
                }
            }
        }
    }
}

impl<'tokens> std::ops::Deref for DiagnosticCandidateCollection<'tokens> {
    type Target = [SyntaxParseError<'tokens>];

    #[requires(true)]
    #[ensures(true)]
    fn deref(&self) -> &Self::Target {
        &self.generation.candidates
    }
}

// A checkpoint describes a prior diagnostic transaction state; all combinations
// are representable, but restoration checks its live frame and journal bounds.
#[invariant(true)]
#[derive(Debug)]
pub(super) struct SyntaxDiagnosticCheckpoint {
    candidate_mark: usize,
    replay_log_len: usize,
    root_observation_len: usize,
    frame: Option<SyntaxDiagnosticFrameMark>,
}

/// An owned observation run whose last owner disposes of its descendants iteratively.
#[invariant(true)]
struct SyntaxDiagnosticObservationRun<'tokens> {
    observations: Box<[SyntaxDiagnosticObservation<'tokens>]>,
}

impl<'tokens> SyntaxDiagnosticObservationRun<'tokens> {
    #[requires(true)]
    #[ensures(true)]
    fn from_vec(observations: Vec<SyntaxDiagnosticObservation<'tokens>>) -> Self {
        Self {
            observations: observations.into_boxed_slice(),
        }
    }

    #[requires(true)]
    #[ensures(self.observations.is_empty())]
    fn take(&mut self) -> Vec<SyntaxDiagnosticObservation<'tokens>> {
        std::mem::take(&mut self.observations).into_vec()
    }
}

impl<'tokens> std::ops::Deref for SyntaxDiagnosticObservationRun<'tokens> {
    type Target = [SyntaxDiagnosticObservation<'tokens>];

    #[requires(true)]
    #[ensures(true)]
    fn deref(&self) -> &Self::Target {
        &self.observations
    }
}

impl<'tokens> fmt::Debug for SyntaxDiagnosticObservationRun<'tokens> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SyntaxDiagnosticObservationRun")
            .field("len", &self.observations.len())
            .finish()
    }
}

impl<'tokens> Drop for SyntaxDiagnosticObservationRun<'tokens> {
    #[requires(true)]
    #[ensures(self.observations.is_empty())]
    fn drop(&mut self) {
        if self.observations.is_empty() {
            return;
        }
        let mut pending = vec![self.take()];
        while let Some(run) = pending.pop() {
            for observation in run {
                match observation.into_data() {
                    data!(SyntaxDiagnosticObservation::Nested(replay)) => {
                        let data!(SyntaxDiagnosticReplay { observations, .. }) = replay.into_data();
                        if let Some(node) = Rc::into_inner(observations) {
                            let data!(SyntaxDiagnosticObservations {
                                observations: mut run,
                                ..
                            }) = node.into_data();
                            pending.push(run.take());
                        }
                    }
                    data!(SyntaxDiagnosticObservation::Restricted { observations, .. }) => {
                        if let Some(mut run) = Rc::into_inner(observations) {
                            pending.push(run.take());
                        }
                    }
                    data!(SyntaxDiagnosticObservation::Candidate(_))
                    | data!(SyntaxDiagnosticObservation::Preserved(_)) => {}
                }
            }
        }
    }
}

/// The diagnostic candidates that one evaluation of a memoized rule recorded, with the
/// nested rules that it called, in order.
///
/// The rule stacks of the candidates extend the rule stack of the caller at the start of the
/// evaluation, which has `caller_rule_len` frames. The frames above it belong to the rule,
/// and they are the same for every caller.
#[invariant(!observations.is_empty())]
struct SyntaxDiagnosticObservations<'tokens> {
    id: SyntaxDiagnosticObservationId,
    caller_rule_len: usize,
    observations: SyntaxDiagnosticObservationRun<'tokens>,
    /// No candidate in these observations starts after this position (see
    /// [`furthest_candidate_start`]). Computed when first needed.
    furthest_start: std::cell::OnceCell<Option<TokenLocation>>,
}

impl<'tokens> fmt::Debug for SyntaxDiagnosticObservations<'tokens> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SyntaxDiagnosticObservations")
            .field("id", &self.id)
            .field("caller_rule_len", &self.caller_rule_len)
            .field("observations", &self.observations.len())
            .finish()
    }
}

/// Observations of a nested rule, with the rule stack at the point where the enclosing
/// evaluation invoked them. That stack extends the caller of the enclosing observations. The
/// observations themselves can come from an evaluation under another caller (a memo hit).
#[invariant(!observations.observations.is_empty())]
#[derive(Debug, Clone)]
struct SyntaxDiagnosticReplay<'tokens> {
    observations: Rc<SyntaxDiagnosticObservations<'tokens>>,
    invoked_at: RulePath,
}

/// Test-only provenance for one item of the replay queue in
/// [`ParserState::replay_syntax_diagnostic_observations`]: the observations it came
/// from and its index in them. Only the restricted-skip test hook reads it, so in
/// normal builds the type is zero-sized and the queue item is one reference wide.
/// Two whole-type definitions are used because `bityzba` does not carry field-level
/// `cfg` attributes to its generated data types.
#[cfg(test)]
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct ReplayPendingMeta {
    source: SyntaxDiagnosticObservationId,
    index: usize,
}

#[cfg(not(test))]
#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct ReplayPendingMeta;

impl ReplayPendingMeta {
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret.source == source && ret.index == index)]
    fn new(source: SyntaxDiagnosticObservationId, index: usize) -> Self {
        Self { source, index }
    }

    #[cfg(not(test))]
    #[requires(true)]
    #[ensures(true)]
    fn new(_source: SyntaxDiagnosticObservationId, _index: usize) -> Self {
        Self
    }

    /// Records a skipped restricted region with the test hook. Normal builds
    /// carry no provenance, so this does nothing there.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    fn record_restricted_skip(self, start: TokenLocation) {
        recovery_history_tests::record_restricted_skip(self.source, self.index, start);
    }

    #[cfg(not(test))]
    #[requires(true)]
    #[ensures(true)]
    fn record_restricted_skip(self, _start: TokenLocation) {}
}

/// One item of the replay queue: an observation to visit, plus its test-only
/// provenance. Both queue fills go through [`replay_pending_item`], so the item
/// shape stays in one place.
#[invariant(true)]
#[derive(Debug)]
struct ReplayPendingItem<'a, 'tokens> {
    observation: &'a SyntaxDiagnosticObservation<'tokens>,
    meta: ReplayPendingMeta,
}

#[requires(true)]
#[ensures(true)]
fn replay_pending_item<'a, 'tokens>(
    observation: &'a SyntaxDiagnosticObservation<'tokens>,
    source: SyntaxDiagnosticObservationId,
    index: usize,
) -> ReplayPendingItem<'a, 'tokens> {
    ReplayPendingItem {
        observation,
        meta: ReplayPendingMeta::new(source, index),
    }
}

#[cfg(not(test))]
const _: () = assert!(
    std::mem::size_of::<ReplayPendingItem<'_, 'static>>()
        == std::mem::size_of::<&SyntaxDiagnosticObservation<'static>>()
);

#[invariant(::Candidate(_) => true)]
#[invariant(::Nested(replay) => !replay.observations.observations.is_empty())]
#[invariant(::Restricted { observations, .. } => !observations.is_empty())]
#[invariant(::Preserved(_) => true)]
#[derive(Debug, Clone)]
enum SyntaxDiagnosticObservation<'tokens> {
    Candidate(SyntaxParseError<'tokens>),
    Nested(SyntaxDiagnosticReplay<'tokens>),
    /// Observations that a diagnostic restore removed, of which only the candidates at
    /// `start` were kept (`restore_diagnostics_preserving_location`). They belong to the same
    /// rule evaluation as the observations around them. The restore records the kept
    /// candidates again with the rule stack `restored_at` of the restore, so that stack is
    /// one more path to a candidate at `start` when the region has one.
    Restricted {
        start: TokenLocation,
        observations: Rc<SyntaxDiagnosticObservationRun<'tokens>>,
        restored_at: SharedStack<SyntaxRuleFrame>,
    },
    /// A candidate that a restore kept and recorded again for the report. A memo replay
    /// merges it into the report like a candidate. It is not a path for the recovery frame
    /// ranks: the restore keeps every candidate at the start in the candidate list, also
    /// those recorded before its checkpoint by other evaluations, so the number of them
    /// depends on what the parse did before. The `Restricted` region before it holds the
    /// paths.
    Preserved(SyntaxParseError<'tokens>),
}

/// How a recorded diagnostic candidate is observed: see [`SyntaxDiagnosticObservation`].
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RecordedCandidateKind {
    Candidate,
    Preserved,
}

/// A frame's smallest distance from the innermost frame of a candidate at one position, and
/// the parse order of the first candidate occurrence that gives the frame that distance.
///
/// `order` breaks ties between claims of the same rank in favor of the alternative that the
/// parser tried first, as the order of the candidate list did before #979. Only comparisons
/// of orders are meaningful: an order is the place of an occurrence in the sequence of
/// occurrences that the rank walk discovers (see [`SyntaxFrameRankWalk`]), which is bounded by
/// the stored observations. The orders compare in the same way with and without memo
/// lookups, although their values differ.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(super) struct SyntaxFrameRank {
    pub(super) rank: usize,
    pub(super) order: usize,
}

/// A rule frame with its smallest distance from the innermost frame of a furthest
/// diagnostic candidate, and the parse order of the first candidate at that distance.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct RecoveryFrameRank {
    pub(super) frame: SyntaxRuleFrame,
    pub(super) rank: SyntaxFrameRank,
}

/// Why a memo rule frame must not replay an insensitive memo entry.
/// The two reasons are different facts and must not share one flag: a
/// frame that consumed recovery directive state depends on the trial,
/// while a traced frame only has to actually run so its trace events
/// exist. Before this split, tracing marked every frame with the
/// directive reason, and trial-only code could not tell them apart
/// (#1089).
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SyntaxMemoSensitivity {
    Insensitive,
    RecoveryDirective,
    TraceNoReplay,
}

#[invariant(true)]
#[derive(Debug, Clone)]
struct SyntaxMemoRuleFrame<'tokens> {
    sensitivity: SyntaxMemoSensitivity,
    rule_observation: Option<RuleInstance>,
    observed_failure_upper_bound: TokenLocation,
    child_rule_observation_nodes: Vec<Rc<SyntaxRuleObservationNode>>,
    finalized_rule_observation_node: Option<Rc<SyntaxRuleObservationNode>>,
    recovery_checkpoint: Option<RecoveryCheckpointFrame>,
    diagnostic_observation_id: SyntaxDiagnosticObservationId,
    /// The rule stack of the caller at the start of this rule.
    caller_rules: SharedStack<SyntaxRuleFrame>,
    diagnostic_observations: Vec<SyntaxDiagnosticObservation<'tokens>>,
    finalized_diagnostic_observations: Option<SyntaxDiagnosticReplay<'tokens>>,
}

#[invariant(true)]
#[derive(Debug, Clone)]
struct RecoveryCheckpointFrame {
    recovery_checkpoint_observation_range: RecoveryCheckpointObservationRange,
    child_recovery_checkpoint_observations: Vec<ChildRecoveryCheckpointObservations>,
    finalized_recovery_checkpoint_observations: Option<Rc<SyntaxRecoveryCheckpointObservations>>,
}

#[invariant(start <= end)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct RecoveryCheckpointObservationRange {
    start: usize,
    end: usize,
}

#[invariant(true)]
struct SyntaxRecoveryCheckpointObservationChildren {
    children: Box<[Rc<SyntaxRecoveryCheckpointObservations>]>,
}

impl SyntaxRecoveryCheckpointObservationChildren {
    #[requires(true)]
    #[ensures(true)]
    fn from_vec(children: Vec<Rc<SyntaxRecoveryCheckpointObservations>>) -> Self {
        Self {
            children: children.into_boxed_slice(),
        }
    }

    #[requires(true)]
    #[ensures(self.children.is_empty())]
    fn take(&mut self) -> Vec<Rc<SyntaxRecoveryCheckpointObservations>> {
        std::mem::take(&mut self.children).into_vec()
    }
}

impl std::ops::Deref for SyntaxRecoveryCheckpointObservationChildren {
    type Target = [Rc<SyntaxRecoveryCheckpointObservations>];

    #[requires(true)]
    #[ensures(true)]
    fn deref(&self) -> &Self::Target {
        &self.children
    }
}

impl fmt::Debug for SyntaxRecoveryCheckpointObservationChildren {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SyntaxRecoveryCheckpointObservationChildren")
            .field("len", &self.children.len())
            .finish()
    }
}

impl Drop for SyntaxRecoveryCheckpointObservationChildren {
    #[requires(true)]
    #[ensures(self.children.is_empty())]
    fn drop(&mut self) {
        if self.children.is_empty() {
            return;
        }
        let mut pending = vec![self.take()];
        while let Some(children) = pending.pop() {
            for child in children {
                if let Some(node) = Rc::into_inner(child) {
                    let data!(SyntaxRecoveryCheckpointObservations {
                        children: mut descendants,
                        ..
                    }) = node.into_data();
                    pending.push(descendants.take());
                }
            }
        }
    }
}

#[invariant(!checkpoints.is_empty() || !children.is_empty())]
struct SyntaxRecoveryCheckpointObservations {
    checkpoints: Rc<[RecoveryCheckpoint]>,
    latest_token_index: TokenLocation,
    children: SyntaxRecoveryCheckpointObservationChildren,
}

impl fmt::Debug for SyntaxRecoveryCheckpointObservations {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SyntaxRecoveryCheckpointObservations")
            .field("checkpoints", &self.checkpoints.len())
            .field("children", &self.children.len())
            .finish()
    }
}

#[invariant(true)]
#[derive(Debug, Clone)]
struct ChildRecoveryCheckpointObservations {
    range: RecoveryCheckpointObservationRange,
    observations: Rc<SyntaxRecoveryCheckpointObservations>,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct RecoveryCheckpointId {
    index: usize,
}

#[invariant(true)]
#[derive(Debug, Clone)]
pub(super) struct RecoveryCheckpointCollection {
    checkpoints: Vec<RecoveryCheckpoint>,
    checkpoint_ids: FxHashMap<RecoveryCheckpoint, RecoveryCheckpointId>,
    observations: Vec<RecoveryCheckpointId>,
    last_observation_indices: Vec<Option<usize>>,
    last_checkpoint_id: Option<RecoveryCheckpointId>,
    observation_roots: Vec<Rc<SyntaxRecoveryCheckpointObservations>>,
    snapshot_marks: Vec<usize>,
    next_snapshot_mark: usize,
}

// Keep the mutable arena's contracts incremental. Whole-arena scans after
// every `record` would recreate quadratic work in expensive-contract builds;
// private construction plus the mutators' local postconditions preserve the
// identity and pointer relationships inductively.
#[invariant(self.checkpoints.len() == self.checkpoint_ids.len())]
#[invariant(self.checkpoints.len() == self.last_observation_indices.len())]
#[invariant(self.checkpoints.len() == self.snapshot_marks.len())]
#[invariant(self.next_snapshot_mark != 0)]
impl RecoveryCheckpointCollection {
    #[requires(true)]
    #[ensures(ret.checkpoints.is_empty())]
    #[ensures(ret.observations.is_empty())]
    fn new() -> Self {
        Self {
            checkpoints: Vec::new(),
            checkpoint_ids: FxHashMap::default(),
            observations: Vec::new(),
            last_observation_indices: Vec::new(),
            last_checkpoint_id: None,
            observation_roots: Vec::new(),
            snapshot_marks: Vec::new(),
            next_snapshot_mark: 1,
        }
    }

    #[requires(true)]
    #[ensures(ret == self.observations.len())]
    fn observation_count(&self) -> usize {
        self.observations.len()
    }

    #[requires(active_frame_start.is_none_or(|start| start <= self.observations.len()))]
    #[ensures(self.observations.len() >= old(self.observations.len()))]
    #[ensures(self.observations.len() <= old(self.observations.len()) + 1)]
    fn record(&mut self, checkpoint: RecoveryCheckpoint, active_frame_start: Option<usize>) {
        let checkpoint_id = self.intern(checkpoint);

        let active_frame_start = active_frame_start.unwrap_or(0);
        if self.last_observation_indices[checkpoint_id.index]
            .is_some_and(|last| last >= active_frame_start)
        {
            return;
        }
        let observation_index = self.observations.len();
        self.observations.push(checkpoint_id);
        self.last_observation_indices[checkpoint_id.index] = Some(observation_index);
    }

    #[requires(true)]
    #[ensures(ret.index < self.checkpoints.len())]
    #[ensures(self.checkpoint_ids.get(&self.checkpoints[ret.index]) == Some(&ret))]
    fn intern(&mut self, checkpoint: RecoveryCheckpoint) -> RecoveryCheckpointId {
        let checkpoint_id = self
            .last_checkpoint_id
            .filter(|id| self.checkpoints[id.index] == checkpoint)
            .unwrap_or_else(|| match self.checkpoint_ids.entry(checkpoint) {
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get(),
                std::collections::hash_map::Entry::Vacant(entry) => {
                    let checkpoint_id = RecoveryCheckpointId {
                        index: self.checkpoints.len(),
                    };
                    self.checkpoints.push(entry.key().clone());
                    self.last_observation_indices.push(None);
                    self.snapshot_marks.push(0);
                    entry.insert(checkpoint_id);
                    checkpoint_id
                }
            });
        self.last_checkpoint_id = Some(checkpoint_id);
        checkpoint_id
    }

    #[requires(true)]
    #[ensures(self.observation_roots.len() == old(self.observation_roots.len()) + 1)]
    fn record_observation_root(&mut self, observations: &Rc<SyntaxRecoveryCheckpointObservations>) {
        #[cfg(any(test, feature = "parser_work_counters"))]
        note_recovery_checkpoint_deferred_root();
        self.observation_roots.push(Rc::clone(observations));
    }

    #[requires(true)]
    #[expensive_ensures(ret.iter().all(|checkpoint| checkpoint.token_index == recovery_location || checkpoint.token_index == reported_location))]
    fn checkpoints_for_positions(
        &self,
        recovery_location: TokenLocation,
        reported_location: TokenLocation,
    ) -> Vec<RecoveryCheckpoint> {
        let mut selected = Vec::new();
        let mut included = HashSet::new();
        for checkpoint_id in &self.observations {
            let checkpoint = &self.checkpoints[checkpoint_id.index];
            if (checkpoint.token_index == recovery_location
                || checkpoint.token_index == reported_location)
                && included.insert(checkpoint.clone())
            {
                #[cfg(any(test, feature = "parser_work_counters"))]
                note_recovery_checkpoint_record_selected();
                selected.push(checkpoint.clone());
            }
        }
        let mut pending = self
            .observation_roots
            .iter()
            .rev()
            .cloned()
            .collect::<Vec<_>>();
        let mut visited = FxHashSet::default();
        while let Some(observations) = pending.pop() {
            if !visited.insert(Rc::as_ptr(&observations)) {
                continue;
            }
            #[cfg(any(test, feature = "parser_work_counters"))]
            note_recovery_checkpoint_node_visit();
            if observations.latest_token_index < recovery_location
                && observations.latest_token_index < reported_location
            {
                continue;
            }
            for checkpoint in observations.checkpoints.iter() {
                if (checkpoint.token_index == recovery_location
                    || checkpoint.token_index == reported_location)
                    && included.insert(checkpoint.clone())
                {
                    #[cfg(any(test, feature = "parser_work_counters"))]
                    note_recovery_checkpoint_record_selected();
                    selected.push(checkpoint.clone());
                }
            }
            pending.extend(observations.children.iter().rev().cloned());
        }
        selected
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    fn into_checkpoints(mut self) -> Vec<RecoveryCheckpoint> {
        let mut included = self.checkpoints.iter().cloned().collect::<HashSet<_>>();
        let mut checkpoints = std::mem::take(&mut self.checkpoints);
        self.checkpoint_ids.clear();
        self.observations.clear();
        self.last_observation_indices.clear();
        self.last_checkpoint_id = None;
        self.snapshot_marks.clear();
        let mut pending = std::mem::take(&mut self.observation_roots);
        let mut visited = FxHashSet::default();
        while let Some(observations) = pending.pop() {
            if !visited.insert(Rc::as_ptr(&observations)) {
                continue;
            }
            #[cfg(any(test, feature = "parser_work_counters"))]
            note_recovery_checkpoint_node_visit();
            for checkpoint in observations.checkpoints.iter() {
                if included.insert(checkpoint.clone()) {
                    checkpoints.push(checkpoint.clone());
                }
            }
            pending.extend(observations.children.iter().cloned());
        }
        checkpoints
    }

    #[cfg(test)]
    #[requires(start <= end)]
    #[requires(end <= self.observations.len())]
    #[ensures(true)]
    fn capture_range(&mut self, start: usize, end: usize) -> Rc<[RecoveryCheckpoint]> {
        let snapshot_mark = self.begin_snapshot();
        let mut checkpoints = Vec::new();
        self.append_unique_range_to(start, end, snapshot_mark, &mut checkpoints);
        checkpoints.into()
    }

    #[requires(true)]
    #[ensures(ret != 0)]
    fn begin_snapshot(&mut self) -> usize {
        let snapshot_mark = self.next_snapshot_mark;
        self.next_snapshot_mark = self.next_snapshot_mark.checked_add(1).unwrap_or_else(|| {
            self.snapshot_marks.fill(0);
            1
        });
        snapshot_mark
    }

    #[requires(start <= end)]
    #[requires(end <= self.observations.len())]
    #[requires(snapshot_mark != 0)]
    #[ensures(checkpoints.len() >= old(checkpoints.len()))]
    fn append_unique_range_to(
        &mut self,
        start: usize,
        end: usize,
        snapshot_mark: usize,
        checkpoints: &mut Vec<RecoveryCheckpoint>,
    ) {
        for checkpoint_id in &self.observations[start..end] {
            let mark = &mut self.snapshot_marks[checkpoint_id.index];
            if *mark == snapshot_mark {
                continue;
            }
            *mark = snapshot_mark;
            #[cfg(any(test, feature = "parser_work_counters"))]
            note_recovery_checkpoint_copy();
            checkpoints.push(self.checkpoints[checkpoint_id.index].clone());
        }
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(self.checkpoints.is_empty())]
    #[ensures(self.checkpoint_ids.is_empty())]
    #[ensures(self.observations.is_empty())]
    #[ensures(self.last_observation_indices.is_empty())]
    #[ensures(self.observation_roots.is_empty())]
    #[ensures(self.snapshot_marks.is_empty())]
    fn clear(&mut self) {
        self.checkpoints.clear();
        self.checkpoint_ids.clear();
        self.observations.clear();
        self.last_observation_indices.clear();
        self.last_checkpoint_id = None;
        self.observation_roots.clear();
        self.snapshot_marks.clear();
        self.next_snapshot_mark = 1;
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum SyntaxMemoGrade {
    Recognition,
    Full,
}

impl SyntaxMemoGrade {
    #[requires(true)]
    #[ensures(true)]
    fn from_reporting(reporting: FailureReporting) -> Self {
        match reporting {
            FailureReporting::Full => Self::Full,
            FailureReporting::Recognition | FailureReporting::SuccessOnly => Self::Recognition,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Default)]
struct SyntaxSharedMemoTable<'tokens> {
    insensitive_successes: HashMap<StrictSyntaxMemoKey, SyntaxMemoSuccess<'tokens>>,
    insensitive_failures: HashMap<StrictSyntaxMemoKey, SyntaxMemoFailure<'tokens>>,
}

// The variant shape is the contract: a full trial has only the full table,
// and a recognition trial has both tables. No extra invariant is needed.
#[invariant(::Full(_) => true)]
#[invariant(::Recognition { .. } => true)]
#[derive(Debug, Clone)]
enum SyntaxSharedMemoView<'tokens> {
    Full(Rc<SyntaxSharedMemoTable<'tokens>>),
    Recognition {
        full: Rc<SyntaxSharedMemoTable<'tokens>>,
        recognition: Rc<SyntaxSharedMemoTable<'tokens>>,
    },
}

impl<'tokens> SyntaxSharedMemoView<'tokens> {
    #[requires(true)]
    #[ensures(true)]
    fn successes(&self, instance: &RuleInstance) -> Option<&SyntaxMemoSuccess<'tokens>> {
        match self {
            Self::Full(table) => table.insensitive_successes.get(instance),
            Self::Recognition { full, recognition } => recognition
                .insensitive_successes
                .get(instance)
                .or_else(|| full.insensitive_successes.get(instance)),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn failures(&self, instance: &RuleInstance) -> Option<&SyntaxMemoFailure<'tokens>> {
        match self {
            Self::Full(table) => table.insensitive_failures.get(instance),
            Self::Recognition { full, recognition } => recognition
                .insensitive_failures
                .get(instance)
                .or_else(|| full.insensitive_failures.get(instance)),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Default)]
struct SyntaxRecoveryMemoStore<'tokens> {
    insensitive_successes: HashMap<StrictSyntaxMemoKey, SyntaxMemoSuccess<'tokens>>,
    sensitive_successes: HashMap<RecoverySyntaxMemoKey, SyntaxMemoSuccess<'tokens>>,
    insensitive_failures: HashMap<StrictSyntaxMemoKey, SyntaxMemoFailure<'tokens>>,
    sensitive_failures: HashMap<RecoverySyntaxMemoKey, SyntaxMemoFailure<'tokens>>,
}

#[invariant(true)]
#[derive(Debug, Clone)]
struct SyntaxRecoveryMemoTrial<'tokens> {
    trial_id: NonZeroUsize,
    store: Rc<RefCell<SyntaxRecoveryMemoStore<'tokens>>>,
    shared_view: SyntaxSharedMemoView<'tokens>,
    next_rule_observation_node_id: Rc<Cell<NonZeroUsize>>,
}

impl<'tokens> SyntaxRecoveryMemoTrial<'tokens> {
    #[requires(true)]
    #[ensures(true)]
    fn reporting(&self) -> FailureReporting {
        match &self.shared_view {
            SyntaxSharedMemoView::Full(_) => FailureReporting::Full,
            SyntaxSharedMemoView::Recognition { .. } => FailureReporting::Recognition,
        }
    }

    #[requires(self.next_rule_observation_node_id.get() < NonZeroUsize::MAX)]
    #[ensures(true)]
    fn allocate_rule_observation_node_id(&self) -> SyntaxRuleObservationNodeId {
        let id = self.next_rule_observation_node_id.get();
        self.next_rule_observation_node_id.set(
            id.checked_add(1)
                .expect("rule observation node identity does not overflow"),
        );
        SyntaxRuleObservationNodeId(id)
    }
}

#[invariant(true)]
#[derive(Debug)]
pub(super) struct SyntaxRecoveryMemoSession<'tokens> {
    next_trial_id: NonZeroUsize,
    next_rule_observation_node_id: Rc<Cell<NonZeroUsize>>,
    full: Rc<SyntaxSharedMemoTable<'tokens>>,
    recognition: Rc<SyntaxSharedMemoTable<'tokens>>,
    current_trial_store: Option<Rc<RefCell<SyntaxRecoveryMemoStore<'tokens>>>>,
    current_grade: Option<SyntaxMemoGrade>,
    in_trial: bool,
}

#[invariant(self.current_trial_store.is_some() == self.in_trial)]
#[invariant(self.current_grade.is_some() == self.in_trial)]
impl<'tokens> SyntaxRecoveryMemoSession<'tokens> {
    #[requires(true)]
    #[ensures(ret.next_trial_id.get() == 1)]
    #[ensures(ret.current_trial_store.is_none() && ret.current_grade.is_none())]
    pub(super) fn new() -> Self {
        Self {
            next_trial_id: NonZeroUsize::MIN,
            next_rule_observation_node_id: Rc::new(Cell::new(NonZeroUsize::MIN)),
            full: Rc::new(SyntaxSharedMemoTable::default()),
            recognition: Rc::new(SyntaxSharedMemoTable::default()),
            current_trial_store: None,
            current_grade: None,
            in_trial: false,
        }
    }

    #[requires(!self.in_trial)]
    #[requires(self.next_trial_id.get() < usize::MAX)]
    #[ensures(ret.trial_id == old(self.next_trial_id))]
    #[ensures(self.next_trial_id.get() == old(self.next_trial_id.get()) + 1)]
    #[ensures(self.in_trial)]
    fn begin_trial(&mut self, grade: SyntaxMemoGrade) -> SyntaxRecoveryMemoTrial<'tokens> {
        let store = Rc::new(RefCell::new(SyntaxRecoveryMemoStore::default()));
        self.current_trial_store = Some(Rc::clone(&store));
        self.current_grade = Some(grade);
        self.in_trial = true;
        let shared_view = match grade {
            SyntaxMemoGrade::Full => SyntaxSharedMemoView::Full(Rc::clone(&self.full)),
            SyntaxMemoGrade::Recognition => SyntaxSharedMemoView::Recognition {
                full: Rc::clone(&self.full),
                recognition: Rc::clone(&self.recognition),
            },
        };
        let trial = SyntaxRecoveryMemoTrial {
            trial_id: self.next_trial_id,
            store,
            shared_view,
            next_rule_observation_node_id: Rc::clone(&self.next_rule_observation_node_id),
        };
        self.next_trial_id = NonZeroUsize::new(
            self.next_trial_id
                .get()
                .checked_add(1)
                .expect("recovery memo trial identity does not overflow"),
        )
        .expect("a positive recovery memo trial identity stays nonzero");
        trial
    }

    #[requires(self.in_trial)]
    #[requires(trial_id > 0)]
    #[ensures(!self.in_trial && self.current_trial_store.is_none() && self.current_grade.is_none())]
    fn finish_trial(&mut self, trial_id: usize) {
        debug_assert_eq!(trial_id + 1, self.next_trial_id.get());
        let grade = self
            .current_grade
            .take()
            .expect("an active trial has a grade");
        let local = self
            .current_trial_store
            .take()
            .expect("an active trial has a local store");
        let mut local = local.borrow_mut();
        #[cfg(any(test, feature = "parser_work_counters"))]
        update_recovery_work(|work| {
            let entries = local.insensitive_successes.len()
                + local.sensitive_successes.len()
                + local.insensitive_failures.len()
                + local.sensitive_failures.len();
            work.maximum_trial_memo_entries = work.maximum_trial_memo_entries.max(entries as u64);
        });
        for (key, memo) in local.insensitive_successes.drain() {
            match grade {
                SyntaxMemoGrade::Full => {
                    Rc::get_mut(&mut self.recognition)
                        .expect("no trial holds the recognition table")
                        .insensitive_successes
                        .remove(&key);
                    Rc::get_mut(&mut self.full)
                        .expect("no trial holds the full table")
                        .insensitive_successes
                        .insert(key, memo);
                }
                SyntaxMemoGrade::Recognition => {
                    if !self.full.insensitive_successes.contains_key(&key) {
                        Rc::get_mut(&mut self.recognition)
                            .expect("no trial holds the recognition table")
                            .insensitive_successes
                            .insert(key, memo);
                    }
                }
            }
        }
        for (key, failure) in local.insensitive_failures.drain() {
            match grade {
                SyntaxMemoGrade::Full => {
                    Rc::get_mut(&mut self.recognition)
                        .expect("no trial holds the recognition table")
                        .insensitive_failures
                        .remove(&key);
                    Rc::get_mut(&mut self.full)
                        .expect("no trial holds the full table")
                        .insensitive_failures
                        .insert(key, failure);
                }
                SyntaxMemoGrade::Recognition => {
                    if !self.full.insensitive_failures.contains_key(&key) {
                        Rc::get_mut(&mut self.recognition)
                            .expect("no trial holds the recognition table")
                            .insensitive_failures
                            .insert(key, failure);
                    }
                }
            }
        }
        #[cfg(any(test, feature = "parser_work_counters"))]
        update_recovery_work(|work| {
            work.maximum_base_memo_entries = work.maximum_base_memo_entries.max(
                (self.full.insensitive_successes.len() + self.full.insensitive_failures.len())
                    as u64,
            );
            work.maximum_shared_full_memo_entries = work.maximum_shared_full_memo_entries.max(
                (self.full.insensitive_successes.len() + self.full.insensitive_failures.len())
                    as u64,
            );
            work.maximum_shared_recognition_memo_entries =
                work.maximum_shared_recognition_memo_entries.max(
                    (self.recognition.insensitive_successes.len()
                        + self.recognition.insensitive_failures.len()) as u64,
                );
        });
        self.in_trial = false;
    }

    #[requires(!self.in_trial)]
    #[ensures(self.current_trial_store.is_none() && self.current_grade.is_none())]
    fn clear(&mut self) {
        self.full = Rc::new(SyntaxSharedMemoTable::default());
        self.recognition = Rc::new(SyntaxSharedMemoTable::default());
        self.current_trial_store = None;
        self.current_grade = None;
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FailureReporting {
    Full,
    Recognition,
    SuccessOnly,
}

#[invariant(recovery_trial_id.is_none() -> *recovery_index == 0)]
#[derive(Debug, Clone, Copy)]
pub(super) struct SyntaxMemoContext {
    recovery_trial_id: Option<usize>,
    recovery_index: usize,
}

#[invariant(true)]
pub(super) struct SyntaxMemoSuccessHit<'tokens> {
    memo: SyntaxMemoSuccess<'tokens>,
    sensitive: bool,
}

impl SyntaxMemoSuccessHit<'_> {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn value(&self) -> Rc<dyn Any> {
        Rc::clone(&self.memo.value.value)
    }
}

#[invariant(true)]
pub(super) struct SyntaxMemoReplayEffects<'tokens> {
    end_location: TokenLocation,
    side_effects: SyntaxMemoSideEffects<'tokens>,
}

/// Everything a recovery-trial parse carries that a strict parse does
/// not. `ParserState::recovery_trial` is `Some` exactly in recovery mode,
/// so the memo trial and its directive chain can never disagree about
/// whether the state is a trial (#1089).
#[invariant(true)]
#[derive(Debug, Clone)]
struct RecoveryTrialState<'tokens> {
    memo_trial: SyntaxRecoveryMemoTrial<'tokens>,
    directives: Vec1<RecoveryDirective>,
    directive_suffix_bounds: Vec<Option<RuleObservationBounds>>,
    rule_parser_targets: HashSet<RuleInstance>,
    rule_target_last_indices: FxHashMap<RuleInstance, usize>,
    rule_observation_latest_target_indices:
        RefCell<FxHashMap<SyntaxRuleObservationNodeId, Option<usize>>>,
    consumed_directives: usize,
    // This is a consumption stack parallel to `directives`; each entry
    // records where its directive actually fired. Checkpoint rewind can
    // therefore restore recovery state by truncating instead of cloning
    // and rewriting every remaining directive.
    effective_fail_token_indices: Vec<TokenLocation>,
    active_directive: Option<ActiveRecoveryDirective>,
    abandoned_ranges: Vec<BoundaryAbandonedRange>,
    completed_boundaries: Vec<CompletedRecoveryBoundary>,
    tokens: Rc<[Token]>,
    source: Option<IndexedSource<'tokens>>,
}

#[requires(true)]
#[ensures(true)]
fn first_anchor_token_indices(
    identities: impl IntoIterator<Item = TokenIdentity>,
) -> FxHashMap<TokenIdentity, usize> {
    let mut first_indices = FxHashMap::default();
    for (index, identity) in identities.into_iter().enumerate() {
        #[cfg(any(test, feature = "parser_work_counters"))]
        note_recovery_warning_anchor_candidates(1);
        first_indices.entry(identity).or_insert(index);
    }
    first_indices
}

#[invariant(true)]
#[derive(Debug, Clone)]
pub(super) struct ParserState<'tokens> {
    anchor_token_identities: Arc<[TokenIdentity]>,
    anchor_token_first_indices: Arc<FxHashMap<TokenIdentity, usize>>,
    syntax_location_byte_offsets: Arc<[usize]>,
    // A source range is attribution, not token identity: dialect expansion
    // siblings deliberately share a range. Token clones share one stable Arc
    // allocation, while distinct expansion siblings do not, making this the
    // exact identity needed by the parser-local classification cache.
    cmavo_cache: HashMap<TokenIdentity, Option<Cmavo>>,
    syntax_memo: HashMap<StrictSyntaxMemoKey, SyntaxMemoSuccess<'tokens>>,
    syntax_failure_memo: StrictFailureMemo<'tokens>,
    syntax_memo_in_progress: HashSet<StrictSyntaxMemoKey>,
    syntax_recovery_memo_in_progress: HashSet<RecoverySyntaxMemoInProgressKey>,
    recovery_trial: Option<RecoveryTrialState<'tokens>>,
    failure_reporting: FailureReporting,
    observed_failure_upper_bound: TokenLocation,
    syntax_memo_rule_frames: Vec<SyntaxMemoRuleFrame<'tokens>>,
    next_syntax_diagnostic_observation_frame_id: NonZeroUsize,
    replayed_syntax_diagnostic_observations: HashSet<SyntaxDiagnosticObservationId>,
    // Applied means offered to report merging, not necessarily retained: the
    // farthest-position and content filters may suppress an offered candidate.
    applied_syntax_diagnostic_log: Vec<SyntaxDiagnosticObservationId>,
    diagnostic_candidates: DiagnosticCandidateCollection<'tokens>,
    /// Diagnostic observations recorded outside every memoized rule, in order.
    root_diagnostic_observations: Vec<SyntaxDiagnosticObservation<'tokens>>,
    continuation_diagnostic_candidates: Vec<SyntaxParseError<'tokens>>,
    warnings: Vec<SyntaxWarning>,
    warning_history: WarningHistory,
    construction_trace: ConstructionTraceSink,
    trace: TraceRecorder,
    active_syntax_contexts: Vec<SyntaxContextFrame>,
    active_syntax_rules: Vec<SyntaxRuleFrame>,
    active_syntax_context_stack: SharedStack<SyntaxContextFrame>,
    active_syntax_rule_stack: SharedStack<SyntaxRuleFrame>,
    // Active rule stacks are tracked independently because error selection
    // needs them even when a recognition-only attempt collects no checkpoints.
    recovery_checkpoint_collection: RecoveryCheckpointStorage,
    syntax_grammar_env: generated_runtime::SyntaxGrammarEnv,
    continuation_cut: Option<CompletionCut>,
    continuation_time_limit: Option<ContinuationTimeLimit>,
    cancellation: CancellationToken,
    _tokens: PhantomData<&'tokens ()>,
}

#[invariant(
    self.syntax_location_byte_offsets.is_empty()
        || self.syntax_location_byte_offsets.len() == self.anchor_token_identities.len() + 1,
    "syntax location offsets include one EOF offset after token anchors"
)]
#[invariant(self.recovery_trial.as_ref().is_none_or(|trial| trial.effective_fail_token_indices.len() == trial.consumed_directives))]
#[invariant(self.recovery_trial.as_ref().is_none_or(|trial| trial.consumed_directives <= trial.directives.len()))]
#[invariant(!matches!(self.recovery_checkpoint_collection, RecoveryCheckpointStorage::Strict(_)) || self.recovery_trial.is_none())]
#[invariant(matches!(self.recovery_checkpoint_collection, RecoveryCheckpointStorage::Full(_)) == (self.recovery_trial.is_some() && self.failure_reporting == FailureReporting::Full))]
#[invariant(!matches!(self.syntax_failure_memo, StrictFailureMemo::Sites(_)) || (
    self.failure_reporting == FailureReporting::Recognition
        && self.recovery_trial.is_none()
        && self.recovery_checkpoint_collection.is_none()
        && self.continuation_cut.is_none()
        && matches!(self.trace, TraceRecorder::Disabled)
))]
#[invariant(self.continuation_cut.is_some() || self.continuation_diagnostic_candidates.is_empty())]
// syntax memo keys are protected by ParserState's private mutation APIs
#[expensive_invariant(
    self.recovery_trial.as_ref().is_none_or(|trial| trial
        .abandoned_ranges
        .windows(2)
        .all(|ranges| ranges[0].end_location <= ranges[1].start_location)),
    "abandoned recovery ranges are ordered and disjoint"
)]
#[expensive_invariant(
    self.recovery_trial.is_some()
        || self.syntax_memo_rule_frames.iter().all(|frame| frame.sensitivity != SyntaxMemoSensitivity::RecoveryDirective),
    "a directive-sensitive memo frame exists only inside a recovery trial"
)]
impl<'tokens> ParserState<'tokens> {
    #[requires(true)]
    #[ensures(ret.anchor_token_identities.len() == words.len())]
    #[ensures(ret.syntax_location_byte_offsets.len() == words.len() + 1)]
    #[ensures(ret.recovery_checkpoint_collection.is_none())]
    #[ensures(ret.recovery_trial.is_none())]
    pub(super) fn new(words: &[Token], options: &ParseOptions) -> Self {
        let anchor_token_identities: Arc<[TokenIdentity]> =
            words.iter().map(Token::identity).collect();
        let anchor_token_first_indices = Arc::new(first_anchor_token_indices(
            anchor_token_identities.iter().cloned(),
        ));
        let mut state = Self::from_shared_input(
            anchor_token_identities,
            anchor_token_first_indices,
            syntax_location_byte_offsets(words).into(),
            generated_runtime::SyntaxGrammarEnv::from_options(options),
            TraceRecorder::new(options.trace.clone(), TracePhase::Syntax),
        );
        state.cancellation = options.cancellation.clone();
        state
    }

    #[requires(true)]
    #[ensures(ret == matches!(self.syntax_failure_memo, StrictFailureMemo::Sites(_)))]
    pub(super) fn disposable(&self) -> bool {
        matches!(self.syntax_failure_memo, StrictFailureMemo::Sites(_))
    }

    #[requires(!options.trace.includes(TracePhase::Syntax))]
    #[ensures(ret.failure_reporting == FailureReporting::Recognition)]
    #[ensures(ret.recovery_trial.is_none() && ret.recovery_checkpoint_collection.is_none())]
    pub(super) fn new_disposable(words: &[Token], options: &ParseOptions) -> Self {
        let mut state = Self::new(words, options);
        state.failure_reporting = FailureReporting::Recognition;
        #[cfg(test)]
        if failure_tests::force_reports() {
            return state;
        }
        state.syntax_failure_memo = StrictFailureMemo::Sites(HashMap::new());
        state
    }

    /// Give an inline warning probe private caches and recovery state.
    #[requires(true)]
    #[ensures(Arc::ptr_eq(&ret.anchor_token_identities, &self.anchor_token_identities))]
    #[ensures(Arc::ptr_eq(&ret.anchor_token_first_indices, &self.anchor_token_first_indices))]
    #[ensures(Arc::ptr_eq(&ret.syntax_location_byte_offsets, &self.syntax_location_byte_offsets))]
    #[ensures(ret.syntax_grammar_env == self.syntax_grammar_env)]
    #[ensures(ret.recovery_checkpoint_collection.is_none())]
    #[ensures(ret.recovery_trial.is_none())]
    #[ensures(ret.disposable() == self.disposable())]
    pub(super) fn isolated_probe_state(&self) -> Self {
        let mut state = Self::from_shared_input(
            self.anchor_token_identities.clone(),
            self.anchor_token_first_indices.clone(),
            self.syntax_location_byte_offsets.clone(),
            self.syntax_grammar_env,
            TraceRecorder::Disabled,
        );
        if self.disposable() {
            state.failure_reporting = FailureReporting::Recognition;
            state.syntax_failure_memo = StrictFailureMemo::Sites(HashMap::new());
        }
        state.continuation_cut = self.continuation_cut;
        state.continuation_time_limit = self.continuation_time_limit;
        state.cancellation = self.cancellation.clone();
        state.construction_trace.disable();
        state
    }

    #[requires(syntax_location_byte_offsets.len() == anchor_token_identities.len() + 1)]
    #[ensures(ret.syntax_grammar_env == syntax_grammar_env)]
    #[ensures(ret.warnings.is_empty() && ret.syntax_memo.is_empty() && ret.syntax_failure_memo.len() == 0)]
    fn from_shared_input(
        anchor_token_identities: Arc<[TokenIdentity]>,
        anchor_token_first_indices: Arc<FxHashMap<TokenIdentity, usize>>,
        syntax_location_byte_offsets: Arc<[usize]>,
        syntax_grammar_env: generated_runtime::SyntaxGrammarEnv,
        trace: TraceRecorder,
    ) -> Self {
        Self {
            anchor_token_identities,
            anchor_token_first_indices,
            syntax_location_byte_offsets,
            cmavo_cache: HashMap::new(),
            syntax_memo: HashMap::new(),
            syntax_failure_memo: StrictFailureMemo::Reports(HashMap::new()),
            syntax_memo_in_progress: HashSet::new(),
            syntax_recovery_memo_in_progress: HashSet::new(),
            recovery_trial: None,
            failure_reporting: FailureReporting::Full,
            observed_failure_upper_bound: TokenLocation::eof(0),
            syntax_memo_rule_frames: Vec::new(),
            next_syntax_diagnostic_observation_frame_id: NonZeroUsize::MIN,
            replayed_syntax_diagnostic_observations: HashSet::new(),
            applied_syntax_diagnostic_log: Vec::new(),
            diagnostic_candidates: DiagnosticCandidateCollection::default(),
            root_diagnostic_observations: Vec::new(),
            continuation_diagnostic_candidates: Vec::new(),
            warnings: Vec::new(),
            warning_history: WarningHistory::empty(),
            construction_trace: ConstructionTraceSink::new_from_thread_local(),
            trace,
            active_syntax_contexts: Vec::new(),
            active_syntax_rules: Vec::new(),
            active_syntax_context_stack: SharedStack::empty(),
            active_syntax_rule_stack: SharedStack::empty(),
            recovery_checkpoint_collection: RecoveryCheckpointStorage::None,
            syntax_grammar_env,
            continuation_cut: None,
            continuation_time_limit: None,
            cancellation: CancellationToken::never(),
            _tokens: PhantomData,
        }
    }

    #[requires(cut.eof() == TokenLocation::eof(words.len()))]
    #[ensures(ret.continuation_cut == Some(cut))]
    #[ensures(ret.continuation_time_limit == continuation_time_limit)]
    #[ensures(matches!(ret.recovery_checkpoint_collection, RecoveryCheckpointStorage::Strict(_)))]
    pub(in crate::grammar) fn new_for_expected_continuations(
        words: &[Token],
        options: &ParseOptions,
        cut: CompletionCut,
        continuation_time_limit: Option<ContinuationTimeLimit>,
    ) -> Self {
        // The strict failure built from this state feeds recovery, whose
        // exact-site reachability filter reads the failure's checkpoints.
        // Branch tracking without the collection would hand recovery an
        // empty checkpoint index and make every local site look unreachable
        // (#1089), so this state must collect checkpoints exactly like the
        // plain tracked parse does.
        let mut state = Self::new_with_recovery_branches(words, options);
        state.continuation_cut = Some(cut);
        state.continuation_time_limit = continuation_time_limit;
        state
    }

    #[requires(true)]
    #[ensures(ret.anchor_token_identities.len() == words.len())]
    #[ensures(ret.syntax_location_byte_offsets.len() == words.len() + 1)]
    #[ensures(matches!(ret.recovery_checkpoint_collection, RecoveryCheckpointStorage::Strict(_)))]
    pub(super) fn new_with_recovery_branches(words: &[Token], options: &ParseOptions) -> Self {
        let mut state = Self::new(words, options);
        state.recovery_checkpoint_collection =
            RecoveryCheckpointStorage::Strict(RecoveryCheckpointIndex::default());
        state
    }

    #[requires(!directives.is_empty())]
    #[requires(continuation_cut.is_none_or(|cut| cut.eof() == TokenLocation::eof(words.len())))]
    #[ensures(ret.anchor_token_identities.len() == words.len())]
    #[ensures(ret.syntax_location_byte_offsets.len() == words.len() + 1)]
    #[ensures(ret.continuation_cut == continuation_cut)]
    #[ensures(ret.recovery_checkpoint_collection.is_some() == (old(memo_trial.reporting()) == FailureReporting::Full))]
    #[ensures(ret.recovery_trial.is_some())]
    #[cfg(test)]
    pub(in crate::grammar) fn new_with_recovery(
        words: &[Token],
        source: Option<&IndexedSource<'tokens>>,
        options: &ParseOptions,
        directives: &[RecoveryDirective],
        memo_trial: SyntaxRecoveryMemoTrial<'tokens>,
        continuation_cut: Option<CompletionCut>,
        continuation_time_limit: Option<ContinuationTimeLimit>,
    ) -> Self {
        Self::new_with_recovery_shared(
            Rc::from(words),
            source.cloned(),
            options,
            directives,
            memo_trial,
            continuation_cut,
            continuation_time_limit,
        )
    }

    #[requires(!directives.is_empty())]
    #[requires(continuation_cut.is_none_or(|cut| cut.eof() == TokenLocation::eof(words.len())))]
    #[ensures(ret.recovery_trial.is_some())]
    pub(in crate::grammar) fn new_with_recovery_shared(
        words: Rc<[Token]>,
        source: Option<IndexedSource<'tokens>>,
        options: &ParseOptions,
        directives: &[RecoveryDirective],
        memo_trial: SyntaxRecoveryMemoTrial<'tokens>,
        continuation_cut: Option<CompletionCut>,
        continuation_time_limit: Option<ContinuationTimeLimit>,
    ) -> Self {
        // A trial owns its collection independently of the tracked strict
        // pass. Full trials can replay observations from earlier trials;
        // recognition-only trials do not collect them.
        let mut state = Self::new(&words, options);
        let mut rule_target_last_indices = FxHashMap::default();
        for (index, directive) in directives.iter().enumerate() {
            rule_target_last_indices.insert(directive.instance, index);
        }
        state.failure_reporting = memo_trial.reporting();
        if state.failure_reporting == FailureReporting::Full {
            state.recovery_checkpoint_collection =
                RecoveryCheckpointStorage::Full(RecoveryCheckpointCollection::new());
        }
        let mut directive_suffix_bounds = Vec::with_capacity(directives.len() + 1);
        directive_suffix_bounds.push(None);
        let mut current: Option<RuleObservationBounds> = None;
        for directive in directives.iter().rev() {
            let start = directive.instance.start;
            let bounds = RuleObservationBounds::new(start, start);
            current = Some(match current {
                None => bounds,
                Some(suffix) => suffix.include(bounds),
            });
            directive_suffix_bounds.push(current);
        }
        directive_suffix_bounds.reverse();
        state.recovery_trial = Some(RecoveryTrialState {
            memo_trial,
            directives: Vec1::try_from_vec(directives.to_vec())
                .expect("the precondition requires at least one recovery directive"),
            directive_suffix_bounds,
            rule_parser_targets: directives
                .iter()
                .map(|directive| directive.instance)
                .collect(),
            rule_target_last_indices,
            rule_observation_latest_target_indices: RefCell::new(FxHashMap::default()),
            consumed_directives: 0,
            effective_fail_token_indices: Vec::new(),
            active_directive: None,
            abandoned_ranges: Vec::new(),
            completed_boundaries: Vec::new(),
            tokens: words,
            source,
        });
        state.continuation_cut = continuation_cut;
        state.continuation_time_limit = continuation_time_limit;
        state
    }

    #[requires(true)]
    #[ensures(ret == self.continuation_cut.is_some_and(|cut| cut.is_sentinel_token(location)))]
    pub(super) fn is_continuation_sentinel_location(&self, location: TokenLocation) -> bool {
        self.continuation_cut
            .is_some_and(|cut| cut.is_sentinel_token(location))
    }

    #[requires(true)]
    #[ensures(self.cmavo_cache.get(&token.identity()) == Some(&ret))]
    // Classification normalizes phoneme text and allocates. Recomputing it on
    // every cache hit defeats the cache and adds host frames at parser depth.
    #[expensive_ensures(ret == token.cmavo())]
    pub(super) fn token_cmavo(&mut self, token: &Token) -> Option<Cmavo> {
        let key = token.identity();
        if let Some(cmavo) = self.cmavo_cache.get(&key) {
            *cmavo
        } else {
            let cmavo = token.cmavo();
            self.cmavo_cache.insert(key, cmavo);
            cmavo
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn syntax_grammar_env(&self) -> generated_runtime::SyntaxGrammarEnv {
        self.syntax_grammar_env
    }

    #[requires(true)]
    #[ensures(ret == self.recovery_trial.is_some())]
    pub(super) fn recovery_enabled(&self) -> bool {
        self.recovery_trial.is_some()
    }

    #[requires(true)]
    #[ensures(self.observed_failure_upper_bound >= old(self.observed_failure_upper_bound))]
    pub(super) fn note_observed_failure_location(&mut self, location: TokenLocation) {
        self.observed_failure_upper_bound = self.observed_failure_upper_bound.max(location);
        if let Some(frame) = self.syntax_memo_rule_frames.last_mut() {
            frame.observed_failure_upper_bound = frame.observed_failure_upper_bound.max(location);
        }
    }

    #[requires(true)]
    #[ensures(ret == self.observed_failure_upper_bound)]
    pub(super) fn observed_failure_upper_bound(&self) -> TokenLocation {
        self.observed_failure_upper_bound
    }

    #[requires(true)]
    #[ensures(ret.is_empty() == self.recovery_trial.is_none())]
    fn recovery_directives(&self) -> &[RecoveryDirective] {
        self.recovery_trial
            .as_ref()
            .map_or(&[], |trial| &trial.directives)
    }

    #[requires(true)]
    #[ensures(ret <= self.recovery_directives().len())]
    #[ensures(self.recovery_trial.is_none() -> ret == 0)]
    fn consumed_recovery_directives(&self) -> usize {
        self.recovery_trial
            .as_ref()
            .map_or(0, |trial| trial.consumed_directives)
    }

    #[requires(true)]
    #[ensures(ret == (self.recovery_trial.as_ref().is_some_and(|trial| trial.active_directive.as_ref().is_some_and(|active| active.directive.instance == instance) || trial.directives[trial.consumed_directives..].iter().any(|directive| directive.instance == instance))))]
    pub(super) fn recovery_rule_parser_enabled(&mut self, instance: RuleInstance) -> bool {
        if !self
            .recovery_trial
            .as_ref()
            .is_some_and(|trial| trial.rule_parser_targets.contains(&instance))
        {
            return false;
        }
        self.observe_recovery_directive_state();
        let trial = self
            .recovery_trial
            .as_ref()
            .expect("recovery parser targets exist only in a recovery trial");
        trial
            .active_directive
            .as_ref()
            .is_some_and(|active| active.directive.instance == instance)
            || trial.directives[trial.consumed_directives..]
                .iter()
                .any(|directive| directive.instance == instance)
    }

    #[requires(true)]
    #[ensures(ret == (self.recovery_trial.is_some() || self.recovery_checkpoint_collection.is_some()))]
    pub(super) fn recovery_branch_tracking_enabled(&self) -> bool {
        self.recovery_trial.is_some() || self.recovery_checkpoint_collection.is_some()
    }

    #[requires(true)]
    #[ensures(ret.recovery_index == self.consumed_recovery_directives())]
    #[ensures(ret.recovery_trial_id.is_some() == self.recovery_enabled())]
    pub(super) fn syntax_memo_context(&self) -> SyntaxMemoContext {
        new!(SyntaxMemoContext {
            recovery_trial_id: self
                .recovery_trial
                .as_ref()
                .map(|trial| trial.memo_trial.trial_id.get()),
            recovery_index: self.consumed_recovery_directives(),
        })
    }

    #[requires(true)]
    #[ensures(self.syntax_memo_rule_frames.len() == old(self.syntax_memo_rule_frames.len()) + 1)]
    #[ensures(!self.syntax_memo_rule_frames.last().map_or(true, |frame| frame.sensitivity != SyntaxMemoSensitivity::Insensitive))]
    pub(super) fn begin_syntax_memo_rule_frame(&mut self) {
        let recovery_checkpoint_observation_start = self
            .recovery_checkpoint_collection
            .full()
            .map(RecoveryCheckpointCollection::observation_count);
        let frame_id = self.next_syntax_diagnostic_observation_frame_id;
        self.next_syntax_diagnostic_observation_frame_id = NonZeroUsize::new(
            frame_id
                .get()
                .checked_add(1)
                .expect("syntax diagnostic observation identity does not overflow"),
        )
        .expect("a positive syntax diagnostic observation identity stays nonzero");
        let diagnostic_observation_id = match self.recovery_trial.as_ref() {
            Some(trial) => SyntaxDiagnosticObservationId::Recovered {
                trial_id: trial.memo_trial.trial_id,
                frame_id,
            },
            None => SyntaxDiagnosticObservationId::Strict { frame_id },
        };
        self.syntax_memo_rule_frames.push(SyntaxMemoRuleFrame {
            sensitivity: SyntaxMemoSensitivity::Insensitive,
            rule_observation: None,
            observed_failure_upper_bound: TokenLocation::eof(0),
            child_rule_observation_nodes: Vec::new(),
            finalized_rule_observation_node: None,
            recovery_checkpoint: recovery_checkpoint_observation_start.map(|start| {
                RecoveryCheckpointFrame {
                    recovery_checkpoint_observation_range: new!(
                        RecoveryCheckpointObservationRange { start, end: start }
                    ),
                    child_recovery_checkpoint_observations: Vec::new(),
                    finalized_recovery_checkpoint_observations: None,
                }
            }),
            diagnostic_observation_id,
            caller_rules: self.active_syntax_rule_stack.clone(),
            diagnostic_observations: Vec::new(),
            finalized_diagnostic_observations: None,
        });
    }

    /// The caller rule stack of the rule whose memo frame is innermost.
    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(true)]
    fn current_memo_rule_caller_rules(&self) -> SharedStack<SyntaxRuleFrame> {
        self.syntax_memo_rule_frames
            .last()
            .expect("syntax memo rule frame is active")
            .caller_rules
            .clone()
    }

    /// The recovery frame ranks of the furthest diagnostic candidates: for each rule frame in
    /// the rule stack of a candidate at the furthest position, the smallest distance from the
    /// candidate's innermost frame, over every candidate and every path that reaches it.
    ///
    /// The ranks come from the diagnostic observations of the whole parse. A memo hit records
    /// the replayed observations where the rule was invoked, so the observations hold every
    /// path, whichever caller evaluated a rule first. The smallest distance over all paths is
    /// a property of that set, so it does not depend on evaluation order (#979).
    #[requires(true)]
    #[ensures(ret.1.is_empty() || ret.0.is_some())]
    pub(super) fn recovery_frame_ranks(&self) -> (Option<TokenLocation>, Vec<RecoveryFrameRank>) {
        let Some(furthest) = self.diagnostic_candidates.furthest() else {
            return (None, Vec::new());
        };
        debug_assert!(
            self.syntax_memo_rule_frames.is_empty(),
            "the frame ranks are read after the parse",
        );
        (
            Some(furthest),
            recovery_frame_ranks_at(&self.root_diagnostic_observations, furthest),
        )
    }

    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(self.syntax_memo_rule_frames.last().is_some_and(|frame| frame.sensitivity == SyntaxMemoSensitivity::RecoveryDirective))]
    pub(super) fn mark_syntax_memo_rule_directive_sensitive(&mut self) {
        self.syntax_memo_rule_frames
            .last_mut()
            .expect("syntax memo rule frame is active")
            .sensitivity = SyntaxMemoSensitivity::RecoveryDirective;
    }

    /// Mark the frame as traced: it must actually run so that its trace
    /// events exist, but it has not consumed any recovery directive state.
    /// A frame already marked for the directive reason keeps that reason.
    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(self.syntax_memo_rule_frames.last().is_some_and(|frame| frame.sensitivity != SyntaxMemoSensitivity::Insensitive))]
    pub(super) fn mark_syntax_memo_rule_trace_no_replay(&mut self) {
        let frame = self
            .syntax_memo_rule_frames
            .last_mut()
            .expect("syntax memo rule frame is active");
        if frame.sensitivity == SyntaxMemoSensitivity::Insensitive {
            frame.sensitivity = SyntaxMemoSensitivity::TraceNoReplay;
        }
    }

    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(ret == self.syntax_memo_rule_frames.last().is_some_and(|frame| frame.sensitivity != SyntaxMemoSensitivity::Insensitive))]
    fn syntax_memo_rule_blocks_memo_replay(&self) -> bool {
        self.syntax_memo_rule_frames
            .last()
            .expect("syntax memo rule frame is active")
            .sensitivity
            != SyntaxMemoSensitivity::Insensitive
    }

    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(self.syntax_memo_rule_frames.len() + 1 == old(self.syntax_memo_rule_frames.len()))]
    pub(super) fn finish_syntax_memo_rule_frame(&mut self) -> bool {
        let mut frame = self
            .syntax_memo_rule_frames
            .pop()
            .expect("syntax memo rule frame is active");
        let recovery_checkpoint_observation_end = self
            .recovery_checkpoint_collection
            .full()
            .map_or(0, RecoveryCheckpointCollection::observation_count);
        if let Some(checkpoint) = &mut frame.recovery_checkpoint {
            debug_assert!(
                checkpoint.recovery_checkpoint_observation_range.start
                    <= recovery_checkpoint_observation_end,
                "a rule's checkpoint observations form a forward range",
            );
            debug_assert!(
                checkpoint
                    .finalized_recovery_checkpoint_observations
                    .as_ref()
                    .is_none_or(|_| {
                        checkpoint.recovery_checkpoint_observation_range.end
                            == recovery_checkpoint_observation_end
                    }),
                "memo checkpoint observations do not change after finalization",
            );
            checkpoint.recovery_checkpoint_observation_range =
                new!(RecoveryCheckpointObservationRange {
                    start: checkpoint.recovery_checkpoint_observation_range.start,
                    end: recovery_checkpoint_observation_end,
                });
            debug_assert!(
                self.recovery_trial.is_none()
                    || checkpoint
                        .finalized_recovery_checkpoint_observations
                        .is_some()
                    || (checkpoint.recovery_checkpoint_observation_range.start
                        == checkpoint.recovery_checkpoint_observation_range.end
                        && checkpoint.child_recovery_checkpoint_observations.is_empty()),
                "a recovered memo frame finalizes every checkpoint observation",
            );
        }
        let rule_observation_node = if frame.sensitivity != SyntaxMemoSensitivity::Insensitive {
            None
        } else {
            self.recovery_trial.as_ref().and_then(|trial| {
                Self::finalize_syntax_rule_observation(&mut frame, &trial.memo_trial)
            })
        };
        let diagnostic_observations = Self::finalize_syntax_diagnostic_observations(&mut frame);
        if let Some(replay) = &diagnostic_observations {
            self.mark_syntax_diagnostic_observation_applied(replay.observations.id);
        }
        if let Some(parent) = self.syntax_memo_rule_frames.last_mut() {
            parent.observed_failure_upper_bound = parent
                .observed_failure_upper_bound
                .max(frame.observed_failure_upper_bound);
            if frame.sensitivity == SyntaxMemoSensitivity::RecoveryDirective {
                parent.sensitivity = SyntaxMemoSensitivity::RecoveryDirective;
            }
            if let Some(node) = rule_observation_node {
                parent.child_rule_observation_nodes.push(node);
            }
            if let Some(checkpoint) = frame.recovery_checkpoint {
                if let Some(observations) = checkpoint.finalized_recovery_checkpoint_observations {
                    parent
                        .recovery_checkpoint
                        .as_mut()
                        .expect("Full child has a Full parent")
                        .child_recovery_checkpoint_observations
                        .push(ChildRecoveryCheckpointObservations {
                            range: checkpoint.recovery_checkpoint_observation_range,
                            observations,
                        });
                }
            }
            if let Some(replay) = diagnostic_observations {
                parent
                    .diagnostic_observations
                    .push(new!(SyntaxDiagnosticObservation::Nested(replay)));
            }
        } else if let Some(replay) = diagnostic_observations {
            self.root_diagnostic_observations
                .push(new!(SyntaxDiagnosticObservation::Nested(replay)));
        }
        frame.sensitivity != SyntaxMemoSensitivity::Insensitive
    }

    #[requires(true)]
    #[ensures(!self.syntax_memo_rule_frames.is_empty() -> self.syntax_memo_rule_frames.last().is_some_and(|frame| frame.sensitivity == SyntaxMemoSensitivity::RecoveryDirective))]
    fn observe_recovery_directive_state(&mut self) {
        if !self.syntax_memo_rule_frames.is_empty() {
            self.mark_syntax_memo_rule_directive_sensitive();
        }
    }

    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(true)]
    pub(super) fn observe_syntax_rule(&mut self, instance: RuleInstance) {
        if self.recovery_trial.is_none() {
            return;
        }
        let frame = self
            .syntax_memo_rule_frames
            .last_mut()
            .expect("syntax memo rule frame is active");
        debug_assert!(frame.rule_observation.is_none());
        frame.rule_observation = Some(instance);
    }

    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(true)]
    fn replay_syntax_rule_observation(&mut self, node: Rc<SyntaxRuleObservationNode>) {
        if self.recovery_trial.is_none() {
            return;
        }
        self.syntax_memo_rule_frames
            .last_mut()
            .expect("syntax memo rule frame is active")
            .child_rule_observation_nodes
            .push(node);
    }

    #[requires(self.recovery_trial.as_ref().is_some_and(|trial| trial.active_directive.is_none() || trial.consumed_directives >= 1))]
    #[ensures(true)]
    fn syntax_rule_observations_are_insensitive(
        &self,
        node: &Rc<SyntaxRuleObservationNode>,
    ) -> bool {
        let trial = self
            .recovery_trial
            .as_ref()
            .expect("an insensitivity query requires a recovery trial");
        let pending_suffix_start = trial.active_directive.as_ref().map_or_else(
            || self.consumed_recovery_directives(),
            |_| self.consumed_recovery_directives() - 1,
        );
        let Some(suffix_bounds) = trial
            .directive_suffix_bounds
            .get(pending_suffix_start)
            .copied()
            .flatten()
        else {
            return true;
        };
        if let Some(active) = &trial.active_directive {
            if trial.consumed_directives == 0
                || active.directive.instance
                    != trial.directives[trial.consumed_directives - 1].instance
            {
                return self
                    .syntax_rule_observation_latest_recovery_target_index(node)
                    .is_none_or(|index| index < pending_suffix_start);
            }
        }
        if node.observed_bounds.is_disjoint_from(suffix_bounds) {
            return true;
        }
        self.syntax_rule_observation_latest_recovery_target_index(node)
            .is_none_or(|index| index < pending_suffix_start)
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|index| index < self.recovery_directives().len()))]
    fn syntax_rule_observation_latest_recovery_target_index(
        &self,
        node: &Rc<SyntaxRuleObservationNode>,
    ) -> Option<usize> {
        let trial = self.recovery_trial.as_ref()?;
        if let Some(cached) = trial
            .rule_observation_latest_target_indices
            .borrow()
            .get(&node.id)
        {
            return *cached;
        }

        let mut computed = FxHashMap::<SyntaxRuleObservationNodeId, Option<usize>>::default();
        let mut pending = vec![(node, 0usize)];
        while let Some((current, next_child)) = pending.pop() {
            if computed.contains_key(&current.id)
                || trial
                    .rule_observation_latest_target_indices
                    .borrow()
                    .contains_key(&current.id)
            {
                continue;
            }
            let children = &current.children;
            if next_child < children.len() {
                pending.push((current, next_child + 1));
                let child = &children[next_child];
                if !computed.contains_key(&child.id)
                    && !trial
                        .rule_observation_latest_target_indices
                        .borrow()
                        .contains_key(&child.id)
                {
                    pending.push((child, 0));
                }
                continue;
            }
            let mut latest = trial
                .rule_target_last_indices
                .get(&current.observation)
                .copied();
            for child in children.iter() {
                let child_latest = computed.get(&child.id).copied().unwrap_or_else(|| {
                    *trial
                        .rule_observation_latest_target_indices
                        .borrow()
                        .get(&child.id)
                        .expect("observation children finish before their parent")
                });
                if let Some(child_latest) = child_latest {
                    latest = Some(latest.map_or(child_latest, |index| index.max(child_latest)));
                }
            }
            computed.insert(current.id, latest);
            trial
                .rule_observation_latest_target_indices
                .borrow_mut()
                .insert(current.id, latest);
        }
        computed
            .get(&node.id)
            .copied()
            .expect("the root observation finishes")
    }

    #[requires(start_location <= end_location)]
    #[ensures(true)]
    fn memo_range_is_reusable(
        &self,
        start_location: TokenLocation,
        end_location: TokenLocation,
    ) -> bool {
        let abandoned_ranges: &[BoundaryAbandonedRange] = self
            .recovery_trial
            .as_ref()
            .map_or(&[], |trial| &trial.abandoned_ranges);
        let first_possible =
            abandoned_ranges.partition_point(|range| range.end_location <= start_location);
        abandoned_ranges
            .get(first_possible)
            .is_none_or(|range| !range.intersects(start_location, end_location))
    }

    #[requires(self.recovery_trial.as_ref().is_some_and(|trial| trial.abandoned_ranges.last().is_none_or(|previous| previous.end_location <= range.start_location)))]
    #[ensures(self.recovery_trial.as_ref().is_some_and(|trial| trial.abandoned_ranges.last() == Some(&range)))]
    fn record_abandoned_recovery_range(&mut self, range: BoundaryAbandonedRange) {
        self.recovery_trial
            .as_mut()
            .expect("abandoned ranges are recorded only in a recovery trial")
            .abandoned_ranges
            .push(range);
    }

    #[requires(boundary.start < TokenLocation::eof(self.anchor_token_identities.len()))]
    #[requires(self.recovery_trial.is_some())]
    #[ensures(self.recovery_trial.as_ref().is_some_and(|trial| trial.completed_boundaries.last() == Some(&boundary)))]
    pub(super) fn record_completed_recovery_boundary(
        &mut self,
        boundary: CompletedRecoveryBoundary,
    ) {
        self.recovery_trial
            .as_mut()
            .expect("recovery boundaries complete only in a recovery trial")
            .completed_boundaries
            .push(boundary);
    }

    #[requires(true)]
    #[ensures(self.replayed_syntax_diagnostic_observations.contains(&id))]
    #[ensures(self.applied_syntax_diagnostic_log.len() == old(self.applied_syntax_diagnostic_log.len()) + usize::from(ret))]
    fn mark_syntax_diagnostic_observation_applied(
        &mut self,
        id: SyntaxDiagnosticObservationId,
    ) -> bool {
        if self.replayed_syntax_diagnostic_observations.insert(id) {
            self.applied_syntax_diagnostic_log.push(id);
            true
        } else {
            false
        }
    }

    #[requires(self.recovery_trial.is_none())]
    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(true)]
    fn current_strict_diagnostic_observations(
        &mut self,
    ) -> Option<SyntaxDiagnosticReplay<'tokens>> {
        let observations = Self::finalize_syntax_diagnostic_observations(
            self.syntax_memo_rule_frames
                .last_mut()
                .expect("memo frame is active"),
        );
        if let Some(replay) = &observations {
            self.mark_syntax_diagnostic_observation_applied(replay.observations.id);
        }
        observations
    }

    /// Replays the diagnostic observations of a memoized rule for the current caller.
    ///
    /// `entry_caller_rules` is the rule stack of the caller that evaluated the rule. The
    /// recovery frame ranks get the ranks that evaluating the rule under the current caller
    /// would give: the frames inside the rule keep their ranks, and the frames of the current
    /// caller get theirs from the distance to the rule. The report candidates are merged as
    /// recorded, once per set of observations.
    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(true)]
    pub(in crate::grammar) fn replay_syntax_diagnostic_observations(
        &mut self,
        replay: Option<&SyntaxDiagnosticReplay<'tokens>>,
        entry_caller_rules: &SharedStack<SyntaxRuleFrame>,
    ) {
        if self.failure_reporting != FailureReporting::Full {
            return;
        }
        let Some(replay) = replay else {
            return;
        };
        let invoked_at = replay
            .invoked_at
            .moved(entry_caller_rules.len(), &self.active_syntax_rule_stack);
        self.syntax_memo_rule_frames
            .last_mut()
            .expect("syntax memo rule frame is active")
            .diagnostic_observations
            .push(new!(SyntaxDiagnosticObservation::Nested(new!(
                SyntaxDiagnosticReplay {
                    observations: Rc::clone(&replay.observations),
                    invoked_at,
                }
            ))));

        let observations = &replay.observations;
        let applied = self.mark_syntax_diagnostic_observation_applied(observations.id);
        #[cfg(test)]
        recovery_history_tests::record_replay_decision(observations.id, applied);
        if !applied {
            #[cfg(test)]
            recovery_history_tests::record_state("replay_already_applied", self);
            return;
        }
        // Replay is deliberately report-only: continuation candidates are
        // branch-local state tied to the fresh continuation sentinel. A memo
        // hit may reproduce the diagnostic DAG and ordinary candidates, but
        // must not manufacture continuation expectations from an old frame.
        let mut pending = observations
            .observations
            .iter()
            .enumerate()
            .rev()
            .map(|(index, observation)| replay_pending_item(observation, observations.id, index))
            .collect::<Vec<_>>();
        while let Some(item) = pending.pop() {
            #[cfg(any(test, feature = "parser_work_counters"))]
            note_recovery_observation_replay_visit();
            match item.observation.as_data() {
                data!(SyntaxDiagnosticObservation::Candidate(error))
                | data!(SyntaxDiagnosticObservation::Preserved(error)) => {
                    if self.recovery_trial.is_some() {
                        self.merge_diagnostic_candidate(error.clone());
                    } else {
                        self.merge_strict_diagnostic_candidate(error.clone());
                    }
                }
                data!(SyntaxDiagnosticObservation::Nested(nested)) => {
                    let applied =
                        self.mark_syntax_diagnostic_observation_applied(nested.observations.id);
                    #[cfg(test)]
                    recovery_history_tests::record_replay_decision(nested.observations.id, applied);
                    if applied {
                        pending.extend(
                            nested
                                .observations
                                .observations
                                .iter()
                                .enumerate()
                                .rev()
                                .map(|(index, observation)| {
                                    replay_pending_item(observation, nested.observations.id, index)
                                }),
                        );
                    }
                }
                // The kept candidates of a restricted region were recorded again as
                // preserved candidates, so the report has them already.
                data!(SyntaxDiagnosticObservation::Restricted { start: _start, .. }) => {
                    item.meta.record_restricted_skip(*_start);
                }
            }
        }
        #[cfg(test)]
        recovery_history_tests::record_state("replay_diagnostic_observations", self);
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|node| node.id.0.get() > 0))]
    fn finalize_syntax_rule_observation(
        frame: &mut SyntaxMemoRuleFrame<'tokens>,
        trial: &SyntaxRecoveryMemoTrial<'tokens>,
    ) -> Option<Rc<SyntaxRuleObservationNode>> {
        if let Some(node) = &frame.finalized_rule_observation_node {
            return Some(Rc::clone(node));
        }
        let Some(observation) = frame.rule_observation.clone() else {
            debug_assert!(frame.child_rule_observation_nodes.len() <= 1);
            return frame.child_rule_observation_nodes.first().cloned();
        };
        #[cfg(any(test, feature = "parser_work_counters"))]
        note_recovery_observation_edges(1, frame.child_rule_observation_nodes.len());
        let observed_bounds = frame.child_rule_observation_nodes.iter().fold(
            RuleObservationBounds::new(observation.start, observation.start),
            |bounds, child| bounds.include(child.observed_bounds),
        );
        let node = Rc::new(new!(SyntaxRuleObservationNode {
            id: trial.allocate_rule_observation_node_id(),
            observation,
            observed_bounds,
            children: SyntaxRuleObservationChildren::from_vec(
                frame.child_rule_observation_nodes.clone(),
            ),
        }));
        frame.finalized_rule_observation_node = Some(Rc::clone(&node));
        Some(node)
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|replay| !replay.observations.observations.is_empty()))]
    fn finalize_syntax_diagnostic_observations(
        frame: &mut SyntaxMemoRuleFrame<'tokens>,
    ) -> Option<SyntaxDiagnosticReplay<'tokens>> {
        if let Some(replay) = &frame.finalized_diagnostic_observations {
            return Some(replay.clone());
        }
        // A rule whose only observation is one nested rule replays that rule where this rule
        // invoked it.
        if frame.diagnostic_observations.len() == 1
            && let data!(SyntaxDiagnosticObservation::Nested(replay)) =
                frame.diagnostic_observations[0].as_data()
        {
            return Some(replay.clone());
        }
        if frame.diagnostic_observations.is_empty() {
            return None;
        }
        let replay = new!(SyntaxDiagnosticReplay {
            observations: Rc::new(new!(SyntaxDiagnosticObservations {
                id: frame.diagnostic_observation_id,
                caller_rule_len: frame.caller_rules.len(),
                observations: SyntaxDiagnosticObservationRun::from_vec(std::mem::take(
                    &mut frame.diagnostic_observations,
                )),
                furthest_start: std::cell::OnceCell::new(),
            })),
            invoked_at: new!(RulePath::Chain(frame.caller_rules.clone())),
        });
        frame.finalized_diagnostic_observations = Some(replay.clone());
        Some(replay)
    }

    #[requires(self.recovery_trial.is_some())]
    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(ret.0.is_some() == !self.syntax_memo_rule_blocks_memo_replay())]
    fn current_syntax_memo_observations(
        &mut self,
    ) -> (
        Option<Rc<SyntaxRuleObservationNode>>,
        Option<SyntaxDiagnosticReplay<'tokens>>,
    ) {
        let trial = self
            .recovery_trial
            .as_ref()
            .expect("recovery memo trial is active")
            .memo_trial
            .clone();
        let frame = self
            .syntax_memo_rule_frames
            .last_mut()
            .expect("syntax memo rule frame is active");
        let rule_observation_node = if frame.sensitivity != SyntaxMemoSensitivity::Insensitive {
            None
        } else {
            Some(
                Self::finalize_syntax_rule_observation(frame, &trial)
                    .expect("a freshly evaluated insensitive recovery rule records itself"),
            )
        };
        let diagnostic_observations = Self::finalize_syntax_diagnostic_observations(frame);
        if let Some(replay) = &diagnostic_observations {
            self.mark_syntax_diagnostic_observation_applied(replay.observations.id);
        }
        (rule_observation_node, diagnostic_observations)
    }

    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(true)]
    fn current_syntax_memo_recovery_checkpoint_observations(
        &mut self,
    ) -> Option<Rc<SyntaxRecoveryCheckpointObservations>> {
        let collection = self.recovery_checkpoint_collection.full_mut()?;
        let observation_end = collection.observation_count();
        let frame = self
            .syntax_memo_rule_frames
            .last_mut()
            .expect("syntax memo rule frame is active");
        let frame = frame
            .recovery_checkpoint
            .as_mut()
            .expect("Full collection has a Full frame");
        if let Some(observations) = &frame.finalized_recovery_checkpoint_observations {
            return Some(Rc::clone(observations));
        }
        let observation_start = frame.recovery_checkpoint_observation_range.start;
        debug_assert!(
            observation_start <= observation_end,
            "a rule's checkpoint observations form a forward range",
        );
        frame.recovery_checkpoint_observation_range = new!(RecoveryCheckpointObservationRange {
            start: observation_start,
            end: observation_end,
        });

        let snapshot_mark = collection.begin_snapshot();
        let mut checkpoints = Vec::new();
        let mut direct_observation_start = observation_start;
        for child in &frame.child_recovery_checkpoint_observations {
            debug_assert!(
                direct_observation_start <= child.range.start && child.range.end <= observation_end,
                "child checkpoint observation ranges are ordered within their parent",
            );
            collection.append_unique_range_to(
                direct_observation_start,
                child.range.start,
                snapshot_mark,
                &mut checkpoints,
            );
            direct_observation_start = child.range.end;
        }
        collection.append_unique_range_to(
            direct_observation_start,
            observation_end,
            snapshot_mark,
            &mut checkpoints,
        );

        let latest_token_index = checkpoints
            .iter()
            .map(|checkpoint| checkpoint.token_index)
            .chain(
                frame
                    .child_recovery_checkpoint_observations
                    .iter()
                    .map(|child| child.observations.latest_token_index),
            )
            .max()
            .unwrap_or(TokenLocation::eof(0));
        let observations = if checkpoints.is_empty()
            && frame.child_recovery_checkpoint_observations.len() == 1
        {
            Some(Rc::clone(
                &frame.child_recovery_checkpoint_observations[0].observations,
            ))
        } else if checkpoints.is_empty() && frame.child_recovery_checkpoint_observations.is_empty()
        {
            None
        } else {
            Some(Rc::new(new!(SyntaxRecoveryCheckpointObservations {
                checkpoints: checkpoints.into(),
                latest_token_index,
                children: SyntaxRecoveryCheckpointObservationChildren::from_vec(
                    frame
                        .child_recovery_checkpoint_observations
                        .iter()
                        .map(|child| Rc::clone(&child.observations))
                        .collect::<Vec<_>>(),
                ),
            })))
        };
        frame.finalized_recovery_checkpoint_observations = observations.as_ref().map(Rc::clone);
        observations
    }

    #[requires(!rule_name.is_empty())]
    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(true)]
    // This method is called immediately before recursive rule descent. Keeping
    // recovery memo lookup out of the caller bounds every rule frame while
    // compiling the type-independent bookkeeping only once.
    #[inline(never)]
    pub(super) fn syntax_memo_success(
        &mut self,
        rule_name: &'static str,
        start_location: TokenLocation,
        context: SyntaxMemoContext,
    ) -> Option<SyntaxMemoSuccessHit<'tokens>> {
        if syntax_memo_lookups_disabled() {
            return None;
        }
        let (memo, sensitive) = if let Some(trial) = &self.recovery_trial {
            let instance = RuleInstance::new(rule_name, start_location);
            let mut insensitive = None;
            if !self.syntax_memo_rule_blocks_memo_replay() {
                {
                    let store = trial.memo_trial.store.borrow();
                    insensitive = store.insensitive_successes.get(&instance).cloned();
                }
                if insensitive.is_none() && !shared_memo_lookups_disabled() {
                    insensitive = trial.memo_trial.shared_view.successes(&instance).cloned();
                }
                insensitive = insensitive.filter(|memo| {
                    self.memo_range_is_reusable(memo.start_location, memo.end_location)
                        && self.syntax_rule_observations_are_insensitive(
                            memo.rule_observation_node
                                .as_ref()
                                .expect("recovery memo entries record rule observations"),
                        )
                });
            }
            if let Some(memo) = insensitive {
                (memo, false)
            } else {
                let trial_id = context
                    .recovery_trial_id
                    .expect("recovered memo context has a trial identity");
                let store = trial.memo_trial.store.borrow();
                let memo = store.sensitive_successes.get(&RecoverySyntaxMemoKey {
                    instance,
                    trial_id,
                    recovery_index: context.recovery_index,
                })?;
                (memo.clone(), true)
            }
        } else {
            (
                self.syntax_memo
                    .get(&RuleInstance::new(rule_name, start_location))?
                    .clone(),
                false,
            )
        };
        #[cfg(test)]
        if self.recovery_trial.is_some() {
            recovery_history_tests::record_success_hit(
                rule_name,
                start_location,
                &memo,
                sensitive,
                context.recovery_index,
            );
        }
        Some(SyntaxMemoSuccessHit { memo, sensitive })
    }

    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(true)]
    #[inline(never)]
    pub(super) fn apply_syntax_memo_success(
        &mut self,
        hit: SyntaxMemoSuccessHit<'tokens>,
    ) -> SyntaxMemoReplayEffects<'tokens> {
        let SyntaxMemoSuccessHit { memo, sensitive } = hit;
        self.note_observed_failure_location(memo.observed_failure_upper_bound);
        let data!(SyntaxMemoSuccess {
            end_location,
            consumed_recovery_directives,
            effective_fail_token_indices,
            side_effects,
            rule_observation_node,
            ..
        }) = memo.into_data();
        if sensitive {
            self.mark_syntax_memo_rule_directive_sensitive();
            let trial = self
                .recovery_trial
                .as_mut()
                .expect("a sensitive memo replay happens only in a recovery trial");
            trial
                .effective_fail_token_indices
                .extend_from_slice(&effective_fail_token_indices);
            trial.consumed_directives = consumed_recovery_directives;
        }
        if let Some(node) = rule_observation_node {
            self.replay_syntax_rule_observation(node);
        }
        SyntaxMemoReplayEffects {
            end_location,
            side_effects,
        }
    }

    #[requires(self.disposable())]
    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[ensures(ret.is_none_or(|hit| hit.start_location == key.start))]
    fn memo_site(&mut self, key: RuleInstance) -> Option<MemoSite> {
        if syntax_memo_lookups_disabled() {
            return None;
        }
        let StrictFailureMemo::Sites(table) = &self.syntax_failure_memo else {
            unreachable!("only disposable attempts store sites")
        };
        let hit = *table.get(&key)?;
        self.note_observed_failure_location(hit.observed_failure_upper_bound);
        Some(hit)
    }

    #[requires(!rule_name.is_empty())]
    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[requires(!self.disposable())]
    #[ensures(true)]
    pub(in crate::grammar) fn syntax_memo_failure(
        &mut self,
        rule_name: &'static str,
        start_location: TokenLocation,
        context: SyntaxMemoContext,
    ) -> Option<SyntaxMemoFailure<'tokens>> {
        if syntax_memo_lookups_disabled() {
            return None;
        }
        if let Some(trial) = &self.recovery_trial {
            let instance = RuleInstance::new(rule_name, start_location);
            let mut insensitive = None;
            if !self.syntax_memo_rule_blocks_memo_replay() {
                {
                    let store = trial.memo_trial.store.borrow();
                    insensitive = store.insensitive_failures.get(&instance).cloned();
                }
                if insensitive.is_none() && !shared_memo_lookups_disabled() {
                    insensitive = trial.memo_trial.shared_view.failures(&instance).cloned();
                }
                insensitive = insensitive.filter(|failure| {
                    self.memo_range_is_reusable(failure.start_location, failure.end_location)
                        && self.syntax_rule_observations_are_insensitive(
                            failure
                                .rule_observation_node
                                .as_ref()
                                .expect("recovery memo entries record rule observations"),
                        )
                });
            }
            let hit = insensitive.map(|failure| (failure, false)).or_else(|| {
                let trial_id = context
                    .recovery_trial_id
                    .expect("recovered memo context has a trial identity");
                let store = trial.memo_trial.store.borrow();
                store
                    .sensitive_failures
                    .get(&RecoverySyntaxMemoKey {
                        instance,
                        trial_id,
                        recovery_index: context.recovery_index,
                    })
                    .cloned()
                    .map(|failure| (failure, true))
            })?;
            let (failure, sensitive) = hit;
            if sensitive {
                self.mark_syntax_memo_rule_directive_sensitive();
            }
            if let Some(node) = failure.rule_observation_node.clone() {
                self.replay_syntax_rule_observation(node);
            } else {
                debug_assert!(
                    sensitive,
                    "only sensitive memo entries omit rule observations"
                );
            }
            self.note_observed_failure_location(failure.observed_failure_upper_bound);
            if let Some(observations) = &failure.recovery_checkpoint_observations {
                self.replay_recovery_checkpoint_observations(observations);
            }
            #[cfg(test)]
            recovery_history_tests::record_failure_hit(
                rule_name,
                start_location,
                &failure,
                sensitive,
                context.recovery_index,
            );
            return Some(failure);
        }
        let failure = self
            .syntax_failure_memo
            .reports()
            .get(&RuleInstance::new(rule_name, start_location))
            .cloned();
        if let Some(failure) = &failure {
            self.note_observed_failure_location(failure.observed_failure_upper_bound);
        }
        failure
    }

    #[cfg(test)]
    #[requires(!rule_name.is_empty())]
    #[requires(end_location >= start_location)]
    #[requires(context.recovery_index <= self.consumed_recovery_directives())]
    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[requires(self.syntax_location_byte_offsets.is_empty() || start_location.as_index() < self.syntax_location_byte_offsets.len())]
    #[requires(self.syntax_location_byte_offsets.is_empty() || end_location.as_index() < self.syntax_location_byte_offsets.len())]
    // `ret` is the stop decision already taken above. Repeating `parse_stop`
    // here would load the flag a second time on every store.
    #[ensures(
        !ret || self.recovery_enabled()
            || self.syntax_memo.contains_key(&RuleInstance::new(rule_name, start_location))
    )]
    // Do not fold recovery side-effect snapshots into the recursive wasm rule
    // wrapper; V8 reserves frame space for inlined locals across the descent.
    #[inline(never)]
    pub(super) fn store_syntax_memo_success(
        &mut self,
        rule_name: &'static str,
        start_location: TokenLocation,
        context: SyntaxMemoContext,
        end_location: TokenLocation,
        value: SyntaxMemoValue,
        warnings: Vec<SyntaxWarning>,
    ) -> bool {
        self.store_syntax_memo_success_with_emissions(
            rule_name,
            start_location,
            context,
            end_location,
            value,
            WarningSegment::from_vec(warnings),
            MemoAcceptedConstructionTrace::default(),
        )
    }

    #[requires(!rule_name.is_empty())]
    #[requires(end_location >= start_location)]
    #[requires(context.recovery_index <= self.consumed_recovery_directives())]
    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[requires(self.syntax_location_byte_offsets.is_empty() || start_location.as_index() < self.syntax_location_byte_offsets.len())]
    #[requires(self.syntax_location_byte_offsets.is_empty() || end_location.as_index() < self.syntax_location_byte_offsets.len())]
    #[ensures(
        !ret || self.recovery_enabled()
            || self.syntax_memo.contains_key(&RuleInstance::new(rule_name, start_location))
    )]
    #[inline(never)]
    pub(super) fn store_syntax_memo_success_with_emissions(
        &mut self,
        rule_name: &'static str,
        start_location: TokenLocation,
        context: SyntaxMemoContext,
        end_location: TokenLocation,
        value: SyntaxMemoValue,
        warnings: WarningSegment,
        accepted_construction_trace: MemoAcceptedConstructionTrace,
    ) -> bool {
        #[cfg(any(test, feature = "parser_work_counters"))]
        note_recovery_grammar_key(
            RuleInstance::new(rule_name, start_location),
            context.recovery_index,
        );
        // A child that stopped must not become a memo the rest of this attempt
        // can replay. The flag is monotonic, so refusing the insert is enough.
        if !matches!(parse_stop(&self.cancellation, None), ParseStop::Continue) {
            #[cfg(test)]
            failure_tests::pop_unrecorded_enter();
            return false;
        }
        // The store tables are chosen by whether replay is blocked, for
        // either sensitivity reason, exactly as the single pre-split flag
        // chose them. That a directive-sensitive frame implies a trial is
        // stated as a ParserState expensive invariant, not asserted here.
        #[cfg(test)]
        failure_tests::record(
            rule_name,
            start_location,
            end_location,
            failure_tests::Decision::StoreSuccess,
        );
        let sensitive = self.syntax_memo_rule_blocks_memo_replay();
        let effective_fail_token_indices = if sensitive {
            self.recovery_trial.as_ref().map_or_else(Vec::new, |trial| {
                trial.effective_fail_token_indices
                    [context.recovery_index..trial.consumed_directives]
                    .to_vec()
            })
        } else {
            debug_assert_eq!(
                context.recovery_index,
                self.consumed_recovery_directives(),
                "an insensitive rule cannot consume recovery directives"
            );
            Vec::new()
        };
        let (rule_observation_node, diagnostic_observations) = if self.recovery_trial.is_some() {
            self.current_syntax_memo_observations()
        } else {
            (None, self.current_strict_diagnostic_observations())
        };
        let recovery_checkpoint_observations =
            self.current_syntax_memo_recovery_checkpoint_observations();
        let observed_failure_upper_bound = self
            .syntax_memo_rule_frames
            .last()
            .map_or(end_location, |frame| {
                frame.observed_failure_upper_bound.max(end_location)
            });
        #[cfg(feature = "parser_work_counters")]
        let sensitive = sensitive
            || (self.recovery_trial.is_some()
                && FORCE_RECOVERED_SUCCESSES_SENSITIVE.with(Cell::get));
        let success = new!(SyntaxMemoSuccess {
            history_serial: new_history_serial(),
            start_location,
            end_location,
            observed_failure_upper_bound,
            recovery_index: context.recovery_index,
            consumed_recovery_directives: self.consumed_recovery_directives(),
            effective_fail_token_indices,
            value,
            side_effects: SyntaxMemoSideEffects {
                warnings,
                accepted_construction_trace,
                recovery_checkpoint_observations,
                caller_rules: self.current_memo_rule_caller_rules(),
                diagnostic_observations,
            },
            rule_observation_node,
        });
        #[cfg(test)]
        if self.recovery_trial.is_some() {
            recovery_history_tests::record_success_store(
                rule_name,
                &success,
                sensitive,
                context.recovery_index,
            );
        }
        if let Some(trial) = &self.recovery_trial {
            let mut store = trial.memo_trial.store.borrow_mut();
            if sensitive {
                let trial_id = context
                    .recovery_trial_id
                    .expect("recovered memo context has a trial identity");
                note_syntax_memo_store();
                note_recovery_memo_store();
                store.sensitive_successes.insert(
                    RecoverySyntaxMemoKey {
                        instance: RuleInstance::new(rule_name, start_location),
                        trial_id,
                        recovery_index: context.recovery_index,
                    },
                    success,
                );
            } else {
                note_syntax_memo_store();
                note_recovery_memo_store();
                store
                    .insensitive_successes
                    .insert(RuleInstance::new(rule_name, start_location), success);
            }
        } else {
            note_syntax_memo_store();
            self.syntax_memo
                .insert(RuleInstance::new(rule_name, start_location), success);
        }
        true
    }

    #[requires(!rule_name.is_empty())]
    #[requires(error.is_site_only() == self.disposable())]
    #[requires(start_location <= exit_location)]
    #[requires(!self.syntax_memo_rule_frames.is_empty())]
    #[requires(self.syntax_location_byte_offsets.is_empty() || start_location.as_index() < self.syntax_location_byte_offsets.len())]
    // Same as the success store: the bool is the stop decision, so this
    // postcondition does not load the flag again.
    #[ensures(
        !ret || self.recovery_enabled()
            || self.syntax_failure_memo.contains_key(&RuleInstance::new(rule_name, start_location))
    )]
    pub(in crate::grammar) fn store_syntax_memo_failure(
        &mut self,
        rule_name: &'static str,
        start_location: TokenLocation,
        context: SyntaxMemoContext,
        error: Failure<'tokens>,
        exit_location: TokenLocation,
    ) -> bool {
        #[cfg(any(test, feature = "parser_work_counters"))]
        note_recovery_grammar_key(
            RuleInstance::new(rule_name, start_location),
            context.recovery_index,
        );
        if !matches!(parse_stop(&self.cancellation, None), ParseStop::Continue) {
            #[cfg(test)]
            failure_tests::pop_unrecorded_enter();
            return false;
        }
        let end_location = start_location.max(error.site().extent_end);
        let observed_failure_upper_bound = self
            .syntax_memo_rule_frames
            .last()
            .map_or(end_location, |frame| {
                frame.observed_failure_upper_bound.max(end_location)
            });
        #[cfg(test)]
        failure_tests::record(
            rule_name,
            start_location,
            exit_location,
            failure_tests::Decision::StoreFailure(new!(MemoSite {
                start_location,
                exit_location,
                site: error.site(),
                observed_failure_upper_bound,
            })),
        );
        let error = match error.into_data() {
            data!(Failure::Site(site)) => {
                let StrictFailureMemo::Sites(table) = &mut self.syntax_failure_memo else {
                    unreachable!("a site belongs to a disposable attempt")
                };
                note_syntax_memo_store();
                table.insert(
                    RuleInstance::new(rule_name, start_location),
                    new!(MemoSite {
                        start_location,
                        exit_location,
                        site,
                        observed_failure_upper_bound
                    }),
                );
                return true;
            }
            data!(Failure::Report(error)) => error,
        };
        let sensitive = self.syntax_memo_rule_blocks_memo_replay();
        let observations = self
            .recovery_trial
            .is_some()
            .then(|| self.current_syntax_memo_observations());
        let recovery_checkpoint_observations = if self.recovery_trial.is_some() {
            self.current_syntax_memo_recovery_checkpoint_observations()
        } else {
            None
        };
        if let Some(trial) = &self.recovery_trial {
            let (rule_observation_node, diagnostic_observations) =
                observations.expect("recovery memo observations were finalized");
            let failure = new!(SyntaxMemoFailure {
                history_serial: new_history_serial(),
                start_location,
                end_location,
                observed_failure_upper_bound,
                exit_location,
                caller_rules: self.current_memo_rule_caller_rules(),
                error,
                recovery_checkpoint_observations,
                diagnostic_observations,
                rule_observation_node,
            });
            #[cfg(test)]
            recovery_history_tests::record_failure_store(
                rule_name,
                &failure,
                sensitive,
                context.recovery_index,
            );
            let mut store = trial.memo_trial.store.borrow_mut();
            if sensitive {
                let trial_id = context
                    .recovery_trial_id
                    .expect("recovered memo context has a trial identity");
                note_syntax_memo_store();
                note_recovery_memo_store();
                store.sensitive_failures.insert(
                    RecoverySyntaxMemoKey {
                        instance: RuleInstance::new(rule_name, start_location),
                        trial_id,
                        recovery_index: context.recovery_index,
                    },
                    failure,
                );
            } else {
                note_syntax_memo_store();
                note_recovery_memo_store();
                store
                    .insensitive_failures
                    .insert(RuleInstance::new(rule_name, start_location), failure);
            }
            return true;
        }
        let diagnostic_observations = self.current_strict_diagnostic_observations();
        note_syntax_memo_store();
        let caller_rules = self.current_memo_rule_caller_rules();
        let StrictFailureMemo::Reports(table) = &mut self.syntax_failure_memo else {
            unreachable!("a report belongs to a reporting attempt")
        };
        table.insert(
            RuleInstance::new(rule_name, start_location),
            new!(SyntaxMemoFailure {
                history_serial: new_history_serial(),
                start_location,
                end_location,
                observed_failure_upper_bound,
                exit_location,
                caller_rules,
                error,
                recovery_checkpoint_observations: None,
                diagnostic_observations,
                rule_observation_node: None,
            }),
        );
        true
    }

    #[requires(!rule_name.is_empty())]
    #[requires(self.syntax_location_byte_offsets.is_empty() || start_location.as_index() < self.syntax_location_byte_offsets.len())]
    #[ensures(ret == SyntaxMemoRuleEntry::Entered && !self.recovery_enabled() -> self.syntax_memo_in_progress.contains(&RuleInstance::new(rule_name, start_location)))]
    #[ensures(ret == SyntaxMemoRuleEntry::Entered && self.recovery_enabled() -> self.syntax_recovery_memo_in_progress.contains(&RecoverySyntaxMemoInProgressKey {
                    instance: RuleInstance::new(rule_name, start_location),
                    recovery_index: context.recovery_index,
                }))]
    // A completion deadline must be observable inside a single recovery
    // trial. Keep the query in this existing non-generic descent boundary so
    // ordinary generated rule frames retain their original stack shape.
    #[inline(never)]
    pub(super) fn enter_syntax_memo_rule(
        &mut self,
        rule_name: &'static str,
        start_location: TokenLocation,
        context: SyntaxMemoContext,
    ) -> SyntaxMemoRuleEntry {
        // Parses stop only through `parse_stop`, including the post-parse
        // discards. A stopped entry does not store a failure memo: the
        // caller rewinds the attempt, and the memo stores refuse a set flag.
        // Entry, recursion and a stop are three different outcomes and the
        // caller must not have to guess which one a `false` meant (#1168).
        if !matches!(
            parse_stop(&self.cancellation, self.continuation_time_limit),
            ParseStop::Continue
        ) {
            return SyntaxMemoRuleEntry::Stopped;
        }
        let entered = if self.recovery_enabled() {
            self.syntax_recovery_memo_in_progress
                .insert(RecoverySyntaxMemoInProgressKey {
                    instance: RuleInstance::new(rule_name, start_location),
                    recovery_index: context.recovery_index,
                })
        } else {
            self.syntax_memo_in_progress
                .insert(RuleInstance::new(rule_name, start_location))
        };
        if entered {
            SyntaxMemoRuleEntry::Entered
        } else {
            SyntaxMemoRuleEntry::AlreadyInProgress
        }
    }

    #[requires(!rule_name.is_empty())]
    #[ensures(!self.syntax_memo_in_progress.contains(&RuleInstance::new(rule_name, start_location)))]
    #[ensures(!self.syntax_recovery_memo_in_progress.contains(&RecoverySyntaxMemoInProgressKey {
                    instance: RuleInstance::new(rule_name, start_location),
                    recovery_index: context.recovery_index,
                }))]
    pub(super) fn exit_syntax_memo_rule(
        &mut self,
        rule_name: &'static str,
        start_location: TokenLocation,
        context: SyntaxMemoContext,
    ) {
        if self.recovery_enabled() {
            self.syntax_recovery_memo_in_progress
                .remove(&RecoverySyntaxMemoInProgressKey {
                    instance: RuleInstance::new(rule_name, start_location),
                    recovery_index: context.recovery_index,
                });
        } else {
            self.syntax_memo_in_progress
                .remove(&RuleInstance::new(rule_name, start_location));
        }
    }

    #[requires(true)]
    #[ensures(self.warnings.len() == old(self.warnings.len()) + side_effects.warnings.len())]
    pub(in crate::grammar) fn replay_syntax_memo_side_effects(
        &mut self,
        side_effects: &SyntaxMemoSideEffects<'tokens>,
    ) {
        let warnings = side_effects.warnings.to_vec();
        self.warnings.extend_from_slice(&warnings);
        for warning in warnings {
            self.warning_history.push(warning);
        }
        self.construction_trace
            .replay_memo(&side_effects.accepted_construction_trace);
        if let Some(observations) = &side_effects.recovery_checkpoint_observations {
            self.replay_recovery_checkpoint_observations(observations);
        }
        self.replay_syntax_diagnostic_observations(
            side_effects.diagnostic_observations.as_ref(),
            &side_effects.caller_rules,
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn replay_recovery_checkpoint_observations(
        &mut self,
        observations: &Rc<SyntaxRecoveryCheckpointObservations>,
    ) {
        assert!(
            !matches!(
                self.recovery_checkpoint_collection,
                RecoveryCheckpointStorage::Strict(_)
            ),
            "a strict state must not receive foreign checkpoint observations"
        );
        let Some(collection) = self.recovery_checkpoint_collection.full_mut() else {
            return;
        };
        collection.record_observation_root(observations);
        let observation_end = collection.observation_count();
        let frame = self
            .syntax_memo_rule_frames
            .last_mut()
            .expect("syntax memo rule frame is active");
        let frame = frame
            .recovery_checkpoint
            .as_mut()
            .expect("Full collection has a Full frame");
        debug_assert_eq!(
            frame.recovery_checkpoint_observation_range.start, observation_end,
            "memo replay precedes fresh checkpoint observations",
        );
        frame.recovery_checkpoint_observation_range = new!(RecoveryCheckpointObservationRange {
            start: observation_end,
            end: observation_end,
        });
        frame.finalized_recovery_checkpoint_observations = Some(Rc::clone(observations));
    }

    #[requires(error.site().is_some())]
    #[ensures(true)]
    pub(in crate::grammar) fn record_diagnostic_candidate(
        &mut self,
        error: SyntaxParseError<'tokens>,
    ) {
        self.record_diagnostic_candidate_as(error, RecordedCandidateKind::Candidate);
    }

    /// Records a candidate with the current context and rule stacks, observed as `kind`.
    #[requires(true)]
    #[ensures(true)]
    fn record_diagnostic_candidate_as(
        &mut self,
        error: SyntaxParseError<'tokens>,
        kind: RecordedCandidateKind,
    ) {
        self.note_observed_failure_location(error.failure_location());
        if self.failure_reporting != FailureReporting::Full {
            return;
        }
        let error = error
            .with_active_contexts(self.active_syntax_context_stack.clone())
            .with_active_rule_contexts(self.active_syntax_rule_stack.clone());
        if self.diagnostic_candidate_is_at_continuation_cut(&error)
            && !self
                .continuation_diagnostic_candidates
                .iter()
                .any(|candidate| candidate.same_report_content(&error))
        {
            self.continuation_diagnostic_candidates.push(error.clone());
        }
        #[cfg(test)]
        recovery_history_tests::record_error("record_candidate", &error);
        let observation = match kind {
            RecordedCandidateKind::Candidate => {
                new!(SyntaxDiagnosticObservation::Candidate(error.clone()))
            }
            RecordedCandidateKind::Preserved => {
                new!(SyntaxDiagnosticObservation::Preserved(error.clone()))
            }
        };
        match self.syntax_memo_rule_frames.last_mut() {
            Some(frame) => frame.diagnostic_observations.push(observation),
            None => self.root_diagnostic_observations.push(observation),
        }
        if self.recovery_trial.is_some() {
            self.merge_diagnostic_candidate(error);
        } else {
            self.merge_strict_diagnostic_candidate(error);
        }
        #[cfg(test)]
        recovery_history_tests::record_state("record_candidate", self);
    }

    #[requires(self.recovery_trial.is_none())]
    #[ensures(true)]
    fn merge_strict_diagnostic_candidate(&mut self, error: SyntaxParseError<'tokens>) {
        self.diagnostic_candidates.merge(error);
    }

    #[requires(self.recovery_trial.is_some())]
    #[ensures(true)]
    fn merge_diagnostic_candidate(&mut self, error: SyntaxParseError<'tokens>) {
        self.diagnostic_candidates.merge(error);
    }

    #[requires(true)]
    #[ensures(ret.len() == self.diagnostic_candidates.len())]
    pub(in crate::grammar) fn diagnostic_candidates_snapshot(
        &self,
    ) -> Vec<SyntaxParseError<'tokens>> {
        self.diagnostic_candidates.snapshot()
    }

    #[requires(true)]
    #[ensures(ret.replay_log_len == self.applied_syntax_diagnostic_log.len())]
    #[ensures(ret.candidate_mark == self.diagnostic_candidates.mark())]
    pub(super) fn diagnostic_checkpoint(&self) -> SyntaxDiagnosticCheckpoint {
        let checkpoint = SyntaxDiagnosticCheckpoint {
            candidate_mark: self.diagnostic_candidates.mark(),
            replay_log_len: self.applied_syntax_diagnostic_log.len(),
            root_observation_len: self.root_diagnostic_observations.len(),
            frame: self.syntax_memo_rule_frames.last().map(|frame| {
                new!(SyntaxDiagnosticFrameMark {
                    frame_id: frame.diagnostic_observation_id,
                    frame_depth: self.syntax_memo_rule_frames.len(),
                    observation_len: frame.diagnostic_observations.len(),
                })
            }),
        };
        #[cfg(test)]
        recovery_history_tests::record_state("diagnostic_checkpoint", self);
        checkpoint
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|expectation| !expectation.tokens.is_empty()))]
    pub(super) fn continuation_expectations(&self) -> Vec<SyntaxExpectation> {
        self.continuation_diagnostic_candidates
            .iter()
            .cloned()
            .flat_map(|error| error.into_report_error().expectations())
            .collect()
    }

    #[requires(start_location <= failure_location)]
    #[ensures(self.continuation_cut.is_none() -> self.continuation_diagnostic_candidates.is_empty())]
    pub(in crate::grammar) fn record_continuation_rule_failure(
        &mut self,
        start_location: TokenLocation,
        failure_location: TokenLocation,
        error: &SyntaxParseError<'tokens>,
    ) {
        if !self.is_continuation_sentinel_location(failure_location)
            || !self
                .continuation_rule_or_enclosing_context_progressed(start_location, failure_location)
            || self
                .continuation_diagnostic_candidates
                .iter()
                .any(|candidate| candidate.same_report_content(&error))
        {
            return;
        }
        self.continuation_diagnostic_candidates.push(error.clone());
    }

    #[requires(start_location <= failure_location)]
    #[requires(self.is_continuation_sentinel_location(failure_location))]
    #[ensures(true)]
    fn continuation_rule_or_enclosing_context_progressed(
        &self,
        start_location: TokenLocation,
        failure_location: TokenLocation,
    ) -> bool {
        if failure_location > start_location {
            return true;
        }
        // At an empty document the grammar cannot consume a token before the
        // sentinel, but descending from the root into a start construct is
        // still meaningful grammar progress. Retain those rule failures so
        // expected continuations cover ordinary statement starts such as a
        // brivla, not only failures recorded directly by terminal parsers.
        if failure_location == TokenLocation::eof(0) {
            return true;
        }
        self.active_syntax_contexts
            .iter()
            .any(|context| context.start_location < failure_location)
    }

    #[requires(true)]
    #[ensures(ret -> self.continuation_cut.is_some())]
    fn diagnostic_candidate_is_at_continuation_cut(&self, error: &SyntaxParseError<'_>) -> bool {
        self.continuation_cut
            .zip(error.position())
            .is_some_and(|(cut, at)| cut.contains(at))
    }

    #[requires(checkpoint.candidate_mark <= self.diagnostic_candidates.mark())]
    #[requires(checkpoint.replay_log_len <= self.applied_syntax_diagnostic_log.len())]
    #[requires(match &checkpoint.frame {
        None => self.syntax_memo_rule_frames.is_empty(),
        Some(mark) => self.syntax_memo_rule_frames.len() == mark.frame_depth
            && self.syntax_memo_rule_frames.last().is_some_and(|frame|
                frame.diagnostic_observation_id == mark.frame_id
                && mark.observation_len <= frame.diagnostic_observations.len()
                && frame.finalized_diagnostic_observations.is_none()),
    })]
    #[ensures(self.diagnostic_candidates.mark() == old(checkpoint.candidate_mark))]
    #[ensures(self.applied_syntax_diagnostic_log.len() == old(checkpoint.replay_log_len))]
    pub(super) fn restore_diagnostics(&mut self, checkpoint: SyntaxDiagnosticCheckpoint) {
        if let Some(mark) = checkpoint.frame {
            // A live frame has not yet published its node. Finished child nodes
            // remain immutable in the cache; remove only this parent's suffix.
            self.syntax_memo_rule_frames
                .last_mut()
                .expect("checked frame")
                .diagnostic_observations
                .truncate(mark.observation_len);
        }
        while self.applied_syntax_diagnostic_log.len() > checkpoint.replay_log_len {
            let id = self
                .applied_syntax_diagnostic_log
                .pop()
                .expect("checked log suffix");
            let removed = self.replayed_syntax_diagnostic_observations.remove(&id);
            assert!(removed, "diagnostic journal and applied set agree");
        }
        self.root_diagnostic_observations
            .truncate(checkpoint.root_observation_len);
        self.diagnostic_candidates
            .restore(checkpoint.candidate_mark);
        #[cfg(test)]
        recovery_history_tests::record_state("restore_diagnostics", self);
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn restore_diagnostics_preserving_location(
        &mut self,
        checkpoint: SyntaxDiagnosticCheckpoint,
        start: TokenLocation,
    ) {
        let preserved = self
            .diagnostic_candidates
            .iter()
            .filter(|candidate| candidate.failure_location() == start)
            .cloned()
            .collect::<Vec<_>>();
        // The candidate list keeps one rule stack per candidate content, the one that
        // arrived first. The removed observations keep every path, also those of memo
        // replays, so they stay as a restricted region for the recovery frame ranks.
        let removed = match &checkpoint.frame {
            Some(mark) => self
                .syntax_memo_rule_frames
                .last()
                .map(|frame| frame.diagnostic_observations[mark.observation_len..].to_vec())
                .unwrap_or_default(),
            None => self.root_diagnostic_observations[checkpoint.root_observation_len..].to_vec(),
        };
        self.restore_diagnostics(checkpoint);
        if !removed.is_empty() {
            let restricted = new!(SyntaxDiagnosticObservation::Restricted {
                start,
                observations: Rc::new(SyntaxDiagnosticObservationRun::from_vec(removed)),
                restored_at: self.active_syntax_rule_stack.clone(),
            });
            match self.syntax_memo_rule_frames.last_mut() {
                Some(frame) => frame.diagnostic_observations.push(restricted),
                None => self.root_diagnostic_observations.push(restricted),
            }
        }
        for candidate in preserved {
            self.record_diagnostic_candidate_as(candidate, RecordedCandidateKind::Preserved);
        }
        #[cfg(test)]
        recovery_history_tests::record_state("restore_diagnostics_preserving_location", self);
    }

    #[requires(!construct.is_empty())]
    #[ensures(self.active_syntax_contexts.len() == old(self.active_syntax_contexts.len()) + 1)]
    pub(super) fn push_syntax_context(
        &mut self,
        construct: &'static str,
        start_location: TokenLocation,
        byte_start: usize,
    ) {
        let frame = SyntaxContextFrame::new(construct, start_location, byte_start);
        self.active_syntax_context_stack = self.active_syntax_context_stack.pushed(frame.clone());
        self.active_syntax_contexts.push(frame);
    }

    #[requires(!self.active_syntax_contexts.is_empty())]
    #[ensures(self.active_syntax_contexts.len() + 1 == old(self.active_syntax_contexts.len()))]
    pub(super) fn pop_syntax_context(&mut self) {
        self.active_syntax_contexts
            .pop()
            .expect("syntax context stack is non-empty");
        self.active_syntax_context_stack = self.active_syntax_context_stack.popped();
    }

    #[requires(true)]
    #[ensures(self.active_syntax_rules.len() == old(self.active_syntax_rules.len()) + 1)]
    pub(super) fn push_syntax_rule(&mut self, instance: RuleInstance) {
        let recovery_enabled = self.recovery_rule_parser_enabled(instance);
        let frame = SyntaxRuleFrame::new(instance, recovery_enabled);
        self.active_syntax_rule_stack = self.active_syntax_rule_stack.pushed(frame.clone());
        self.active_syntax_rules.push(frame);
    }

    #[requires(!self.active_syntax_rules.is_empty())]
    #[ensures(self.active_syntax_rules.len() + 1 == old(self.active_syntax_rules.len()))]
    pub(super) fn pop_syntax_rule(&mut self) {
        self.active_syntax_rules
            .pop()
            .expect("syntax rule stack is non-empty");
        self.active_syntax_rule_stack = self.active_syntax_rule_stack.popped();
    }

    #[requires(true)]
    #[ensures(true)]
    pub(in crate::grammar) fn diagnostic_candidate(&self) -> Option<SyntaxParseError<'tokens>> {
        self.diagnostic_candidates
            .iter()
            .cloned()
            .reduce(SyntaxParseError::merge_for_report)
    }

    /// The full-token byte start of the token at `location` (see
    /// `syntax_location_byte_offsets`): the one kind of byte position that
    /// location-derived values in this parser may be compared with.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn byte_offset_for_location(&self, location: TokenLocation) -> usize {
        self.syntax_location_byte_offsets
            .get(location.as_index())
            .copied()
            .unwrap_or_else(|| {
                self.syntax_location_byte_offsets
                    .last()
                    .copied()
                    .unwrap_or(0)
            })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn active_syntax_rules(&self) -> &[SyntaxRuleFrame] {
        &self.active_syntax_rules
    }

    #[requires(true)]
    #[ensures(ret.len() == self.active_syntax_contexts.len())]
    pub(in crate::grammar) fn active_syntax_context_stack(
        &self,
    ) -> SharedStack<SyntaxContextFrame> {
        self.active_syntax_context_stack.clone()
    }

    #[requires(true)]
    #[ensures(ret.len() == self.active_syntax_rules.len())]
    pub(in crate::grammar) fn active_syntax_rule_stack(&self) -> SharedStack<SyntaxRuleFrame> {
        self.active_syntax_rule_stack.clone()
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|action| match action.kind {
        RecoveryFieldActionKind::Abandon => action.item.is_none() == field_can_be_absent,
        RecoveryFieldActionKind::SkipThrough => !field_can_be_absent,
        RecoveryFieldActionKind::Resume => true,
        RecoveryFieldActionKind::BoundaryResync => false,
    }))]
    pub(super) fn recovery_field_action(
        &mut self,
        instance: RuleInstance,
        field_index: usize,
        input_location: TokenLocation,
        field_can_be_absent: bool,
    ) -> Option<RecoveryFieldAction> {
        self.recovery_field_action_with_match(
            instance,
            field_index,
            input_location,
            field_can_be_absent,
            false,
        )
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|action| match action.kind {
        RecoveryFieldActionKind::Abandon => action.item.is_none() == field_can_be_absent,
        RecoveryFieldActionKind::SkipThrough => !field_can_be_absent,
        RecoveryFieldActionKind::Resume => true,
        RecoveryFieldActionKind::BoundaryResync => false,
    }))]
    // Natural-stop matching runs only after the repeated item parser has
    // returned. Keep it out of that parser's live wasm recursion frame.
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    pub(super) fn recovery_field_action_at_natural_stop(
        &mut self,
        instance: RuleInstance,
        field_index: usize,
        input_location: TokenLocation,
        field_can_be_absent: bool,
    ) -> Option<RecoveryFieldAction> {
        self.recovery_field_action_with_match(
            instance,
            field_index,
            input_location,
            field_can_be_absent,
            true,
        )
    }

    #[requires(true)]
    #[ensures(ret -> self.recovery_trial.as_ref().is_some_and(|trial| trial.active_directive.is_none()))]
    pub(super) fn boundary_resync_catches_field_failure(
        &self,
        instance: RuleInstance,
        field_index: usize,
        field_start_location: TokenLocation,
    ) -> bool {
        if self
            .recovery_trial
            .as_ref()
            .is_some_and(|trial| trial.active_directive.is_some())
        {
            return false;
        }
        self.recovery_directives()
            .get(self.consumed_recovery_directives())
            .is_some_and(|directive| {
                directive.kind == RecoveryDirectiveKind::BoundaryResync
                    && directive.instance == instance
                    && directive.resume_target.reaches(field_index)
                    && directive
                        .boundary_unwind_start_token_index
                        .is_some_and(|unwind_start| unwind_start <= field_start_location)
                    && field_start_location < directive.resume_token_index
                    && field_start_location <= directive.fail_token_index
            })
    }

    #[requires(self.boundary_resync_catches_field_failure(
        instance,
        field_index,
        field_start_location,
    ))]
    #[ensures(matches!(
        ret.kind,
        RecoveryFieldActionKind::BoundaryResync | RecoveryFieldActionKind::Resume
    ))]
    pub(super) fn boundary_resync_field_action_after_failure(
        &mut self,
        instance: RuleInstance,
        field_index: usize,
        field_start_location: TokenLocation,
    ) -> RecoveryFieldAction {
        self.observe_recovery_directive_state();
        let directive = {
            let trial = self
                .recovery_trial
                .as_mut()
                .expect("a boundary resync fires only in a recovery trial");
            let directive = trial.directives[trial.consumed_directives].clone();
            trial
                .effective_fail_token_indices
                .push(field_start_location);
            trial.consumed_directives += 1;
            trial.active_directive = Some(new!(ActiveRecoveryDirective {
                directive: directive.clone(),
                effective_fail_token_index: field_start_location,
                skipped_item_emitted: true,
            }));
            directive
        };
        self.record_abandoned_recovery_range(BoundaryAbandonedRange::new(
            field_start_location,
            directive.resume_token_index,
        ));
        let item = self.recovery_item_for_directive(&directive, field_start_location);
        if directive.resume_target.passes(field_index) {
            RecoveryFieldAction::boundary_resync(item, directive.resume_token_index)
        } else {
            self.recovery_trial
                .as_mut()
                .expect("a boundary resync fires only in a recovery trial")
                .active_directive = None;
            RecoveryFieldAction::resume(Some(item), directive.resume_token_index)
        }
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|action| match action.kind {
        RecoveryFieldActionKind::Abandon => action.item.is_none() == field_can_be_absent,
        RecoveryFieldActionKind::SkipThrough => !field_can_be_absent,
        RecoveryFieldActionKind::Resume => true,
        RecoveryFieldActionKind::BoundaryResync => false,
    }))]
    #[cfg_attr(target_arch = "wasm32", inline(never))]
    fn recovery_field_action_with_match(
        &mut self,
        instance: RuleInstance,
        field_index: usize,
        input_location: TokenLocation,
        field_can_be_absent: bool,
        allow_earlier_natural_stop: bool,
    ) -> Option<RecoveryFieldAction> {
        self.observe_recovery_directive_state();
        if self
            .recovery_trial
            .as_ref()
            .is_none_or(|trial| trial.active_directive.is_none())
        {
            let directive_index = self.consumed_recovery_directives();
            let directive = self.recovery_directives().get(directive_index)?.clone();
            if directive.instance != instance
                || if allow_earlier_natural_stop {
                    !directive.natural_stop_enabled
                        || input_location >= directive.fail_token_index
                        || !directive.can_fire_at(input_location)
                } else {
                    directive.fail_token_index != input_location
                }
                || if allow_earlier_natural_stop {
                    input_location <= directive.instance.start
                        || (directive.resume_target != ResumeTarget::Return
                            && !directive.resume_target.resumes_at(field_index))
                } else {
                    !directive.resume_target.reaches(field_index)
                }
            {
                return None;
            }
            let trial = self
                .recovery_trial
                .as_mut()
                .expect("a recovery directive exists only in a recovery trial");
            trial.effective_fail_token_indices.push(input_location);
            trial.consumed_directives += 1;
            trial.active_directive = Some(new!(ActiveRecoveryDirective {
                directive,
                effective_fail_token_index: input_location,
                skipped_item_emitted: false,
            }));
        }

        let active = self
            .recovery_trial
            .as_ref()
            .and_then(|trial| trial.active_directive.as_ref())?;
        if active.directive.instance != instance {
            return None;
        }
        if active.directive.resume_target == ResumeTarget::Return
            && active.effective_fail_token_index < active.directive.fail_token_index
        {
            let active = self
                .recovery_trial
                .as_mut()
                .expect("a recovery directive exists only in a recovery trial")
                .active_directive
                .take()
                .expect("active directive was just inspected");
            let item = self
                .recovery_item_for_directive(&active.directive, active.effective_fail_token_index);
            return Some(RecoveryFieldAction::resume(
                Some(item),
                active.directive.resume_token_index,
            ));
        }
        if active.directive.resume_target.passes(field_index) {
            if field_can_be_absent {
                return Some(RecoveryFieldAction::abandon(None));
            }
            let directive = active.directive.clone();
            let skipped_item_emitted = active.skipped_item_emitted;
            let trial = self
                .recovery_trial
                .as_mut()
                .expect("a recovery directive exists only in a recovery trial");
            if let Some(active) = trial.active_directive.take() {
                trial.active_directive = Some(active.with_data(data! {
                    skipped_item_emitted: true,
                }));
            }
            if skipped_item_emitted {
                let item = self.missing_recovery_item_for_directive(&directive);
                return Some(RecoveryFieldAction::abandon(Some(item)));
            }
            // The first required field this directive abandons carries its skipped region, and
            // the input must move over that region here: a directive that returns has no later
            // resume field to advance at, so a skipped item emitted without advancing would
            // claim tokens its enclosing frames are then free to parse again. The caller advances from the directive's effective
            // failure location and builds the item from the range actually covered.
            return Some(RecoveryFieldAction::skip_through(
                directive.resume_token_index,
            ));
        }
        if active.directive.resume_target.resumes_at(field_index) {
            let directive = active.directive.clone();
            let effective_fail_token_index = active.effective_fail_token_index;
            let skipped_item_emitted = active.skipped_item_emitted;
            self.recovery_trial
                .as_mut()
                .expect("a recovery directive exists only in a recovery trial")
                .active_directive = None;
            let item = (!skipped_item_emitted)
                .then(|| self.recovery_item_for_directive(&directive, effective_fail_token_index));
            return Some(RecoveryFieldAction::resume(
                item,
                directive.resume_token_index,
            ));
        }
        None
    }

    /// A directive that returns is complete when its own rule ends. Each later directive, and each
    /// memo entry of the rule, then starts from the same state as after any other directive.
    #[requires(!rule.is_empty())]
    #[ensures(true)]
    pub(super) fn complete_recovery_return(&mut self, rule: &'static str, start: TokenLocation) {
        let Some(trial) = self.recovery_trial.as_mut() else {
            return;
        };
        if trial.active_directive.as_ref().is_some_and(|active| {
            active.directive.resume_target == ResumeTarget::Return
                && active.directive.instance == new!(RuleInstance { rule, start })
        }) {
            trial.active_directive = None;
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn trailing_recovery_field_action(
        &mut self,
        instance: RuleInstance,
        field_index: usize,
        input_location: TokenLocation,
    ) -> Option<(SyntaxRecoveryItem, TokenLocation)> {
        self.observe_recovery_directive_state();
        if self
            .recovery_trial
            .as_ref()
            .is_some_and(|trial| trial.active_directive.is_some())
        {
            return None;
        }
        let directive = self
            .recovery_directives()
            .get(self.consumed_recovery_directives())?
            .clone();
        if directive.instance != instance
            || directive.fail_token_index != input_location
            || !directive.resume_target.reaches(field_index)
        {
            return None;
        }
        let item = skipped_recovery_item(
            directive.error_index,
            self.recovery_tokens(),
            &directive,
            input_location,
        )?;
        let trial = self
            .recovery_trial
            .as_mut()
            .expect("a recovery directive exists only in a recovery trial");
        trial.effective_fail_token_indices.push(input_location);
        trial.consumed_directives += 1;
        if directive.resume_target.passes(field_index) {
            trial.active_directive = Some(new!(ActiveRecoveryDirective {
                directive: directive.clone(),
                effective_fail_token_index: input_location,
                skipped_item_emitted: true,
            }));
        }
        Some((item, directive.resume_token_index))
    }

    #[requires(true)]
    #[ensures(self.recovery_trial.is_none() -> ret.is_empty())]
    fn recovery_tokens(&self) -> &[Token] {
        self.recovery_trial
            .as_ref()
            .map_or(&[], |trial| &trial.tokens)
    }

    #[requires(true)]
    #[ensures(self.recovery_trial.is_none() -> ret.is_none())]
    fn recovery_source(&self) -> Option<&IndexedSource<'tokens>> {
        self.recovery_trial
            .as_ref()
            .and_then(|trial| trial.source.as_ref())
    }

    /// The recovery item for a `SkipThrough` action, built from the range the input actually
    /// advanced over: the skipped tokens when it moved, or the missing-field item when the
    /// directive's region was already empty.
    #[requires(start <= end && end <= TokenLocation::eof(self.recovery_tokens().len()))]
    #[requires(self.recovery_trial.as_ref().is_some_and(|trial| trial.active_directive.as_ref().is_some_and(|active| active.effective_fail_token_index == start)))]
    #[ensures(match ret.as_data() {
        data!(SyntaxRecoveryItem::SkippedTokens { tokens, .. }) => start < end && tokens.len() == end.as_index() - start.as_index(),
        data!(SyntaxRecoveryItem::MissingRequiredField { .. }) => start == end,
    })]
    pub(super) fn skipped_item_for_advance(
        &self,
        start: TokenLocation,
        end: TokenLocation,
    ) -> SyntaxRecoveryItem {
        let directive = &self
            .recovery_trial
            .as_ref()
            .and_then(|trial| trial.active_directive.as_ref())
            .expect("a skip-through action runs under its active directive")
            .directive;
        match Vec1::try_from_vec(self.recovery_tokens()[start.as_index()..end.as_index()].to_vec())
        {
            Ok(tokens) => new!(SyntaxRecoveryItem::SkippedTokens {
                error_index: directive.error_index,
                tokens,
            }),
            Err(_) => self.missing_recovery_item_for_directive(directive),
        }
    }

    #[requires(directive.fail_token_index <= directive.resume_token_index)]
    #[requires(effective_fail_token_index <= directive.fail_token_index)]
    #[requires(effective_fail_token_index <= directive.resume_token_index)]
    #[ensures(true)]
    pub(super) fn recovery_item_for_directive(
        &self,
        directive: &RecoveryDirective,
        effective_fail_token_index: TokenLocation,
    ) -> SyntaxRecoveryItem {
        skipped_recovery_item(
            directive.error_index,
            self.recovery_tokens(),
            directive,
            effective_fail_token_index,
        )
        .unwrap_or_else(|| {
            missing_recovery_item(
                directive.error_index,
                self.recovery_tokens(),
                self.recovery_source(),
                directive,
            )
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn missing_recovery_item_for_directive(
        &self,
        directive: &RecoveryDirective,
    ) -> SyntaxRecoveryItem {
        missing_recovery_item(
            directive.error_index,
            self.recovery_tokens(),
            self.recovery_source(),
            directive,
        )
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret <= self.warnings.len())]
    pub(super) fn warning_count(&self) -> usize {
        self.warnings.len()
    }

    #[requires(true)]
    #[ensures(ret == self.warning_history.len())]
    pub(super) fn warning_effect_position(&self) -> usize {
        self.warning_history.len()
    }

    #[requires(start <= self.warning_history.len())]
    #[ensures(ret.len() + start == self.warning_history.len())]
    pub(super) fn warnings_since(&self, start: usize) -> WarningSegment {
        WarningSegment::new(
            self.warning_history.clone(),
            start,
            self.warning_history.len(),
        )
    }

    #[requires(true)]
    #[ensures(self.warnings.len() == old(self.warnings.len()) + 1)]
    pub(super) fn warn(&mut self, construct: ExperimentalConstruct, anchor: &Token) {
        let anchor_index = self.anchor_index(anchor);
        let anchor = Token::bare(anchor.core_word().clone());
        let warning = SyntaxWarning::experimental_construct(construct, anchor_index, anchor);
        self.warnings.push(warning.clone());
        self.warning_history.push(warning);
    }

    #[requires(true)]
    #[ensures(self.warnings.len() == old(self.warnings.len()) + 1)]
    pub(super) fn warn_word(
        &mut self,
        construct: ExperimentalConstruct,
        context: &Token,
        anchor: &Word,
    ) {
        let anchor_index = self.anchor_index(context);
        let warning = SyntaxWarning::experimental_construct(
            construct,
            anchor_index,
            Token::bare(WordLike::bare(anchor.clone())),
        );
        self.warnings.push(warning.clone());
        self.warning_history.push(warning);
    }

    #[requires(true)]
    #[ensures(ret.trace.as_ref().is_none_or(|report| report.phase == TracePhase::Syntax))]
    #[ensures(ret.effective_fail_token_indices.len() + ret.unconsumed_recovery_directives == ret.recovery_directives.len())]
    pub(super) fn finish(mut self) -> ParserStateFinish {
        let mut recovery_trial = self.recovery_trial.take();
        if let Some(trial) = recovery_trial.as_mut()
            && trial.active_directive.as_ref().is_some_and(|active| {
                active.directive.kind == RecoveryDirectiveKind::BoundaryResync
            })
        {
            trial.active_directive = None;
            trial.consumed_directives = trial
                .consumed_directives
                .checked_sub(1)
                .expect("an active boundary directive has fired");
            trial
                .effective_fail_token_indices
                .pop()
                .expect("a fired boundary directive records its effective failure");
        }
        let (
            unconsumed_recovery_directives,
            effective_fail_token_indices,
            recovery_directives,
            completed_recovery_boundaries,
        ) = match recovery_trial {
            Some(trial) => (
                trial.directives.len() - trial.consumed_directives,
                trial.effective_fail_token_indices,
                trial.directives.into_vec(),
                trial.completed_boundaries,
            ),
            None => (0, Vec::new(), Vec::new(), Vec::new()),
        };
        let trace = std::mem::take(&mut self.trace).finish();
        let mut deduped = Vec::new();
        let mut seen_warnings = FxHashSet::default();
        for warning in self.warnings {
            #[cfg(any(test, feature = "parser_work_counters"))]
            note_recovery_warning_duplicate_probe();
            if seen_warnings.insert(warning.clone()) {
                deduped.push(warning);
            }
        }
        let recovery_checkpoints = std::mem::take(&mut self.recovery_checkpoint_collection);
        ParserStateFinish {
            warnings: deduped,
            accepted_construction_trace: self.construction_trace.into_accepted_trace(),
            trace,
            unconsumed_recovery_directives,
            recovery_directives,
            effective_fail_token_indices,
            completed_recovery_boundaries,
            recovery_checkpoints,
        }
    }

    #[requires(!name.is_empty())]
    #[ensures(true)]
    #[inline]
    pub(super) fn enter_rule_construction_trace(
        &mut self,
        name: &'static str,
    ) -> AcceptedConstructionTraceStart {
        self.construction_trace.enter_rule(name)
    }

    #[requires(!name.is_empty())]
    #[ensures(true)]
    #[inline]
    pub(super) fn finish_rule_construction_trace_success(
        &mut self,
        name: &'static str,
        start: AcceptedConstructionTraceStart,
    ) -> MemoAcceptedConstructionTrace {
        self.construction_trace.finish_rule_success(name, start)
    }

    #[requires(!target_rule.is_empty())]
    #[ensures(true)]
    #[inline]
    pub(super) fn enter_synthetic_struct_field_trace(
        &mut self,
        target_rule: &'static str,
        explicit_field_index: Option<usize>,
    ) -> AcceptedConstructionTraceScope {
        self.construction_trace
            .enter_synthetic_struct_field(target_rule, explicit_field_index)
    }

    #[requires(!target_rule.is_empty())]
    #[ensures(true)]
    #[inline]
    pub(super) fn exit_synthetic_struct_field_trace(
        &mut self,
        target_rule: &'static str,
        scope: AcceptedConstructionTraceScope,
        succeeded: bool,
    ) {
        self.construction_trace
            .exit_synthetic_struct_field(target_rule, scope, succeeded);
    }

    #[requires(true)]
    #[ensures(true)]
    #[inline]
    pub(super) fn accepted_recovery_emission_count(&self) -> usize {
        self.construction_trace.recovery_emission_count()
    }

    #[requires(true)]
    #[ensures(true)]
    #[inline]
    pub(super) fn accepted_rule_occurrence_count(&self) -> usize {
        self.construction_trace.rule_occurrence_count()
    }

    #[requires(!rule.is_empty())]
    #[ensures(true)]
    #[inline]
    pub(super) fn push_active_struct_field_step(
        &mut self,
        rule: &'static str,
        parser_field_index: usize,
        sequence_index: Option<usize>,
    ) -> usize {
        self.construction_trace
            .push_struct_field_step(rule, parser_field_index, sequence_index)
    }

    #[requires(true)]
    #[ensures(true)]
    #[inline]
    pub(super) fn push_active_sequence_element_step(&mut self, sequence_index: usize) -> usize {
        self.construction_trace
            .push_sequence_element_step(sequence_index)
    }

    #[requires(true)]
    #[ensures(true)]
    #[inline]
    pub(super) fn push_active_chain_element_step(&mut self, chain_index: usize) -> usize {
        self.construction_trace.push_chain_element_step(chain_index)
    }

    #[requires(true)]
    #[ensures(true)]
    #[inline]
    pub(super) fn truncate_active_struct_field_steps(&mut self, len: usize) {
        self.construction_trace.truncate_struct_field_steps(len);
    }

    #[requires(true)]
    #[ensures(true)]
    #[inline]
    pub(super) fn truncate_accepted_recovery_emissions(&mut self, len: usize) {
        self.construction_trace.truncate_recovery_emissions(len);
    }

    #[requires(true)]
    #[ensures(true)]
    #[inline]
    pub(super) fn truncate_accepted_rule_occurrences(&mut self, len: usize) {
        self.construction_trace.truncate_rule_occurrences(len);
    }

    #[requires(!rule.is_empty())]
    #[ensures(true)]
    #[inline]
    pub(super) fn record_accepted_recovery_emission(
        &mut self,
        rule: &'static str,
        parser_field_index: usize,
        sequence_index: Option<usize>,
        site: ParserRecoveryEmissionSite,
        item: &SyntaxRecoveryItem,
    ) {
        self.construction_trace.record_recovery_emission(
            rule,
            parser_field_index,
            sequence_index,
            site,
            item,
        );
    }

    #[requires(!rule.is_empty())]
    #[ensures(true)]
    pub(super) fn recovery_rule_instance(
        &self,
        rule: &'static str,
        location: TokenLocation,
    ) -> RuleInstance {
        self.active_syntax_rules
            .iter()
            .rev()
            .find(|frame| frame.rule() == rule)
            .map_or_else(|| RuleInstance::new(rule, location), |frame| frame.instance)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn record_recovery_checkpoint(
        &mut self,
        instance: RuleInstance,
        token_index: TokenLocation,
        field_index: usize,
        kind: RecoveryCheckpointKind,
    ) {
        match &mut self.recovery_checkpoint_collection {
            RecoveryCheckpointStorage::None => {}
            RecoveryCheckpointStorage::Strict(index) => {
                #[cfg(any(test, feature = "parser_work_counters"))]
                let previous_site_count = index.minimum_field_indices.len();
                #[cfg(any(test, feature = "parser_work_counters"))]
                update_recovery_work(|work| work.strict_checkpoint_records += 1);
                index.record(RecoveryCheckpoint::new(
                    instance,
                    token_index,
                    field_index,
                    kind,
                ));
                #[cfg(any(test, feature = "parser_work_counters"))]
                if index.minimum_field_indices.len() > previous_site_count {
                    update_recovery_work(|work| work.strict_checkpoint_sites += 1);
                }
            }
            RecoveryCheckpointStorage::Full(collection) => {
                // Each memoized subtree must retain its own observation even
                // when an ancestor or an earlier trial recorded the same site.
                let active_frame_start = self
                    .syntax_memo_rule_frames
                    .last()
                    .and_then(|frame| frame.recovery_checkpoint.as_ref())
                    .map(|frame| frame.recovery_checkpoint_observation_range.start);
                collection.record(
                    RecoveryCheckpoint::new(instance, token_index, field_index, kind),
                    active_frame_start,
                );
            }
        }
    }

    #[requires(true)]
    #[ensures(matches!(self.trace, TraceRecorder::Disabled) -> !ret)]
    pub(super) fn trace_enabled(&self) -> bool {
        self.trace.is_enabled()
    }

    #[requires(true)]
    #[ensures(matches!(self.trace, TraceRecorder::Disabled) -> !ret)]
    pub(super) fn trace_should_record(&self, level: TraceLevel, label: &str) -> bool {
        self.trace.should_record(level, label)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn trace_token_observable(&self) -> bool {
        !self.trace.is_truncated()
            && self
                .trace
                .should_record(TraceLevel::Primitives, TraceEventKind::Token.name())
    }

    #[requires(kind != TraceEventKind::ConstructReplayed)]
    #[requires(byte_start <= byte_end)]
    #[ensures(true)]
    pub(super) fn trace_event(
        &mut self,
        level: TraceLevel,
        kind: TraceEventKind,
        label: &str,
        byte_start: usize,
        byte_end: usize,
        detail: impl FnOnce() -> Option<String>,
    ) {
        self.trace
            .record_with_detail(level, kind, label, byte_start, byte_end, detail);
    }

    #[requires(byte_start <= byte_end)]
    #[ensures(true)]
    pub(super) fn trace_enter_construct(
        &mut self,
        level: TraceLevel,
        label: &str,
        byte_start: usize,
        byte_end: usize,
    ) {
        self.trace
            .enter_construct(level, label, byte_start, byte_end);
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn replay_event_suppressed(&self, rule: &str) -> bool {
        SUPPRESSED_REPLAY_RULE.with(|suppressed| suppressed.borrow().as_deref() == Some(rule))
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn record_rule_enter_return(&self, record: RuleEnterReturnRecord) {
        // Only returns on a traced state can produce trace events. An
        // isolated warning probe runs on an untraced state and must not be
        // counted (#1168).
        if self.trace_enabled() {
            RULE_ENTER_RETURNS.with(|records| records.borrow_mut().push(record));
        }
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn record_rule_enter_stopped(&self) {
        // Only stops on a traced state can affect the attempt's trace (#1168).
        if self.trace_enabled() {
            RULE_ENTER_STOPPED_RETURNS.with(|count| count.set(count.get() + 1));
        }
    }

    #[requires(!label.is_empty())]
    #[requires(!rule.is_empty())]
    #[requires(byte_start <= byte_end)]
    #[ensures(true)]
    pub(super) fn trace_replayed_construct(
        &mut self,
        label: &str,
        rule: &str,
        outcome: TraceReplayOutcome,
        byte_start: usize,
        byte_end: usize,
    ) {
        self.trace
            .record_replayed(TraceLevel::Top, label, rule, outcome, byte_start, byte_end);
    }

    #[requires(kind != TraceEventKind::ConstructReplayed)]
    #[requires(byte_start <= byte_end)]
    #[ensures(true)]
    pub(super) fn trace_exit_construct(
        &mut self,
        level: TraceLevel,
        kind: TraceEventKind,
        label: &str,
        byte_start: usize,
        byte_end: usize,
        detail: impl FnOnce() -> Option<String>,
    ) {
        self.trace
            .exit_construct(level, kind, label, byte_start, byte_end, detail);
    }

    #[requires(true)]
    #[ensures(ret < self.anchor_token_identities.len() || self.anchor_token_identities.is_empty())]
    fn anchor_index(&self, anchor: &Token) -> usize {
        #[cfg(any(test, feature = "parser_work_counters"))]
        note_recovery_warning_anchor_candidates(1);
        self.anchor_token_first_indices
            .get(&anchor.identity())
            .copied()
            .unwrap_or(0)
    }
}

#[bityzba::contract_trait]
impl<'tokens> Inspector<'tokens> for ParserState<'tokens> {
    #[requires(true)]
    #[ensures(true)]
    fn on_token(&mut self, token: &Token, span: SimpleSpan) {
        if !self.trace_should_record(TraceLevel::Primitives, TraceEventKind::Token.name()) {
            return;
        }
        // The span that `next` read this token with: the full `SpannedToken`
        // span (already ordered), the same span the terminal events
        // report, not the first source word of the token (#1176).
        self.trace_event(
            TraceLevel::Primitives,
            TraceEventKind::Token,
            TraceEventKind::Token.name(),
            span.start,
            span.end,
            || Some(trace_word_label(token)),
        );
    }

    #[requires(true)]
    #[ensures(ret.warning_count == self.warnings.len())]
    fn on_save<'parse>(&self, _cursor: &Cursor<'tokens, 'parse>) -> ParserCheckpoint {
        ParserCheckpoint {
            warning_count: self.warnings.len(),
            warning_history: self.warning_history.clone(),
            construction_trace: self.construction_trace.save_checkpoint(),
            syntax_context_count: self.active_syntax_contexts.len(),
            syntax_rule_count: self.active_syntax_rules.len(),
            recovery: self.recovery_trial.as_ref().map(|trial| {
                new!(ParserRecoveryCheckpoint {
                    consumed_recovery_directives: trial.consumed_directives,
                    active_recovery_directive: trial.active_directive.clone(),
                    abandoned_range_count: trial.abandoned_ranges.len(),
                    completed_boundary_count: trial.completed_boundaries.len(),
                })
            }),
            trace_save: self
                .trace_should_record(TraceLevel::Primitives, TraceEventKind::Save.name()),
        }
    }

    #[requires(true)]
    #[ensures(self.warnings.len() <= old(self.warnings.len()))]
    fn on_rewind<'parse>(&mut self, marker: &Checkpoint<'tokens, 'parse>) {
        if marker.inspector().trace_save {
            self.trace_event(
                TraceLevel::Primitives,
                TraceEventKind::Save,
                TraceEventKind::Save.name(),
                0,
                0,
                || None,
            );
        }
        self.trace_event(
            TraceLevel::Primitives,
            TraceEventKind::Rewind,
            TraceEventKind::Rewind.name(),
            0,
            0,
            || None,
        );
        self.warnings.truncate(marker.inspector().warning_count);
        self.warning_history = marker.inspector().warning_history.clone();
        self.construction_trace
            .rewind_checkpoint(marker.inspector().construction_trace);
        self.active_syntax_contexts
            .truncate(marker.inspector().syntax_context_count);
        self.active_syntax_rules
            .truncate(marker.inspector().syntax_rule_count);
        self.active_syntax_context_stack
            .truncate(marker.inspector().syntax_context_count);
        self.active_syntax_rule_stack
            .truncate(marker.inspector().syntax_rule_count);
        if let Some(recovery) = &marker.inspector().recovery
            && let Some(trial) = self.recovery_trial.as_mut()
        {
            trial.consumed_directives = recovery.consumed_recovery_directives;
            trial
                .effective_fail_token_indices
                .truncate(trial.consumed_directives);
            trial.active_directive = recovery.active_recovery_directive.clone();
            trial
                .abandoned_ranges
                .truncate(recovery.abandoned_range_count);
            trial
                .completed_boundaries
                .truncate(recovery.completed_boundary_count);
        }
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn trace_word_label(token: &Token) -> String {
    token.core_word().to_string()
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| error.token_index < tokens.len()))]
pub(crate) fn validate_prepared_token_order(
    tokens: &[Token],
) -> Result<(), PreparedTokenOrderError> {
    let mut order = TokenSourceAttributionOrder::new();
    for (token_index, token) in tokens.iter().enumerate() {
        order.observe_token(token);
        if let Some((previous_byte_end, byte_start)) = order.conflict() {
            return Err(new!(PreparedTokenOrderError {
                token_index,
                previous_byte_end,
                byte_start,
            }));
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| error.token_index < words.len()))]
pub(crate) fn validate_word_source_attribution_order(
    words: &[WordLike],
) -> Result<(), PreparedTokenOrderError> {
    let mut order = SourceAttributionOrder::new();
    for (token_index, word) in words.iter().enumerate() {
        order.observe_word(word);
        if let Some((previous_byte_end, byte_start)) = order.conflict() {
            return Err(new!(PreparedTokenOrderError {
                token_index,
                previous_byte_end,
                byte_start,
            }));
        }
    }
    Ok(())
}

/// The byte offset of each syntax location: the *full* span start of the
/// token at that location, including a leading `ba'e` and any other attached
/// words, plus one final offset at the full span end of the last token.
///
/// Every byte position derived from a location in the syntax parser uses
/// this full-token kind, so it can be compared with error and trace spans,
/// which are also built from full token spans. Core-word starts are a
/// different kind of position and must never be mixed with these (#1174).
#[requires(true)]
#[ensures(ret.len() == words.len() + 1)]
fn syntax_location_byte_offsets(words: &[Token]) -> Vec<usize> {
    let mut offsets = words
        .iter()
        .map(|word| tokens::word_byte_range(word).map_or(0, |range| range.start))
        .collect::<Vec<_>>();
    offsets.push(
        words
            .last()
            .and_then(|word| tokens::word_byte_range(word))
            .map_or(0, |range| range.end),
    );
    offsets
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn parse_generated_model_syntax_tree_with_source(
    words: &[WordLike],
    source: Option<&str>,
    options: &ParseOptions,
) -> Result<Box<generated::generated_model::TextSyntax>, SyntaxError> {
    parse_generated_model_syntax_tree_with_source_attempt(words, source, options)
        .result
        .map(|parsed| parsed.into_data().parse_tree)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn parse_generated_model_syntax_tree_with_source_attempt(
    words: &[WordLike],
    _source: Option<&str>,
    options: &ParseOptions,
) -> SyntaxParseAttempt {
    parse_generated_model_syntax_entry_attempt(SyntaxParseEntry::Text, words, options)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn parse_generated_model_syntax_entry_attempt(
    entry: SyntaxParseEntry,
    words: &[WordLike],
    options: &ParseOptions,
) -> SyntaxParseAttempt {
    let tokens = match crate::syntax_tokens(words) {
        Ok(tokens) => tokens,
        Err(error) => {
            return SyntaxParseAttempt {
                result: Err(error.into()),
                trace: None,
            };
        }
    };
    let parsed = {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "syntax.plain-parse",
        ));
        generated::generated_model::parse_entry_attempt(entry, &tokens, options)
    };
    // No completion limit is armed here. `parse_stop_exit` still owns the read so a
    // later limit cannot disagree with this discard.
    if matches!(
        parse_stop_exit(&options.cancellation, None),
        ParseStop::Cancelled
    ) {
        return SyntaxParseAttempt {
            result: Err(SyntaxError::Interrupted),
            trace: parsed.trace,
        };
    }
    let result = parsed.result.map(|parsed| {
        let mut warnings = parsed.warnings;
        add_generated_construct_warnings(
            &parsed.text,
            &tokens,
            options.dialect.features.contains(&DialectFeature::Cbm),
            &mut warnings,
        );
        new!(SyntaxParse {
            parse_tree: Box::new(parsed.text),
            warnings,
        })
    });
    SyntaxParseAttempt {
        result,
        trace: parsed.trace,
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn parse_recovered_generated_model_syntax_tree_with_source_attempt(
    words: &[WordLike],
    source: Option<&IndexedSource<'_>>,
    options: &ParseOptions,
) -> RecoveredSyntaxParseAttempt {
    let attempt = parse_generated_model_syntax_tree_with_recovery_attempt(
        SyntaxParseEntry::Text,
        words,
        source,
        options,
    );
    let result = match attempt.result.into_data() {
        data!(SyntaxRecoveryParse::Valid { parse }) => {
            let parse = parse.into_data();
            Ok(new!(RecoveredSyntaxParse {
                parse_tree: Box::new(
                    generated::generated_model::recovered::TextSyntax::from_valid(
                        *parse.parse_tree,
                    ),
                ),
                errors: Vec::new(),
                warnings: parse.warnings,
            }))
        }
        data!(SyntaxRecoveryParse::Recovered { parse }) => Ok(parse),
        data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }) => Err(error.into()),
        data!(SyntaxRecoveryParse::Interrupted) => Err(SyntaxError::Interrupted),
    };
    RecoveredSyntaxParseAttempt {
        result,
        trace: attempt.trace,
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|items| items.iter().all(|item| !item.tokens.is_empty())) || ret.is_err())]
pub(crate) fn expected_continuations(
    words: &[WordLike],
    options: &ParseOptions,
    time_limit: Option<Duration>,
) -> Result<Vec<SyntaxExpectation>, ContinuationError> {
    if time_limit.is_some_and(|duration| duration.is_zero()) {
        return Err(ContinuationError::TimedOut);
    }
    let time_limit = time_limit.map(ContinuationTimeLimit::new);
    match parse_stop_entry(&options.cancellation, time_limit) {
        ParseStop::TimeLimit => return Err(ContinuationError::TimedOut),
        ParseStop::Cancelled => return Err(ContinuationError::Interrupted),
        ParseStop::Continue => {}
    }
    validate_word_source_attribution_order(words)
        .map_err(ContinuationError::InvalidPreparedTokenOrder)?;
    let (tokens, cut) = prepare_continuation_tokens(words);

    let tracked_attempt = {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "syntax.continuations",
        ));
        generated::generated_model::parse_text_detailed_tracked_attempt_for_expected_continuations(
            &tokens, options, cut, time_limit,
        )
    };
    let data!(GeneratedParsedTextDetailedAttempt {
        result,
        trace,
        mut continuation_expectations,
    }) = tracked_attempt.into_data();
    match parse_stop_exit(&options.cancellation, time_limit) {
        ParseStop::TimeLimit => return Err(ContinuationError::TimedOut),
        ParseStop::Cancelled => return Err(ContinuationError::Interrupted),
        ParseStop::Continue => {}
    }
    let failure = match result {
        Ok(_) => unreachable!("the completion sentinel cannot satisfy the root EOF parser"),
        Err(failure) => failure,
    };
    if cut.contains(failure.reported_location) {
        continuation_expectations.extend(syntax_error_expectations(&failure.public_error));
        return Ok(continuation_expectations);
    }
    let recovered = recover_after_strict_failure(
        SyntaxParseEntry::Text,
        tokens,
        None,
        options,
        failure,
        trace,
        Some(cut),
        time_limit,
    );
    match recovered.into_data() {
        data!(RecoveryParseOutcome::Interrupted { .. }) => Err(ContinuationError::Interrupted),
        data!(RecoveryParseOutcome::Recovered {
            continuation_expectations,
            continuation_cut_reached,
            continuation_time_limit_exhausted,
            ..
        }) => {
            if continuation_time_limit_exhausted {
                Err(ContinuationError::TimedOut)
            } else if !continuation_cut_reached {
                Err(ContinuationError::RecoveryLimit)
            } else {
                Ok(continuation_expectations)
            }
        }
    }
}

#[requires(true)]
#[expensive_requires(validate_word_source_attribution_order(words).is_ok())]
#[ensures(ret.1.eof() == TokenLocation::eof(ret.0.len()))]
#[ensures(ret.0[ret.1.sentinel().as_index()].cmavo() == Some(Cmavo::Faho))]
#[expensive_ensures(validate_prepared_token_order(&ret.0).is_ok())]
fn prepare_continuation_tokens(words: &[WordLike]) -> (Vec<Token>, CompletionCut) {
    let cut_byte = words
        .last()
        .and_then(WordLike::byte_range)
        .map_or(0, |range| range.end);
    let mut bare_tokens = words.iter().cloned().map(Token::bare).collect::<Vec<_>>();
    bare_tokens.push(expected_continuation_sentinel(cut_byte));
    // The sentinel stands for the word that would follow this prefix, so it
    // must participate in the same modifier preparation as a real word.
    // In particular, trailing BAhE decorates the sentinel without changing
    // which grammar terminals are tested at the cut.
    let mut tokens = prepare_syntax_tokens(bare_tokens);
    let cut = CompletionCut::new(tokens.len());
    // BAhE has now been consumed as the sentinel's prefix. Its source span
    // must not widen the synthetic zero-width parser token back over the
    // modifier, and CLL 19.11 guarantees that BAhE does not change its target
    // word's grammar, so the parser-facing sentinel can remain bare.
    tokens[cut.sentinel().as_index()] =
        Token::bare(tokens[cut.sentinel().as_index()].core_word().clone());
    (tokens, cut)
}

#[requires(true)]
#[ensures(ret.core_word().byte_range().is_some_and(|range| range.start == byte_offset && range.end == byte_offset))]
fn expected_continuation_sentinel(byte_offset: usize) -> Token {
    let span = SourceSpan::new(None, byte_offset, byte_offset, 0, 1)
        .expect("the completion sentinel has ordered byte and character spans");
    let phonemes = Phonemes::from_canonical(Cmavo::Faho.canonical_text().to_owned())
        .expect("the canonical FAhO spelling is valid phoneme text");
    Token::bare(WordLike::bare(Word::from_kind(
        WordKind::Cmavo,
        phonemes,
        span,
    )))
}

#[requires(true)]
#[ensures(ret.iter().all(|expectation| !expectation.tokens.is_empty()))]
fn syntax_error_expectations(error: &SyntaxError) -> Vec<SyntaxExpectation> {
    match error {
        SyntaxError::Parse { expectations, .. } => expectations.clone(),
        SyntaxError::InvalidPreparedTokenOrder(_)
        | SyntaxError::NotImplemented
        | SyntaxError::Interrupted => Vec::new(),
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn parse_generated_model_syntax_tree_with_recovery_attempt(
    entry: SyntaxParseEntry,
    words: &[WordLike],
    source: Option<&IndexedSource<'_>>,
    options: &ParseOptions,
) -> SyntaxRecoveryParseAttempt {
    #[cfg(any(test, feature = "parser_work_counters"))]
    update_recovery_work(|work| work.source_calls += 1);
    let tokens = match crate::syntax_tokens(words) {
        Ok(tokens) => tokens,
        Err(error) => return invalid_prepared_token_order_attempt(error),
    };
    parse_generated_model_syntax_entry_tokens_with_recovery_attempt(entry, tokens, source, options)
}

#[requires(true)]
#[ensures(matches!(ret.result.as_data(), data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { .. })))]
fn invalid_prepared_token_order_attempt(
    error: PreparedTokenOrderError,
) -> SyntaxRecoveryParseAttempt {
    SyntaxRecoveryParseAttempt {
        result: new!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }),
        trace: None,
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn parse_generated_model_syntax_tokens_with_recovery_attempt(
    tokens: Vec<Token>,
    source: Option<&IndexedSource<'_>>,
    options: &ParseOptions,
) -> SyntaxRecoveryParseAttempt {
    #[cfg(any(test, feature = "parser_work_counters"))]
    update_recovery_work(|work| work.prepared_token_calls += 1);
    if let Err(error) = validate_prepared_token_order(&tokens) {
        return invalid_prepared_token_order_attempt(error);
    }
    parse_generated_model_syntax_entry_tokens_with_recovery_attempt(
        SyntaxParseEntry::Text,
        tokens,
        source,
        options,
    )
}

#[requires(true)]
#[expensive_requires(validate_prepared_token_order(&tokens).is_ok())]
#[ensures(true)]
fn parse_generated_model_syntax_entry_tokens_with_recovery_attempt(
    entry: SyntaxParseEntry,
    tokens: Vec<Token>,
    source: Option<&IndexedSource<'_>>,
    options: &ParseOptions,
) -> SyntaxRecoveryParseAttempt {
    record_captured_prepared_tokens(&tokens);
    let strict_attempt = {
        let _stage =
            jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new("syntax.parse"));
        if options.trace.includes(TracePhase::Syntax) {
            let attempt = generated::generated_model::parse_entry_attempt(entry, &tokens, options);
            generated::generated_model::GeneratedParsedTextRecognitionAttempt {
                result: attempt.result.map_err(|_| ()),
                trace: attempt.trace,
            }
        } else {
            generated::generated_model::parse_entry_recognition_attempt(entry, &tokens, options)
        }
    };
    if matches!(
        parse_stop_exit(&options.cancellation, None),
        ParseStop::Cancelled
    ) {
        // No retry ran, so interruption keeps the strict attempt report.
        return SyntaxRecoveryParseAttempt {
            result: new!(SyntaxRecoveryParse::Interrupted),
            trace: strict_attempt.trace,
        };
    }
    if let Ok(parsed) = strict_attempt.result {
        // Strict success wins because recovery is unnecessary.
        return valid_syntax_recovery_attempt(parsed, &tokens, options, strict_attempt.trace);
    }

    // The checkpoint-producing retry replaces the failed strict report.
    let tracked_attempt = {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "syntax.tracked-parse",
        ));
        generated::generated_model::parse_entry_detailed_tracked_attempt(entry, &tokens, options)
    };
    let data!(GeneratedParsedTextDetailedAttempt {
        result,
        trace,
        continuation_expectations: _,
    }) = tracked_attempt.into_data();
    if matches!(
        parse_stop_exit(&options.cancellation, None),
        ParseStop::Cancelled
    ) {
        // The tracked retry now owns the report, even when it stops.
        return SyntaxRecoveryParseAttempt {
            result: new!(SyntaxRecoveryParse::Interrupted),
            trace,
        };
    }
    let failure = match result {
        Ok(parsed) => {
            return valid_syntax_recovery_attempt(parsed, &tokens, options, trace);
        }
        Err(failure) => failure,
    };

    let recovered =
        recover_after_strict_failure(entry, tokens, source, options, failure, trace, None, None);
    match recovered.into_data() {
        data!(RecoveryParseOutcome::Interrupted { trace }) => SyntaxRecoveryParseAttempt {
            result: new!(SyntaxRecoveryParse::Interrupted),
            trace,
        },
        data!(RecoveryParseOutcome::Recovered { parse, trace, .. }) => SyntaxRecoveryParseAttempt {
            result: new!(SyntaxRecoveryParse::Recovered { parse }),
            trace,
        },
    }
}

#[requires(true)]
#[ensures(matches!(ret.result.as_data(), SyntaxRecoveryParseData::Valid { .. }))]
fn valid_syntax_recovery_attempt(
    parsed: generated::generated_model::GeneratedParsedText,
    tokens: &[Token],
    options: &ParseOptions,
    trace: Option<TraceReport>,
) -> SyntaxRecoveryParseAttempt {
    record_captured_construction_trace(AcceptedParserConstructionTrace::default());
    let mut warnings = parsed.warnings;
    add_generated_construct_warnings(
        &parsed.text,
        tokens,
        options.dialect.features.contains(&DialectFeature::Cbm),
        &mut warnings,
    );
    SyntaxRecoveryParseAttempt {
        result: new!(SyntaxRecoveryParse::Valid {
            parse: new!(SyntaxParse {
                parse_tree: Box::new(parsed.text),
                warnings,
            }),
        }),
        trace,
    }
}

#[requires(continuation_cut.is_none_or(|cut| cut.eof() == TokenLocation::eof(tokens.len())))]
// The variant invariant already holds for every value this function returns.
#[ensures(true)]
fn recover_after_strict_failure(
    entry: SyntaxParseEntry,
    tokens: Vec<Token>,
    source: Option<&IndexedSource<'_>>,
    options: &ParseOptions,
    failure: generated::generated_model::GeneratedParseFailure,
    mut trace: Option<TraceReport>,
    continuation_cut: Option<CompletionCut>,
    continuation_time_limit: Option<ContinuationTimeLimit>,
) -> RecoveryParseOutcome {
    let global_hard_cap = options.recovery_error_policy.global_hard_cap().get();
    let per_statement_cap = options.recovery_error_policy.per_statement().get();
    let parser_tokens = tokens::spanned_tokens(&tokens);
    let recovery_token_scan = RecoveryTokenScan::new(&tokens);
    // Recovery selection depends only on parse results. Keep its memo session
    // free of completion-specific observation state so recovery-insensitive
    // entries can be shared across every trial. Once one directive chain
    // reaches the requested cut, replay only that chain in a fresh session to
    // capture its expectations in isolation.
    let mut recovery_session =
        generated::generated_model::GeneratedRecoveryParseSession::new_with_continuation_time_limit(
            entry,
            continuation_time_limit,
        );
    let run = new!(RecoveryRun {
        entry,
        tokens: &tokens,
        parser_tokens: &parser_tokens,
        source,
        options,
        continuation_cut,
        continuation_time_limit,
    });
    let mut errors = vec![failure.public_error.clone()];
    let mut committed = Vec::new();
    let mut current = RecoveryFailureSearch::new(failure, 0);
    let mut directives = Vec::new();
    let mut continuation_expectations = Vec::new();
    let mut continuation_cut_reached = false;
    let mut continuation_time_limit_exhausted = false;
    let mut cancelled = false;
    let mut errors_in_statement = 1usize;
    let reachability_filter_enabled =
        recovery_reachability_filter_enabled(options, continuation_time_limit);
    let exact_trial_detail = options.trace.includes(TracePhase::Syntax)
        || continuation_cut.is_some()
        || continuation_time_limit.is_some();

    let recovery_stage =
        jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new("syntax.recovery"));
    'recovery_errors: while errors.len() < global_hard_cap {
        if observe_parse_stop(
            &options.cancellation,
            continuation_time_limit,
            &mut continuation_time_limit_exhausted,
            &mut cancelled,
        ) {
            break;
        }
        let mut candidates = select_recovery_directives(
            &tokens,
            &recovery_token_scan,
            &current.failure,
            options,
            errors.len() - 1,
        );
        let local_cap_exhausted = errors_in_statement >= per_statement_cap;
        if local_cap_exhausted {
            let local_candidates = candidates
                .iter()
                .filter(|directive| directive.kind == RecoveryDirectiveKind::Local)
                .count();
            record_recovery_reachability_telemetry(
                RecoveryDirectiveKind::Local,
                RecoveryReachabilityTelemetryEvent::CapRetainedAway,
                local_candidates,
            );
            candidates.retain(|directive| directive.kind == RecoveryDirectiveKind::BoundaryResync);
        }
        // The final selector is the last source of candidates before the
        // parse degrades. It is consulted here when the first phase offers
        // nothing, and after the first-phase trials when all of them fail
        // (see the end of `'recovery_rounds`). An exhausted local cap
        // withholds it in both cases: its claims are local, not boundary
        // resyncs.
        let mut final_selector_pending = !candidates.is_empty() && !local_cap_exhausted;
        let mut candidates: Rc<[RecoveryDirective]> =
            if candidates.is_empty() && !local_cap_exhausted {
                current.final_directives(&tokens)
            } else {
                Rc::from(candidates)
            };
        if candidates.is_empty() {
            break;
        }

        let mut accepted_progress = None;
        let mut exact_position_success = None;
        'recovery_rounds: loop {
            'recovery_phases: for natural_stop_enabled in [false, true] {
                let trial_limit = if natural_stop_enabled {
                    MAX_NATURAL_STOP_DIRECTIVE_TRIALS_PER_ERROR
                } else {
                    LEGACY_RECOVERY_DIRECTIVE_TRIALS_PER_ERROR
                };
                let mut trial_count = 0usize;
                for directive in candidates.iter().cloned() {
                    if directives.iter().any(|existing| {
                        same_recovery_site(existing, &directive)
                            || same_boundary_resync_group(existing, &directive)
                    }) {
                        continue;
                    }
                    if trial_count >= trial_limit {
                        break;
                    }
                    trial_count += 1;
                    if observe_parse_stop(
                        &options.cancellation,
                        continuation_time_limit,
                        &mut continuation_time_limit_exhausted,
                        &mut cancelled,
                    ) {
                        break 'recovery_errors;
                    }
                    let directive = if natural_stop_enabled {
                        directive.with_natural_stop_enabled()
                    } else {
                        directive
                    };
                    let mut trial_directives = directives.clone();
                    trial_directives.push(directive.clone());

                    if !natural_stop_enabled {
                        record_recovery_reachability_telemetry(
                            directive.kind,
                            RecoveryReachabilityTelemetryEvent::ExactConsidered,
                            1,
                        );
                    }
                    let paired_rejected_exact =
                        natural_stop_enabled && current.exact_verdict(&directive).is_some();
                    if !natural_stop_enabled
                        && reachability_filter_enabled
                        && !exact_trial_reachable(&current.failure, &directive)
                    {
                        record_recovery_reachability_telemetry(
                            directive.kind,
                            RecoveryReachabilityTelemetryEvent::ExactSkipped,
                            1,
                        );
                        #[cfg(feature = "expensive_contracts")]
                        {
                            let verification = run_recovery_trial(
                                &tokens,
                                &parser_tokens,
                                source,
                                options,
                                &trial_directives,
                                &directive,
                                &mut recovery_session,
                                errors.len(),
                                global_hard_cap,
                                current.failure.reported_location,
                                exact_trial_detail,
                            );
                            if matches!(verification, RecoveryTrialClassification::Rejected { .. })
                            {
                                record_recovery_reachability_telemetry(
                                    directive.kind,
                                    RecoveryReachabilityTelemetryEvent::SkipVerifiedRejected,
                                    1,
                                );
                            } else {
                                record_recovery_reachability_telemetry(
                                    directive.kind,
                                    RecoveryReachabilityTelemetryEvent::SkipFalsePositive,
                                    1,
                                );
                                let related_checkpoints = current
                                    .failure
                                    .checkpoints
                                    .iter()
                                    .filter(|checkpoint| {
                                        checkpoint.instance.rule == directive.instance.rule
                                    })
                                    .collect::<Vec<_>>();
                                panic!(
                                    "exact-site reachability skipped a trial accepted by the #533 classifier: {directive:?}; same-rule checkpoints from the pruned index: {related_checkpoints:?}"
                                );
                            }
                        }
                        current.record_exact_verdict(&directive, ExactTrialVerdict::Unreachable);
                        continue;
                    }
                    if !natural_stop_enabled {
                        record_recovery_reachability_telemetry(
                            directive.kind,
                            RecoveryReachabilityTelemetryEvent::ExactRun,
                            1,
                        );
                    }
                    let classification = run_recovery_trial(
                        &tokens,
                        &parser_tokens,
                        source,
                        options,
                        &trial_directives,
                        &directive,
                        &mut recovery_session,
                        errors.len(),
                        global_hard_cap,
                        current.failure.reported_location,
                        exact_trial_detail,
                    );
                    #[cfg(test)]
                    recovery_history_tests::record_classification(&classification);
                    #[cfg(test)]
                    if std::env::var_os("JBOTCI_DEBUG_RECOVERY").is_some() {
                        let outcome = match &classification {
                            RecoveryTrialClassification::AcceptedSuccess { .. } => "success",
                            RecoveryTrialClassification::AcceptedProgress { .. } => "progress",
                            RecoveryTrialClassification::Rejected { .. } => "rejected",
                        };
                        eprintln!("trial {outcome}: {directive:?}");
                    }
                    if observe_parse_stop(
                        &options.cancellation,
                        continuation_time_limit,
                        &mut continuation_time_limit_exhausted,
                        &mut cancelled,
                    ) {
                        break 'recovery_errors;
                    }
                    match classification {
                        RecoveryTrialClassification::AcceptedSuccess {
                            trial,
                            fired_left_of_declared_failure,
                        } => {
                            if natural_stop_enabled {
                                if paired_rejected_exact {
                                    record_recovery_reachability_telemetry(
                                        directive.kind,
                                        RecoveryReachabilityTelemetryEvent::NaturalWins,
                                        1,
                                    );
                                }
                            } else {
                                record_recovery_reachability_telemetry(
                                    directive.kind,
                                    RecoveryReachabilityTelemetryEvent::ExactWins,
                                    1,
                                );
                            }
                            if !natural_stop_enabled || fired_left_of_declared_failure {
                                #[cfg(test)]
                                recovery_history_tests::record_chosen_current_success();
                                if let Some(outcome) = finish_recovered_success(
                                    &run,
                                    &committed,
                                    &current,
                                    &errors,
                                    trial,
                                    &mut recovery_session,
                                ) {
                                    return outcome;
                                }
                                let _ = observe_parse_stop(
                                    &options.cancellation,
                                    continuation_time_limit,
                                    &mut continuation_time_limit_exhausted,
                                    &mut cancelled,
                                );
                                break 'recovery_errors;
                            }
                            // Keep the report with its saved success, even while later trials run.
                            if exact_position_success.is_none() {
                                #[cfg(test)]
                                recovery_history_tests::record_saved_success();
                                exact_position_success = Some(trial);
                            }
                        }
                        RecoveryTrialClassification::AcceptedProgress { trial } => {
                            if natural_stop_enabled {
                                if paired_rejected_exact {
                                    record_recovery_reachability_telemetry(
                                        directive.kind,
                                        RecoveryReachabilityTelemetryEvent::NaturalWins,
                                        1,
                                    );
                                }
                            } else {
                                record_recovery_reachability_telemetry(
                                    directive.kind,
                                    RecoveryReachabilityTelemetryEvent::ExactWins,
                                    1,
                                );
                            }
                            if accepted_progress.is_none() {
                                accepted_progress = Some(trial);
                            }
                            if !natural_stop_enabled {
                                break 'recovery_phases;
                            }
                        }
                        RecoveryTrialClassification::Rejected {
                            trace: attempt_trace,
                        } => {
                            if natural_stop_enabled {
                                if paired_rejected_exact {
                                    record_recovery_reachability_telemetry(
                                        directive.kind,
                                        RecoveryReachabilityTelemetryEvent::BothFail,
                                        1,
                                    );
                                }
                            } else {
                                record_recovery_reachability_telemetry(
                                    directive.kind,
                                    RecoveryReachabilityTelemetryEvent::ExactRunRejected,
                                    1,
                                );
                                current
                                    .record_exact_verdict(&directive, ExactTrialVerdict::Rejected);
                            }
                            // A rejected trial for this error replaces the report held so far.
                            trace = attempt_trace;
                        }
                    }
                }
            }
            if accepted_progress.is_some()
                || exact_position_success.is_some()
                || !final_selector_pending
            {
                break 'recovery_rounds;
            }
            // No first-phase trial yielded progress or a usable success.
            // Consult the final candidates exactly as an empty first-phase
            // list does: whether the first phase had candidates that all
            // failed, or had none at all, is not a difference the recovery
            // outcome may depend on.
            final_selector_pending = false;
            candidates = current.final_directives(&tokens);
        }

        // The wider phase preserves natural-stop recoveries as its first
        // priority. If none fires left of the declared failure, a late
        // exact-site success is still a complete recovery, including at the
        // first error, and is preferable to degrading the entire parse.
        //
        // Degraded text is the last resort: past this point the driver stops
        // only after the final selector has been consulted for the current
        // error (or withheld by an exhausted local cap), whether the
        // first-phase list was empty or every trial from it failed.
        if let Some(success) = exact_position_success {
            #[cfg(test)]
            recovery_history_tests::record_chosen_saved_success();
            // The saved success wins, so its report replaces later rejected reports.
            if let Some(outcome) = finish_recovered_success(
                &run,
                &committed,
                &current,
                &errors,
                success,
                &mut recovery_session,
            ) {
                return outcome;
            }
            let _ = observe_parse_stop(
                &options.cancellation,
                continuation_time_limit,
                &mut continuation_time_limit_exhausted,
                &mut cancelled,
            );
            break 'recovery_errors;
        }

        let Some(progress) = accepted_progress else {
            break;
        };
        let data!(RecoveryProgressTrial {
            directives: trial_directives,
            failure: next_failure,
            trace: progress_trace,
            effective_fail_token_indices,
            completed_recovery_boundaries,
        }) = progress.into_data();
        let trial_reached_continuation_cut =
            continuation_cut.is_some_and(|cut| cut.contains(next_failure.reported_location));
        if let Some(cut) = continuation_cut.filter(|_| trial_reached_continuation_cut) {
            let replayed_expectations = replay_winning_continuation_expectations(
                entry,
                &tokens,
                &parser_tokens,
                source,
                options,
                &trial_directives,
                0,
                &effective_fail_token_indices,
                &next_failure,
                cut,
                continuation_time_limit,
            );
            continuation_expectations = replayed_expectations
                .unwrap_or_else(|| syntax_error_expectations(&next_failure.public_error));
            if observe_parse_stop(
                &options.cancellation,
                continuation_time_limit,
                &mut continuation_time_limit_exhausted,
                &mut cancelled,
            ) {
                break 'recovery_errors;
            }
        }
        directives = trial_directives;
        errors.push(next_failure.public_error.clone());
        let previous_failure_token_index = current.failure.reported_location;
        let crossed_completed_boundary = completed_recovery_boundaries
            .iter()
            .any(|boundary| boundary.start >= previous_failure_token_index);
        if crossed_completed_boundary
            || directives
                .last()
                .is_some_and(|directive| directive.kind == RecoveryDirectiveKind::BoundaryResync)
        {
            errors_in_statement = 1;
        } else {
            errors_in_statement = errors_in_statement
                .checked_add(1)
                .expect("the per-statement recovery error count does not overflow");
        }
        let next = RecoveryFailureSearch::new(next_failure, errors.len() - 1);
        committed.push(std::mem::replace(&mut current, next).commit());
        // This trial supplies the report when recovery moves to the next error.
        trace = progress_trace;
        if trial_reached_continuation_cut {
            continuation_cut_reached = true;
            break;
        }
    }

    if !continuation_time_limit_exhausted
        && !continuation_cut_reached
        && !directives.is_empty()
        && errors_in_statement < per_statement_cap
    {
        if let Some(recovered) = try_final_recovery_from_current_failure(
            &run,
            &committed,
            &current,
            &directives,
            &errors,
            &mut recovery_session,
        ) {
            return recovered;
        }
        drop(recovery_stage);
        let _ = observe_parse_stop_exit(
            &options.cancellation,
            continuation_time_limit,
            &mut continuation_time_limit_exhausted,
            &mut cancelled,
        );
    } else {
        drop(recovery_stage);
    }

    // One more shared check. A flag set after the last trial must not become a
    // degraded syntax error. A completion timeout still keeps today's tree,
    // which the completion caller discards.
    match parse_stop_exit(&options.cancellation, continuation_time_limit) {
        ParseStop::TimeLimit => continuation_time_limit_exhausted = true,
        ParseStop::Cancelled => cancelled = true,
        ParseStop::Continue => {}
    }
    // Recovery interruption returns the report held before the interrupted trial.
    if cancelled && !continuation_time_limit_exhausted {
        return new!(RecoveryParseOutcome::Interrupted { trace });
    }

    recovery_session.clear_memo();
    // The last pass can replace the report only by returning a successful parse.
    let parse_tree = degraded_recovered_text(&tokens, source, &errors);
    if !continuation_time_limit_exhausted
        && continuation_time_limit.is_none()
        && continuation_cut.is_some()
        && continuation_expectations.is_empty()
    {
        continuation_expectations = errors
            .last()
            .map_or_else(Vec::new, syntax_error_expectations);
    }
    new!(RecoveryParseOutcome::Recovered {
        parse: new!(RecoveredSyntaxParse {
            parse_tree: Box::new(parse_tree),
            errors,
            warnings: Vec::new(),
        }),
        trace,
        continuation_expectations,
        continuation_cut_reached,
        continuation_time_limit_exhausted,
    })
}

#[requires(!errors.is_empty())]
#[ensures(matches!(ret.as_data(), data!(RecoveryParseOutcome::Recovered { continuation_cut_reached: cut, .. }) if *cut == continuation_cut_reached))]
fn recovered_success(
    parsed: generated::generated_model::GeneratedRecoveredParsedText,
    errors: &[SyntaxError],
    trace: Option<TraceReport>,
    continuation_expectations: Vec<SyntaxExpectation>,
    continuation_cut_reached: bool,
) -> RecoveryParseOutcome {
    record_captured_construction_trace(parsed.accepted_construction_trace);
    new!(RecoveryParseOutcome::Recovered {
        parse: new!(RecoveredSyntaxParse {
            parse_tree: Box::new(parsed.text.into_owned()),
            errors: errors.to_vec(),
            warnings: parsed.warnings,
        }),
        trace,
        continuation_expectations,
        continuation_cut_reached,
        continuation_time_limit_exhausted: false,
    })
}

#[requires(!directives.is_empty())]
#[requires(expected_effective_fail_token_indices.len() + expected_unconsumed_directives == directives.len())]
#[requires(continuation_cut.eof() == TokenLocation::eof(tokens.len()))]
#[ensures(ret.as_ref().is_none_or(|expectations| expectations.iter().all(|expectation| !expectation.tokens.is_empty())))]
fn replay_winning_continuation_expectations<'tokens>(
    entry: SyntaxParseEntry,
    tokens: &[Token],
    parser_tokens: &'tokens [SpannedToken],
    source: Option<&IndexedSource<'_>>,
    options: &ParseOptions,
    directives: &[RecoveryDirective],
    expected_unconsumed_directives: usize,
    expected_effective_fail_token_indices: &[TokenLocation],
    expected_failure: &generated::generated_model::GeneratedParseFailure,
    continuation_cut: CompletionCut,
    continuation_time_limit: Option<ContinuationTimeLimit>,
) -> Option<Vec<SyntaxExpectation>> {
    let attempt = replay_winning_continuation_attempt(
        entry,
        tokens,
        parser_tokens,
        source,
        options,
        directives,
        continuation_cut,
        continuation_time_limit,
    );
    let data!(GeneratedRecoveredParsedTextAttempt {
        result,
        mut continuation_expectations,
        unconsumed_directives,
        recovery_directives,
        effective_fail_token_indices,
        ..
    }) = attempt.into_data();
    let replay_matches = result.as_ref().is_err_and(|failure| {
        continuation_replay_failure_matches(failure, expected_failure, continuation_cut)
            && unconsumed_directives == expected_unconsumed_directives
            && recovery_directives == directives
            && effective_fail_token_indices == expected_effective_fail_token_indices
    });
    if !replay_matches {
        return None;
    }
    let Err(failure) = result else {
        unreachable!("matching continuation replay is a failure");
    };
    continuation_expectations.extend(syntax_error_expectations(&failure.public_error));
    Some(continuation_expectations)
}

#[requires(true)]
#[ensures(ret -> continuation_cut.contains(actual.reported_location))]
fn continuation_replay_failure_matches(
    actual: &generated::generated_model::GeneratedParseFailure,
    expected: &generated::generated_model::GeneratedParseFailure,
    continuation_cut: CompletionCut,
) -> bool {
    actual.reported_location == expected.reported_location
        && actual.recovery_location == expected.recovery_location
        && actual.public_error == expected.public_error
        && continuation_cut.contains(actual.reported_location)
}

#[requires(!directives.is_empty())]
#[requires(expected_effective_fail_token_indices.len() + expected_unconsumed_directives == directives.len())]
#[requires(continuation_cut.eof() == TokenLocation::eof(tokens.len()))]
#[ensures(ret.as_ref().is_none_or(|expectations| expectations.iter().all(|expectation| !expectation.tokens.is_empty())))]
fn replay_winning_continuation_success_expectations<'tokens>(
    entry: SyntaxParseEntry,
    tokens: &[Token],
    parser_tokens: &'tokens [SpannedToken],
    source: Option<&IndexedSource<'_>>,
    options: &ParseOptions,
    directives: &[RecoveryDirective],
    expected_unconsumed_directives: usize,
    expected_effective_fail_token_indices: &[TokenLocation],
    continuation_cut: CompletionCut,
    continuation_time_limit: Option<ContinuationTimeLimit>,
) -> Option<Vec<SyntaxExpectation>> {
    let attempt = replay_winning_continuation_attempt(
        entry,
        tokens,
        parser_tokens,
        source,
        options,
        directives,
        continuation_cut,
        continuation_time_limit,
    );
    let data!(GeneratedRecoveredParsedTextAttempt {
        result,
        continuation_expectations,
        unconsumed_directives,
        recovery_directives,
        effective_fail_token_indices,
        ..
    }) = attempt.into_data();
    (result.is_ok()
        && unconsumed_directives == expected_unconsumed_directives
        && recovery_directives == directives
        && effective_fail_token_indices == expected_effective_fail_token_indices)
        .then_some(continuation_expectations)
}

#[requires(!directives.is_empty())]
#[requires(continuation_cut.eof() == TokenLocation::eof(tokens.len()))]
#[ensures(ret.recovery_directives == directives)]
fn replay_winning_continuation_attempt<'tokens>(
    entry: SyntaxParseEntry,
    tokens: &[Token],
    parser_tokens: &'tokens [SpannedToken],
    source: Option<&IndexedSource<'_>>,
    options: &ParseOptions,
    directives: &[RecoveryDirective],
    continuation_cut: CompletionCut,
    continuation_time_limit: Option<ContinuationTimeLimit>,
) -> generated::generated_model::GeneratedRecoveredParsedTextAttempt {
    let mut recovery_session =
        generated::generated_model::GeneratedRecoveryParseSession::new_for_expected_continuations(
            entry,
            continuation_cut,
            continuation_time_limit,
        );
    generated::generated_model::parse_recovered_text_attempt_with_session(
        tokens,
        parser_tokens,
        source,
        options,
        directives,
        &mut recovery_session,
    )
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[invariant(true)]
#[derive(Debug, Default)]
struct RecoveryWorkState {
    work: crate::RecoveryWork,
    trial_depth: usize,
    catch_up_depth: usize,
    grammar_keys: HashSet<(RuleInstance, usize)>,
    grammar_keys_per_position: FxHashMap<(TokenLocation, usize), usize>,
}

#[cfg(any(test, feature = "parser_work_counters"))]
thread_local! {
    static RECOVERY_WORK: RefCell<Option<RecoveryWorkState>> = const { RefCell::new(None) };
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn update_recovery_work(update: impl FnOnce(&mut crate::RecoveryWork)) {
    RECOVERY_WORK.with_borrow_mut(|state| {
        if let Some(state) = state {
            update(&mut state.work);
        }
    });
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn update_trial_recovery_work(update: impl FnOnce(&mut crate::RecoveryWork)) {
    RECOVERY_WORK.with_borrow_mut(|state| {
        if let Some(state) = state.as_mut().filter(|state| state.trial_depth > 0) {
            update(&mut state.work);
        }
    });
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn update_catch_up_recovery_work(update: impl FnOnce(&mut crate::RecoveryWork)) {
    RECOVERY_WORK.with_borrow_mut(|state| {
        if let Some(state) = state.as_mut().filter(|state| state.catch_up_depth > 0) {
            update(&mut state.work);
        }
    });
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[invariant(true)]
struct RecoveryTrialMeasurementScope;

#[cfg(any(test, feature = "parser_work_counters"))]
impl RecoveryTrialMeasurementScope {
    #[requires(true)]
    #[ensures(true)]
    fn new() -> Self {
        RECOVERY_WORK.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.trial_depth += 1;
            }
        });
        Self
    }
}

#[cfg(any(test, feature = "parser_work_counters"))]
impl Drop for RecoveryTrialMeasurementScope {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        RECOVERY_WORK.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.trial_depth -= 1;
            }
        });
    }
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[invariant(true)]
struct RecoveryCatchUpMeasurementScope;

#[cfg(any(test, feature = "parser_work_counters"))]
impl RecoveryCatchUpMeasurementScope {
    #[requires(true)]
    #[ensures(true)]
    fn new() -> Self {
        RECOVERY_WORK.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.catch_up_depth += 1;
            }
        });
        Self
    }
}

#[cfg(any(test, feature = "parser_work_counters"))]
impl Drop for RecoveryCatchUpMeasurementScope {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        RECOVERY_WORK.with_borrow_mut(|state| {
            if let Some(state) = state {
                state.catch_up_depth -= 1;
            }
        });
    }
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_grammar_key(instance: RuleInstance, recovery_index: usize) {
    RECOVERY_WORK.with_borrow_mut(|state| {
        if let Some(state) = state {
            if state.grammar_keys.insert((instance, recovery_index)) {
                state.work.distinct_grammar_keys += 1;
                let count = state
                    .grammar_keys_per_position
                    .entry((instance.start, recovery_index))
                    .or_default();
                *count += 1;
                state.work.maximum_grammar_keys_per_position = state
                    .work
                    .maximum_grammar_keys_per_position
                    .max(*count as u64);
            }
        }
    });
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_candidate_insertion(live: usize) {
    update_recovery_work(|work| {
        work.candidate_insertions += 1;
        work.maximum_live_candidates = work.maximum_live_candidates.max(live as u64);
    });
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_observation_edges(nodes: usize, edges: usize) {
    update_recovery_work(|work| {
        work.observation_nodes += nodes as u64;
        work.observation_edges += edges as u64;
    });
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_observation_replay_visit() {
    update_recovery_work(|work| work.observation_replay_visits += 1);
    update_catch_up_recovery_work(|work| work.catch_up_observation_replay_visits += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_rank_label() {
    update_recovery_work(|work| work.rank_labels += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_rank_path_step() {
    update_recovery_work(|work| work.rank_path_steps += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_rank_node_painted() {
    update_recovery_work(|work| work.rank_nodes_painted += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_rank_jump_step() {
    update_recovery_work(|work| work.rank_jump_steps += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_rank_short_label() {
    update_recovery_work(|work| work.rank_short_labels += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn note_recovery_materialization(groups: usize, contexts: usize) {
    update_recovery_work(|work| {
        work.group_elements_materialized += groups as u64;
        work.context_frames_materialized += contexts as u64;
    });
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn note_trial_context_frame_comparison() {
    update_trial_recovery_work(|work| work.trial_context_frames_compared += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
pub(super) fn note_trial_payload_group_clone() {
    update_trial_recovery_work(|work| work.trial_payload_group_elements_cloned += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_checkpoint_copy() {
    update_recovery_work(|work| work.checkpoint_elements_copied += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_checkpoint_deferred_root() {
    update_recovery_work(|work| work.checkpoint_deferred_roots += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_checkpoint_node_visit() {
    update_recovery_work(|work| work.checkpoint_nodes_visited += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_checkpoint_record_selected() {
    update_recovery_work(|work| work.checkpoint_records_selected += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_warning_copies(warnings: usize) {
    update_recovery_work(|work| work.warnings_copied += warnings as u64);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_warning_anchor_candidates(candidates: usize) {
    update_recovery_work(|work| work.warning_anchor_candidates += candidates as u64);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_warning_duplicate_probe() {
    update_recovery_work(|work| work.warning_duplicate_probes += 1);
}

/// Counts each token that a first-token search in the warning code receives. A search
/// that stops at its first token adds exactly one for each search that finds a token.
#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
fn note_recovery_warning_first_token_atom_visit() {
    update_recovery_work(|work| work.warning_first_token_atom_visits += 1);
}

#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(true)]
pub fn with_recovery_work<R>(run: impl FnOnce() -> R) -> crate::RecoveryWorkRun<R> {
    let previous =
        RECOVERY_WORK.with_borrow_mut(|state| state.replace(RecoveryWorkState::default()));
    let result = run();
    let measured = RECOVERY_WORK.with_borrow_mut(|state| std::mem::replace(state, previous));
    let work = measured
        .map(|state| state.work)
        .expect("recovery work scope is active");
    crate::RecoveryWorkRun { result, work }
}

#[cfg(any(test, feature = "parser_work_counters"))]
thread_local! {
    static RECOVERY_TRIALS: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("recovery trial") };
    static RECOVERY_MEMO_STORES: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("recovery memo store") };
    static SYNTAX_MEMO_STORES: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("syntax memo store") };
}

/// Record one recovery trial.
#[inline(always)]
#[requires(true)]
#[ensures(true)]
fn note_recovery_trial() {
    #[cfg(any(test, feature = "parser_work_counters"))]
    {
        RECOVERY_TRIALS.with(jbotci_budget::WorkCounter::charge);
        update_recovery_work(|work| work.trials += 1);
    }
}

/// Record one store into the recovery memo.
#[inline(always)]
#[requires(true)]
#[ensures(true)]
fn note_recovery_memo_store() {
    #[cfg(any(test, feature = "parser_work_counters"))]
    {
        RECOVERY_MEMO_STORES.with(jbotci_budget::WorkCounter::charge);
        update_catch_up_recovery_work(|work| work.catch_up_recovery_memo_stores += 1);
    }
}

/// Record one syntax-memo store in strict or recovered mode.
#[inline(always)]
#[requires(true)]
#[ensures(true)]
fn note_syntax_memo_store() {
    #[cfg(any(test, feature = "parser_work_counters"))]
    SYNTAX_MEMO_STORES.with(jbotci_budget::WorkCounter::charge);
}

/// Run one test with limits on recovery trials and memo stores.
/// `None` leaves that counter uncapped.
/// A count past a set cap panics inside the walk.
/// Each counter starts at zero for this scope and restores its previous state on drop.
/// Return the result and the work this run recorded.
#[cfg(any(test, feature = "parser_work_counters"))]
#[requires(true)]
#[ensures(budget.trials.is_none_or(|cap| ret.work.trials <= cap))]
#[ensures(budget.recovery_memo_stores.is_none_or(|cap| ret.work.recovery_memo_stores <= cap))]
#[ensures(budget.syntax_memo_stores.is_none_or(|cap| ret.work.syntax_memo_stores <= cap))]
pub fn with_parser_work_budget<R>(
    budget: crate::ParserWorkBudget,
    run: impl FnOnce() -> R,
) -> crate::ParserWorkRun<R> {
    let trials = jbotci_budget::WorkCounterGuard::begin(&RECOVERY_TRIALS, budget.trials);
    let recovery =
        jbotci_budget::WorkCounterGuard::begin(&RECOVERY_MEMO_STORES, budget.recovery_memo_stores);
    let syntax =
        jbotci_budget::WorkCounterGuard::begin(&SYNTAX_MEMO_STORES, budget.syntax_memo_stores);
    let result = run();
    let work = new!(crate::ParserWork {
        trials: trials.count(),
        recovery_memo_stores: recovery.count(),
        syntax_memo_stores: syntax.count(),
    });
    crate::ParserWorkRun { result, work }
}

/// Recognition-only trials can be the first writers of entries that a later full parse must
/// reuse. Restore those writes in trial order before the current detailed parse.
#[requires(!trial_directives.is_empty())]
#[ensures(true)]
fn drain_recognition_only_trials<'tokens>(
    tokens: &[Token],
    parser_tokens: &'tokens [SpannedToken],
    source: Option<&IndexedSource<'tokens>>,
    options: &ParseOptions,
    trial_directives: &[RecoveryDirective],
    recovery_session: &mut generated::generated_model::GeneratedRecoveryParseSession<'tokens>,
) -> bool {
    #[cfg(test)]
    let drain_trigger = recovery_history_tests::current_history_attempt();
    while let Some(trial) = recovery_session.pop_recognition_only() {
        let directives = trial.directives_from(trial_directives);
        #[cfg(test)]
        recovery_history_tests::record_catch_up_attempt(
            drain_trigger,
            trial.history_attempt,
            &directives,
        );
        note_recovery_trial();
        #[cfg(any(test, feature = "parser_work_counters"))]
        update_recovery_work(|work| {
            work.detail_passes += 1;
            work.catch_up_passes += 1;
        });
        #[cfg(any(test, feature = "parser_work_counters"))]
        let _trial_measurement = RecoveryTrialMeasurementScope::new();
        #[cfg(any(test, feature = "parser_work_counters"))]
        let _catch_up_measurement = RecoveryCatchUpMeasurementScope::new();
        let attempt = generated::generated_model::parse_recovered_text_recognition_with_session(
            tokens,
            parser_tokens,
            source,
            options,
            &directives,
            recovery_session,
            FailureReporting::Full,
        );
        drop(attempt);
        if !matches!(
            parse_stop(
                &options.cancellation,
                recovery_session.continuation_time_limit(),
            ),
            ParseStop::Continue
        ) {
            recovery_session.clear_memo();
            return false;
        }
    }
    true
}

#[requires(!trial_directives.is_empty())]
#[requires(current_error_count > 0)]
#[ensures(true)]
fn run_recovery_trial<'tokens>(
    tokens: &[Token],
    parser_tokens: &'tokens [SpannedToken],
    source: Option<&IndexedSource<'tokens>>,
    options: &ParseOptions,
    trial_directives: &[RecoveryDirective],
    directive: &RecoveryDirective,
    recovery_session: &mut generated::generated_model::GeneratedRecoveryParseSession<'tokens>,
    current_error_count: usize,
    global_hard_cap: usize,
    previous_reported_location: TokenLocation,
    exact_detail: bool,
) -> RecoveryTrialClassification {
    note_recovery_trial();
    #[cfg(test)]
    {
        let reporting = if exact_detail || recovery_history_tests::force_full_history() {
            FailureReporting::Full
        } else {
            FailureReporting::Recognition
        };
        recovery_history_tests::record_attempt(reporting, trial_directives);
    }
    #[cfg(test)]
    let exact_detail = exact_detail || recovery_history_tests::force_full_history();
    #[cfg(any(test, feature = "parser_work_counters"))]
    let _trial_measurement = RecoveryTrialMeasurementScope::new();
    if exact_detail {
        #[cfg(any(test, feature = "parser_work_counters"))]
        update_recovery_work(|work| work.detail_passes += 1);
        let attempt = generated::generated_model::parse_recovered_text_attempt_with_session(
            tokens,
            parser_tokens,
            source,
            options,
            trial_directives,
            recovery_session,
        );
        #[cfg(any(test, feature = "parser_work_counters"))]
        if attempt.result.is_err() {
            update_recovery_work(|work| work.full_failure_reports += 1);
        }
        return classify_recovery_trial(
            directive,
            attempt,
            current_error_count,
            global_hard_cap,
            previous_reported_location,
        );
    }
    recovery_session.queue_recognition_only(trial_directives);
    let attempt = generated::generated_model::parse_recovered_text_recognition_with_session(
        tokens,
        parser_tokens,
        source,
        options,
        trial_directives,
        recovery_session,
        FailureReporting::Recognition,
    );
    let data!(GeneratedRecoveredTextRecognitionAttempt {
        result,
        trace,
        unconsumed_directives,
        recovery_directives,
        effective_fail_token_indices,
        completed_recovery_boundaries,
    }) = attempt.into_data();
    #[cfg(test)]
    if std::env::var_os("JBOTCI_DEBUG_RECOVERY").is_some() {
        let outcome = match &result {
            Ok(_) => "ok".to_owned(),
            Err(failure) => format!(
                "error at {:?}, bound {:?}",
                failure.primary_location, failure.observed_upper_bound
            ),
        };
        eprintln!(
            "recognition {outcome}, unconsumed {unconsumed_directives}: {} at {:?}",
            directive.instance.rule, directive.instance.start
        );
    }
    match result {
        Ok(parsed) if unconsumed_directives == 0 => {
            let fired_left_of_declared_failure = recovery_directives
                .last()
                .zip(effective_fail_token_indices.last())
                .is_some_and(|(directive, effective)| effective < &directive.fail_token_index);
            RecoveryTrialClassification::AcceptedSuccess {
                trial: new!(RecoverySuccessTrial {
                    parsed,
                    trace,
                    directives: recovery_directives,
                    effective_fail_token_indices,
                    completed_recovery_boundaries,
                }),
                fired_left_of_declared_failure,
            }
        }
        Ok(_) => RecoveryTrialClassification::Rejected { trace },
        Err(failure)
            if unconsumed_directives != 0
                || current_error_count >= global_hard_cap
                || failure.observed_upper_bound <= directive.resume_token_index
                || failure.observed_upper_bound <= previous_reported_location =>
        {
            #[cfg(any(test, feature = "parser_work_counters"))]
            update_recovery_work(|work| work.certified_rejections += 1);
            RecoveryTrialClassification::Rejected { trace }
        }
        Err(failure) => {
            #[cfg(any(test, feature = "parser_work_counters"))]
            update_recovery_work(|work| work.detail_passes += 1);
            debug_assert!(failure.primary_location <= failure.observed_upper_bound);
            recovery_session.discard_current_recognition_only(trial_directives);
            #[cfg(test)]
            let current_attempt = recovery_history_tests::current_history_attempt();
            if !drain_recognition_only_trials(
                tokens,
                parser_tokens,
                source,
                options,
                trial_directives,
                recovery_session,
            ) {
                #[cfg(test)]
                recovery_history_tests::record_attempt_at(
                    current_attempt,
                    FailureReporting::Recognition,
                    trial_directives,
                );
                return RecoveryTrialClassification::Rejected { trace };
            }
            #[cfg(test)]
            recovery_history_tests::record_attempt_at(
                current_attempt,
                FailureReporting::Full,
                trial_directives,
            );
            let attempt = generated::generated_model::parse_recovered_text_attempt_with_session(
                tokens,
                parser_tokens,
                source,
                options,
                trial_directives,
                recovery_session,
            );
            #[cfg(any(test, feature = "parser_work_counters"))]
            if attempt.result.is_err() {
                update_recovery_work(|work| work.full_failure_reports += 1);
            }
            classify_recovery_trial(
                directive,
                attempt,
                current_error_count,
                global_hard_cap,
                previous_reported_location,
            )
        }
    }
}

#[requires(!trial_directives.is_empty())]
#[ensures(true)]
fn run_success_only_recovery_trial<'tokens>(
    tokens: &[Token],
    parser_tokens: &'tokens [SpannedToken],
    source: Option<&IndexedSource<'tokens>>,
    options: &ParseOptions,
    trial_directives: &[RecoveryDirective],
    recovery_session: &mut generated::generated_model::GeneratedRecoveryParseSession<'tokens>,
) -> RecoveryTrialClassification {
    note_recovery_trial();
    #[cfg(test)]
    recovery_history_tests::record_attempt(FailureReporting::SuccessOnly, trial_directives);
    #[cfg(any(test, feature = "parser_work_counters"))]
    let _trial_measurement = RecoveryTrialMeasurementScope::new();
    let attempt = generated::generated_model::parse_recovered_text_recognition_with_session(
        tokens,
        parser_tokens,
        source,
        options,
        trial_directives,
        recovery_session,
        FailureReporting::SuccessOnly,
    );
    let data!(GeneratedRecoveredTextRecognitionAttempt {
        result,
        trace,
        unconsumed_directives,
        recovery_directives,
        effective_fail_token_indices,
        completed_recovery_boundaries,
    }) = attempt.into_data();
    match result {
        Ok(parsed) if unconsumed_directives == 0 => {
            let fired_left_of_declared_failure = recovery_directives
                .last()
                .zip(effective_fail_token_indices.last())
                .is_some_and(|(directive, effective)| effective < &directive.fail_token_index);
            RecoveryTrialClassification::AcceptedSuccess {
                trial: new!(RecoverySuccessTrial {
                    parsed,
                    trace,
                    directives: recovery_directives,
                    effective_fail_token_indices,
                    completed_recovery_boundaries,
                }),
                fired_left_of_declared_failure,
            }
        }
        _ => RecoveryTrialClassification::Rejected { trace },
    }
}

#[requires(current_error_count > 0)]
#[ensures(true)]
fn classify_recovery_trial(
    directive: &RecoveryDirective,
    attempt: generated::generated_model::GeneratedRecoveredParsedTextAttempt,
    current_error_count: usize,
    global_hard_cap: usize,
    previous_reported_location: TokenLocation,
) -> RecoveryTrialClassification {
    let data!(GeneratedRecoveredParsedTextAttempt {
        result,
        trace,
        unconsumed_directives,
        recovery_directives,
        effective_fail_token_indices,
        completed_recovery_boundaries,
        continuation_expectations: _,
    }) = attempt.into_data();
    let fired_left_of_declared_failure = recovery_directives
        .last()
        .zip(effective_fail_token_indices.last())
        .is_some_and(|(directive, effective_fail_token_index)| {
            effective_fail_token_index < &directive.fail_token_index
        });
    match result {
        Ok(parsed) if unconsumed_directives == 0 => RecoveryTrialClassification::AcceptedSuccess {
            trial: new!(RecoverySuccessTrial {
                parsed,
                trace,
                directives: recovery_directives,
                effective_fail_token_indices,
                completed_recovery_boundaries,
            }),
            fired_left_of_declared_failure,
        },
        Ok(_) => RecoveryTrialClassification::Rejected { trace },
        Err(failure) => {
            let next_location = failure.reported_location;
            if unconsumed_directives == 0
                && current_error_count < global_hard_cap
                && next_location > directive.resume_token_index
                && next_location > previous_reported_location
            {
                RecoveryTrialClassification::AcceptedProgress {
                    trial: new!(RecoveryProgressTrial {
                        directives: recovery_directives,
                        failure,
                        trace,
                        effective_fail_token_indices,
                        completed_recovery_boundaries,
                    }),
                }
            } else {
                RecoveryTrialClassification::Rejected { trace }
            }
        }
    }
}

#[requires(!errors.is_empty())]
#[requires(!directives.is_empty())]
#[requires(directives.len() + 1 == errors.len())]
#[requires(current.error_index + 1 == errors.len())]
#[requires(errors.last().is_some_and(|error| error == &current.failure.public_error))]
#[ensures(ret.as_ref().is_none_or(|attempt| {
    matches!(
        attempt.as_data(),
        data!(RecoveryParseOutcome::Recovered { parse, .. }) if !parse.errors.is_empty()
    )
}))]
fn try_final_recovery_from_current_failure<'tokens>(
    run: &RecoveryRun<'_, 'tokens>,
    committed: &[CommittedRecoveryError],
    current: &RecoveryFailureSearch,
    directives: &[RecoveryDirective],
    errors: &[SyntaxError],
    recovery_session: &mut generated::generated_model::GeneratedRecoveryParseSession<'tokens>,
) -> Option<RecoveryParseOutcome> {
    for directive in current.final_directives(run.tokens).iter() {
        // The trials for this error already showed that this chain does not recover the text. A
        // site that the reachability filter left out did not run, so it runs here.
        if current.exact_verdict(directive) == Some(ExactTrialVerdict::Rejected) {
            continue;
        }
        if run.stopped() {
            return None;
        }
        let mut trial_directives = directives.to_vec();
        trial_directives.push(directive.clone());
        let classification = run.run_success_trial(current, &trial_directives, recovery_session);
        #[cfg(test)]
        recovery_history_tests::record_classification(&classification);
        if run.stopped() {
            return None;
        }
        let RecoveryTrialClassification::AcceptedSuccess { trial, .. } = classification else {
            // Only a complete recovery in this pass can supply a new report.
            continue;
        };
        if trial.directives == trial_directives {
            #[cfg(test)]
            recovery_history_tests::record_chosen_current_success();
            // This last pass supplies the selected report and tree together.
            return finish_recovered_success(
                run,
                committed,
                current,
                errors,
                trial,
                recovery_session,
            );
        }
    }
    None
}

/// What each step of one recovery reads.
#[invariant(continuation_cut.is_none_or(|cut| cut.eof() == TokenLocation::eof(tokens.len())))]
struct RecoveryRun<'run, 'tokens> {
    entry: SyntaxParseEntry,
    tokens: &'run [Token],
    parser_tokens: &'tokens [SpannedToken],
    source: Option<&'run IndexedSource<'tokens>>,
    options: &'run ParseOptions,
    continuation_cut: Option<CompletionCut>,
    continuation_time_limit: Option<ContinuationTimeLimit>,
}

impl<'tokens> RecoveryRun<'_, 'tokens> {
    #[requires(true)]
    #[ensures(true)]
    fn stopped(&self) -> bool {
        !matches!(
            parse_stop(&self.options.cancellation, self.continuation_time_limit),
            ParseStop::Continue
        )
    }

    /// Run a chain that is useful only if it recovers the whole text.
    #[requires(!directives.is_empty())]
    #[ensures(true)]
    fn run_success_trial(
        &self,
        current: &RecoveryFailureSearch,
        directives: &[RecoveryDirective],
        recovery_session: &mut generated::generated_model::GeneratedRecoveryParseSession<'tokens>,
    ) -> RecoveryTrialClassification {
        let detail = self.options.trace.includes(TracePhase::Syntax)
            || self.continuation_cut.is_some()
            || self.continuation_time_limit.is_some();
        if detail {
            run_recovery_trial(
                self.tokens,
                self.parser_tokens,
                self.source,
                self.options,
                directives,
                directives.last().expect("a recovery trial has a directive"),
                recovery_session,
                current.error_index + 1,
                self.options.recovery_error_policy.global_hard_cap().get(),
                current.failure.reported_location,
                true,
            )
        } else {
            run_success_only_recovery_trial(
                self.tokens,
                self.parser_tokens,
                self.source,
                self.options,
                directives,
                recovery_session,
            )
        }
    }
}

/// Finish the recovery that the search selected. Each complete recovery passes through here, so
/// the closing words, the continuation expectations, the trace, and the tree all come from one
/// chain. No result means that the parse must stop.
#[requires(winner.directives.len() == errors.len() && committed.len() + 1 == errors.len())]
#[ensures(ret.as_ref().is_none_or(|outcome| matches!(outcome.as_data(), data!(RecoveryParseOutcome::Recovered { .. }))))]
fn finish_recovered_success<'tokens>(
    run: &RecoveryRun<'_, 'tokens>,
    committed: &[CommittedRecoveryError],
    current: &RecoveryFailureSearch,
    errors: &[SyntaxError],
    winner: RecoverySuccessTrial,
    recovery_session: &mut generated::generated_model::GeneratedRecoveryParseSession<'tokens>,
) -> Option<RecoveryParseOutcome> {
    let data!(RecoverySuccessTrial {
        parsed,
        trace,
        directives,
        effective_fail_token_indices,
        completed_recovery_boundaries: _,
    }) = closing_words::keep_closing_words(run, committed, current, winner, recovery_session)?
        .into_data();
    let continuation_expectations = match run.continuation_cut {
        Some(cut) => {
            let expectations = replay_winning_continuation_success_expectations(
                run.entry,
                run.tokens,
                run.parser_tokens,
                run.source,
                run.options,
                &directives,
                0,
                &effective_fail_token_indices,
                cut,
                run.continuation_time_limit,
            )
            .unwrap_or_default();
            if run.stopped() {
                return None;
            }
            expectations
        }
        None => Vec::new(),
    };
    recovery_session.clear_memo();
    #[cfg(test)]
    dialect_recovery_tests::record_selected_recovery(&directives, &effective_fail_token_indices);
    Some(recovered_success(
        parsed,
        errors,
        trace,
        continuation_expectations,
        run.continuation_cut.is_some(),
    ))
}

#[requires(true)]
#[ensures(true)]
fn same_recovery_site(left: &RecoveryDirective, right: &RecoveryDirective) -> bool {
    left.site() == right.site()
}

#[requires(true)]
#[ensures(ret -> left.kind == RecoveryDirectiveKind::BoundaryResync)]
#[ensures(ret -> right.kind == RecoveryDirectiveKind::BoundaryResync)]
fn same_boundary_resync_group(left: &RecoveryDirective, right: &RecoveryDirective) -> bool {
    left.kind == RecoveryDirectiveKind::BoundaryResync
        && right.kind == RecoveryDirectiveKind::BoundaryResync
        && left.instance == right.instance
        && left.resume_token_index == right.resume_token_index
        && left.resume_target == right.resume_target
}

#[requires(true)]
#[ensures(continuation_time_limit.is_some() -> !ret)]
fn recovery_reachability_filter_enabled(
    options: &ParseOptions,
    continuation_time_limit: Option<ContinuationTimeLimit>,
) -> bool {
    if options.trace.includes(TracePhase::Syntax) || continuation_time_limit.is_some() {
        return false;
    }

    #[cfg(feature = "expensive_contracts")]
    if RECOVERY_REACHABILITY_FILTER_DISABLED.with(Cell::get) {
        return false;
    }

    true
}

#[requires(true)]
#[ensures(directive.kind == RecoveryDirectiveKind::BoundaryResync -> ret)]
fn exact_trial_reachable(
    failure: &generated::generated_model::GeneratedParseFailure,
    directive: &RecoveryDirective,
) -> bool {
    directive.kind == RecoveryDirectiveKind::BoundaryResync
        || failure.checkpoints.contains_local_exact_site(
            directive.instance,
            directive.fail_token_index,
            directive.resume_target,
        )
}

#[invariant(!instance.rule.is_empty())]
#[invariant(match (kind, boundary_unwind_start_token_index) {
    (RecoveryDirectiveKind::Local, None) => true,
    (RecoveryDirectiveKind::BoundaryResync, Some(start)) => *start < *resume_token_index,
    _ => false,
})]
#[derive(Debug, Clone)]
struct RecoveryClaim {
    inner_rank: SyntaxFrameRank,
    kind: RecoveryDirectiveKind,
    boundary_unwind_start_token_index: Option<TokenLocation>,
    instance: RuleInstance,
    resume_token_index: TokenLocation,
    resume_target: ResumeTarget,
}

#[invariant(!instance.rule.is_empty())]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct RecoverySiteKey {
    kind: RecoveryDirectiveKind,
    boundary_unwind_start_token_index: Option<TokenLocation>,
    instance: RuleInstance,
    fail_token_index: TokenLocation,
    resume_token_index: TokenLocation,
    resume_target: ResumeTarget,
}

#[requires(fail_token_index <= claim.resume_token_index)]
#[ensures(ret.instance == claim.instance)]
fn recovery_claim_site(claim: &RecoveryClaim, fail_token_index: TokenLocation) -> RecoverySiteKey {
    new!(RecoverySiteKey {
        kind: claim.kind,
        boundary_unwind_start_token_index: claim.boundary_unwind_start_token_index,
        instance: claim.instance,
        fail_token_index,
        resume_token_index: claim.resume_token_index,
        resume_target: claim.resume_target,
    })
}

/// Why the exact trial of one site did not recover the current failure.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ExactTrialVerdict {
    /// The checkpoints show that the site cannot fire, so the trial did not run.
    Unreachable,
    /// The trial ran to its end and did not recover the text.
    Rejected,
}

/// What recovery keeps of a failure after it commits a directive for it.
#[invariant(true)]
struct CommittedRecoveryError {
    frame_ranks: Vec<RecoveryFrameRank>,
    reported_location: TokenLocation,
}

/// The failure that recovery works on, with the results of its exact trials.
///
/// A result is true only for the directives that recovery committed before this failure. Recovery
/// commits a directive only together with the next failure, and then starts a new value.
#[invariant(true)]
struct RecoveryFailureSearch {
    failure: generated::generated_model::GeneratedParseFailure,
    error_index: usize,
    final_directives: OnceCell<Rc<[RecoveryDirective]>>,
    exact_verdicts: FxHashMap<RecoverySiteKey, ExactTrialVerdict>,
}

impl RecoveryFailureSearch {
    #[requires(true)]
    #[ensures(ret.error_index == error_index && ret.exact_verdicts.is_empty())]
    fn new(failure: generated::generated_model::GeneratedParseFailure, error_index: usize) -> Self {
        Self {
            failure,
            error_index,
            final_directives: OnceCell::new(),
            exact_verdicts: FxHashMap::default(),
        }
    }

    #[requires(true)]
    #[ensures(ret.reported_location == old(self.failure.reported_location))]
    fn commit(self) -> CommittedRecoveryError {
        let failure = self.failure.into_data();
        CommittedRecoveryError {
            frame_ranks: failure.frame_ranks,
            reported_location: failure.reported_location,
        }
    }

    /// The final candidates of this failure. The last pass reads the same list as the trials for
    /// the error.
    #[requires(true)]
    #[ensures(ret.iter().all(|directive| directive.error_index == self.error_index))]
    fn final_directives(&self, tokens: &[Token]) -> Rc<[RecoveryDirective]> {
        Rc::clone(self.final_directives.get_or_init(|| {
            select_final_recovery_directives(tokens, &self.failure, self.error_index).into()
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    fn exact_verdict(&self, directive: &RecoveryDirective) -> Option<ExactTrialVerdict> {
        self.exact_verdicts.get(&directive.site()).copied()
    }

    /// A trial that can stop at an earlier place says nothing about the exact trial, so only an
    /// exact trial has a verdict.
    #[requires(!directive.natural_stop_enabled && directive.error_index == self.error_index)]
    #[ensures(self.exact_verdict(directive) == Some(verdict))]
    fn record_exact_verdict(&mut self, directive: &RecoveryDirective, verdict: ExactTrialVerdict) {
        self.exact_verdicts.insert(directive.site(), verdict);
    }
}

#[invariant(!directives.is_empty())]
#[invariant(effective_fail_token_indices.len() == directives.len())]
struct RecoveryProgressTrial {
    directives: Vec<RecoveryDirective>,
    failure: generated::generated_model::GeneratedParseFailure,
    trace: Option<TraceReport>,
    effective_fail_token_indices: Vec<TokenLocation>,
    completed_recovery_boundaries: Vec<CompletedRecoveryBoundary>,
}

#[invariant(!directives.is_empty())]
#[invariant(effective_fail_token_indices.len() == directives.len())]
struct RecoverySuccessTrial {
    parsed: generated::generated_model::GeneratedRecoveredParsedText,
    trace: Option<TraceReport>,
    directives: Vec<RecoveryDirective>,
    effective_fail_token_indices: Vec<TokenLocation>,
    completed_recovery_boundaries: Vec<CompletedRecoveryBoundary>,
}

#[invariant(::AcceptedSuccess => true)]
#[invariant(::AcceptedProgress => true)]
#[invariant(::Rejected => true)]
enum RecoveryTrialClassification {
    AcceptedSuccess {
        trial: RecoverySuccessTrial,
        fired_left_of_declared_failure: bool,
    },
    AcceptedProgress {
        trial: RecoveryProgressTrial,
    },
    Rejected {
        trace: Option<TraceReport>,
    },
}

/// An internal recovery either stopped on the flag or finished with a tree.
/// The public parse API still returns `Result`. This enum is the rule that
/// used to be stated as `cancelled == recovered.is_none()`.
#[invariant(::Interrupted => true)]
#[invariant(::Recovered => !parse.errors.is_empty()
    && continuation_expectations.iter().all(|expectation| !expectation.tokens.is_empty())
    && (!*continuation_cut_reached || !*continuation_time_limit_exhausted))]
enum RecoveryParseOutcome {
    Interrupted {
        trace: Option<TraceReport>,
    },
    Recovered {
        parse: RecoveredSyntaxParse,
        trace: Option<TraceReport>,
        continuation_expectations: Vec<SyntaxExpectation>,
        continuation_cut_reached: bool,
        continuation_time_limit_exhausted: bool,
    },
}

#[invariant(cmavo.len() == opens_subtext_container.len())]
#[invariant(cmavo.len() == closes_subtext_container.len())]
#[invariant(container_depth_before.len() == cmavo.len() + 1)]
struct RecoveryTokenScan {
    cmavo: Vec<Option<Cmavo>>,
    opens_subtext_container: Vec<bool>,
    closes_subtext_container: Vec<bool>,
    container_depth_before: Vec<usize>,
}

impl RecoveryTokenScan {
    #[requires(true)]
    #[ensures(ret.cmavo.len() == tokens.len())]
    #[ensures(ret.container_depth_before.len() == tokens.len() + 1)]
    fn new(tokens: &[Token]) -> Self {
        let cmavo = tokens.iter().map(Token::cmavo).collect::<Vec<_>>();
        let opens_subtext_container = cmavo
            .iter()
            .map(|cmavo| token_cmavo_opens_subtext_container(*cmavo))
            .collect::<Vec<_>>();
        let closes_subtext_container = cmavo
            .iter()
            .map(|cmavo| token_cmavo_closes_subtext_container(*cmavo))
            .collect::<Vec<_>>();
        let mut container_depth_before = Vec::with_capacity(tokens.len() + 1);
        let mut depth = 0usize;
        container_depth_before.push(depth);
        for (opens, closes) in opens_subtext_container
            .iter()
            .zip(&closes_subtext_container)
        {
            if *closes && depth > 0 {
                depth -= 1;
            }
            if *opens {
                depth += 1;
            }
            container_depth_before.push(depth);
        }
        new!(RecoveryTokenScan {
            cmavo,
            opens_subtext_container,
            closes_subtext_container,
            container_depth_before,
        })
    }

    #[requires(index <= TokenLocation::eof(self.cmavo.len()))]
    #[ensures(true)]
    fn container_depth_before(&self, index: TokenLocation) -> usize {
        self.container_depth_before[index.as_index()]
    }
}

#[requires(scan.cmavo.len() == tokens.len())]
#[ensures(ret.iter().all(|directive| directive.fail_token_index <= directive.resume_token_index))]
fn select_recovery_directives(
    tokens: &[Token],
    scan: &RecoveryTokenScan,
    failure: &generated::generated_model::GeneratedParseFailure,
    options: &ParseOptions,
    error_index: usize,
) -> Vec<RecoveryDirective> {
    let fail_token_index = failure.recovery_location;
    let env = generated_runtime::SyntaxGrammarEnv::from_options(options);
    let anchor_index = RecoveryAnchorIndex::new(fail_token_index);
    let mut claims = Vec::new();

    for frame_rank in &failure.frame_ranks {
        let (frame, inner_rank) = (&frame_rank.frame, frame_rank.rank);
        {
            let Some(metadata) =
                generated::generated_model::syntax_grammar_anchor_metadata_by_rule_name(
                    frame.rule(),
                )
            else {
                continue;
            };
            for field in metadata.fields {
                for anchor in field.anchors {
                    if !recovery_anchor_origin_is_v1(anchor.origin)
                        || !recovery_conditions_match(anchor.conditions, env)
                    {
                        continue;
                    }
                    let frame_token_index = frame.instance.start;
                    let frame_container_depth = scan.container_depth_before(frame_token_index);
                    let Some(resume_token_index) =
                        anchor_index.scan(scan, frame_container_depth, anchor.start_tokens)
                    else {
                        continue;
                    };
                    if frame.instance.start >= fail_token_index
                        && resume_token_index > fail_token_index
                    {
                        continue;
                    }
                    let claim = new!(RecoveryClaim {
                        inner_rank,
                        kind: if anchor.boundary_resync && frame_token_index < resume_token_index {
                            RecoveryDirectiveKind::BoundaryResync
                        } else {
                            RecoveryDirectiveKind::Local
                        },
                        boundary_unwind_start_token_index: (anchor.boundary_resync
                            && frame_token_index < resume_token_index)
                            .then_some(frame_token_index),
                        instance: frame.instance,
                        resume_token_index,
                        resume_target: ResumeTarget::Field {
                            step: anchor.resume_field,
                        },
                    });
                    claims.push(claim);
                }
            }
        }
    }

    order_recovery_claims(
        claims,
        fail_token_index,
        error_index,
        &failure.directive_error,
    )
}

/// The directives of `claims` for one error, each site once, in the order of their trials.
#[requires(claims.iter().all(|claim| fail_token_index <= claim.resume_token_index))]
#[ensures(ret.iter().all(|directive| directive.fail_token_index == fail_token_index && directive.error_index == error_index))]
fn order_recovery_claims(
    mut claims: Vec<RecoveryClaim>,
    fail_token_index: TokenLocation,
    error_index: usize,
    error: &Rc<SyntaxError>,
) -> Vec<RecoveryDirective> {
    claims.sort_by_key(recovery_claim_sort_key);
    let mut directives = Vec::new();
    let mut sites = FxHashSet::default();
    for claim in claims {
        if !sites.insert(recovery_claim_site(&claim, fail_token_index)) {
            continue;
        }
        let directive = RecoveryDirective::new_shared(
            claim.instance,
            fail_token_index,
            claim.resume_token_index,
            claim.resume_target,
            error_index,
            Rc::clone(error),
        );
        directives.push(match claim.kind {
            RecoveryDirectiveKind::Local => directive,
            RecoveryDirectiveKind::BoundaryResync => directive.into_boundary_resync(
                claim
                    .boundary_unwind_start_token_index
                    .expect("boundary claims carry their owning rule start"),
            ),
        });
    }
    directives
}

/// The sites where a rule that started before `fail_token_index` reads the word at
/// `word_token_index` as its terminator.
#[requires(fail_token_index <= word_token_index && word_token_index < TokenLocation::eof(tokens.len()))]
#[ensures(ret.iter().all(|directive| directive.kind == RecoveryDirectiveKind::Local && directive.resume_token_index == word_token_index))]
fn select_closing_directives(
    tokens: &[Token],
    frame_ranks: &[RecoveryFrameRank],
    env: generated_runtime::SyntaxGrammarEnv,
    fail_token_index: TokenLocation,
    word_token_index: TokenLocation,
    error_index: usize,
    error: &Rc<SyntaxError>,
) -> Vec<RecoveryDirective> {
    let Some(word) = tokens[word_token_index.as_index()].cmavo() else {
        return Vec::new();
    };
    let mut claims = Vec::new();
    for frame_rank in frame_ranks {
        let instance = frame_rank.frame.instance;
        if instance.start >= fail_token_index {
            continue;
        }
        let Some(metadata) =
            generated::generated_model::syntax_grammar_anchor_metadata_by_rule_name(instance.rule)
        else {
            continue;
        };
        for site in metadata.closing_sites {
            if site.cmavo != word || !recovery_conditions_match(site.conditions, env) {
                continue;
            }
            claims.push(new!(RecoveryClaim {
                inner_rank: frame_rank.rank,
                kind: RecoveryDirectiveKind::Local,
                boundary_unwind_start_token_index: None,
                instance,
                resume_token_index: word_token_index,
                resume_target: ResumeTarget::Field {
                    step: site.parser_step,
                },
            }));
        }
    }
    order_recovery_claims(claims, fail_token_index, error_index, error)
}

#[requires(true)]
#[ensures(ret.iter().all(|directive| directive.resume_token_index == TokenLocation::eof(tokens.len())))]
fn select_final_recovery_directives(
    tokens: &[Token],
    failure: &generated::generated_model::GeneratedParseFailure,
    error_index: usize,
) -> Vec<RecoveryDirective> {
    let fail_token_index = failure.reported_location;
    // Set JBOTCI_DEBUG_RECOVERY=1 in syntax tests to trace final ranks, directive
    // choices, recognition bounds, and trial classifications when debugging recovery.
    #[cfg(test)]
    if std::env::var_os("JBOTCI_DEBUG_RECOVERY").is_some() {
        eprintln!(
            "final selector at {fail_token_index:?}: {:?}",
            failure.frame_ranks
        );
    }
    let mut claims = Vec::new();
    for frame_rank in &failure.frame_ranks {
        let (frame, inner_rank) = (&frame_rank.frame, frame_rank.rank);
        {
            if frame.instance.start >= fail_token_index {
                continue;
            }
            if generated::generated_model::syntax_grammar_anchor_metadata_by_rule_name(frame.rule())
                .is_none()
            {
                continue;
            }
            claims.push(new!(RecoveryClaim {
                inner_rank,
                kind: RecoveryDirectiveKind::Local,
                boundary_unwind_start_token_index: None,
                instance: frame.instance,
                resume_token_index: TokenLocation::eof(tokens.len()),
                resume_target: ResumeTarget::Return,
            }));
        }
    }
    let directives = order_recovery_claims(
        claims,
        fail_token_index,
        error_index,
        &failure.directive_error,
    );
    #[cfg(test)]
    if std::env::var_os("JBOTCI_DEBUG_RECOVERY").is_some() {
        eprintln!("final directives: {directives:?}");
    }
    directives
}

#[requires(true)]
#[ensures(true)]
fn recovery_claim_sort_key(
    claim: &RecoveryClaim,
) -> (
    TokenLocation,
    usize,
    bool,
    usize,
    TokenLocation,
    &'static str,
    ResumeTarget,
) {
    // A boundary at an enclosing text layer must not preempt a more precise
    // claim from the grammar construct that actually owns the same token
    // (notably connective I inside a statement). Boundary resync wins only
    // after locality has selected the innermost active owner.
    //
    // Claims of the same rank go in the parse order of the candidates that give their
    // frames that rank, so the alternative that the parser tried first wins. The order and
    // the rank identify one frame; the rest of the key orders the anchors of one frame.
    // Every input of the key is a property of the whole parse, not of the order in which
    // memoized rules were evaluated (#979).
    (
        claim.resume_token_index,
        claim.inner_rank.rank,
        matches!(claim.kind, RecoveryDirectiveKind::Local),
        claim.inner_rank.order,
        claim.instance.start,
        claim.instance.rule,
        claim.resume_target,
    )
}

#[requires(true)]
#[ensures(true)]
fn recovery_anchor_origin_is_v1(
    origin: generated::generated_model::SyntaxGrammarAnchorOrigin,
) -> bool {
    use generated::generated_model::SyntaxGrammarAnchorOrigin::{
        FieldFirst, LiteralRun, RepetitionElementFirst,
    };
    match origin {
        LiteralRun | RepetitionElementFirst => true,
        FieldFirst => false,
    }
}

#[requires(true)]
#[ensures(true)]
fn recovery_conditions_match(
    conditions: &[generated::generated_model::SyntaxGrammarCondition],
    env: generated_runtime::SyntaxGrammarEnv,
) -> bool {
    conditions
        .iter()
        .all(|condition| recovery_condition_matches(*condition, env))
}

#[requires(true)]
#[ensures(true)]
fn recovery_condition_matches(
    condition: generated::generated_model::SyntaxGrammarCondition,
    env: generated_runtime::SyntaxGrammarEnv,
) -> bool {
    condition.enabled(env.dialect.features)
}

#[invariant(true)]
#[derive(Debug)]
struct RecoveryAnchorIndex {
    start: TokenLocation,
    tables: RefCell<FxHashMap<(usize, usize), Rc<[Option<TokenLocation>]>>>,
}

impl RecoveryAnchorIndex {
    #[requires(true)]
    #[ensures(ret.start == start && ret.tables.borrow().is_empty())]
    fn new(start: TokenLocation) -> Self {
        Self {
            start,
            tables: RefCell::new(FxHashMap::default()),
        }
    }

    #[requires(self.start <= TokenLocation::eof(scan.cmavo.len()))]
    #[ensures(ret.is_none_or(|index| index >= self.start && index < TokenLocation::eof(scan.cmavo.len())))]
    #[cfg_attr(feature = "expensive_contracts", expensive_ensures(ret == scan_for_recovery_anchor_reference(scan, self.start, base_depth, anchors)))]
    fn scan(
        &self,
        scan: &RecoveryTokenScan,
        base_depth: usize,
        anchors: &[generated::generated_model::SyntaxGrammarAnchorToken],
    ) -> Option<TokenLocation> {
        let key = (anchors.as_ptr() as usize, anchors.len());
        let table = {
            let mut tables = self.tables.borrow_mut();
            Rc::clone(tables.entry(key).or_insert_with(|| {
                let mut table = vec![None; scan.cmavo.len() + 1];
                let mut depth_change = 0isize;
                let mut minimum_change = 0isize;
                for (index, cmavo) in scan.cmavo.iter().enumerate().skip(self.start.as_index()) {
                    if scan.closes_subtext_container[index] {
                        depth_change -= 1;
                    }
                    minimum_change = minimum_change.min(depth_change);
                    let initial_depth = -depth_change;
                    if initial_depth >= 0
                        && minimum_change + initial_depth >= 0
                        && anchors
                            .iter()
                            .any(|anchor| recovery_anchor_matches_cmavo(*anchor, *cmavo))
                    {
                        let slot = &mut table[initial_depth as usize];
                        if slot.is_none() {
                            *slot = Some(TokenLocation::at_index(index, scan.cmavo.len()));
                        }
                    }
                    if scan.opens_subtext_container[index] {
                        depth_change += 1;
                    }
                }
                Rc::from(table)
            }))
        };
        let initial_depth = scan
            .container_depth_before(self.start)
            .saturating_sub(base_depth);
        table.get(initial_depth).copied().flatten()
    }
}

#[cfg(any(test, feature = "expensive_contracts"))]
#[requires(start <= TokenLocation::eof(scan.cmavo.len()))]
#[ensures(ret.is_none_or(|index| index >= start && index < TokenLocation::eof(scan.cmavo.len())))]
fn scan_for_recovery_anchor_reference(
    scan: &RecoveryTokenScan,
    start: TokenLocation,
    base_depth: usize,
    anchors: &[generated::generated_model::SyntaxGrammarAnchorToken],
) -> Option<TokenLocation> {
    let mut depth = scan
        .container_depth_before(start)
        .saturating_sub(base_depth);
    for (index, cmavo) in scan.cmavo.iter().enumerate().skip(start.as_index()) {
        let opens = scan.opens_subtext_container[index];
        let closes = scan.closes_subtext_container[index];
        if closes {
            if depth == 0 {
                return None;
            }
            depth -= 1;
        }
        if depth == 0
            && anchors
                .iter()
                .any(|anchor| recovery_anchor_matches_cmavo(*anchor, *cmavo))
        {
            return Some(TokenLocation::at_index(index, scan.cmavo.len()));
        }
        if opens {
            depth += 1;
        }
    }
    None
}

/// The closer paired with `opener` by the grammar's subtext containers.
///
/// `TO` matches by class, so `to` and `to'i` both pair with `toi`.
/// `LU` and `TUhE` match the literal opener only.
/// A pair has one literal closer. A cmavo outside those pairs returns none.
#[requires(true)]
#[ensures(match opener {
    Cmavo::Lu => ret == Some(Cmavo::Lihu),
    Cmavo::Tuhe => ret == Some(Cmavo::Tuhu),
    opener if Selmaho::To.contains(opener) => ret == Some(Cmavo::Toi),
    _ => ret.is_none(),
})]
pub(crate) fn syntax_text_closer_for_opener(opener: Cmavo) -> Option<Cmavo> {
    let mut closer = None;
    for container in generated::generated_model::SYNTAX_GRAMMAR_SUBTEXT_CONTAINERS {
        let opens = container
            .opener_tokens
            .iter()
            .any(|anchor| recovery_anchor_matches_cmavo(*anchor, Some(opener)));
        if !opens {
            continue;
        }
        let Some(literal) = single_literal_closer(container.closer_tokens) else {
            continue;
        };
        if closer.is_some() {
            return None;
        }
        closer = Some(literal);
    }
    closer
}

/// True when `cmavo` is the one literal closer of a subtext pair.
#[requires(true)]
#[ensures(ret == matches!(cmavo, Cmavo::Lihu | Cmavo::Tuhu | Cmavo::Toi))]
pub(crate) fn is_syntax_text_closer(cmavo: Cmavo) -> bool {
    generated::generated_model::SYNTAX_GRAMMAR_SUBTEXT_CONTAINERS
        .iter()
        .any(|container| single_literal_closer(container.closer_tokens) == Some(cmavo))
}

#[requires(true)]
#[ensures(ret.is_none() || matches!(ret, Some(Cmavo::Lihu | Cmavo::Tuhu | Cmavo::Toi)))]
fn single_literal_closer(
    tokens: &[generated::generated_model::SyntaxGrammarAnchorToken],
) -> Option<Cmavo> {
    match tokens {
        [generated::generated_model::SyntaxGrammarAnchorToken::Cmavo(cmavo)] => Some(*cmavo),
        _ => None,
    }
}

#[requires(true)]
#[ensures(ret == cmavo.is_some_and(|cmavo| syntax_text_closer_for_opener(cmavo).is_some()))]
fn token_cmavo_opens_subtext_container(cmavo: Option<Cmavo>) -> bool {
    cmavo.is_some_and(|cmavo| syntax_text_closer_for_opener(cmavo).is_some())
}

#[requires(true)]
#[ensures(true)]
fn token_cmavo_closes_subtext_container(cmavo: Option<Cmavo>) -> bool {
    generated::generated_model::SYNTAX_GRAMMAR_SUBTEXT_CONTAINERS
        .iter()
        .any(|container| {
            container
                .closer_tokens
                .iter()
                .any(|anchor| recovery_anchor_matches_cmavo(*anchor, cmavo))
        })
}

#[requires(true)]
#[ensures(true)]
fn recovery_anchor_matches_cmavo(
    anchor: generated::generated_model::SyntaxGrammarAnchorToken,
    actual: Option<Cmavo>,
) -> bool {
    match anchor {
        generated::generated_model::SyntaxGrammarAnchorToken::Cmavo(cmavo) => actual == Some(cmavo),
        generated::generated_model::SyntaxGrammarAnchorToken::Selmaho(selmaho) => {
            actual.is_some_and(|cmavo| selmaho.contains(cmavo))
        }
    }
}

#[requires(!errors.is_empty())]
#[ensures(ret.trailing.len() == 1)]
fn degraded_recovered_text(
    tokens: &[Token],
    source: Option<&IndexedSource<'_>>,
    errors: &[SyntaxError],
) -> generated::generated_model::recovered::TextSyntax {
    let mut tree = empty_recovered_text();
    let item = all_tokens_recovery_item(0, tokens)
        .unwrap_or_else(|| fallback_recovery_item(tokens, source, 0, &errors[0]));
    record_degraded_root_construction_trace(
        ParserRecoveryEmissionSite::DegradedRootTrailing,
        &item,
    );
    tree.trailing
        .push(generated::generated_model::recovered::RecoveryError::new(
            item,
        ));
    tree
}

#[requires(error_index < usize::MAX)]
#[ensures(ret.as_ref().is_none_or(|item| item.recovery_error_index() == Some(error_index)))]
fn all_tokens_recovery_item(error_index: usize, tokens: &[Token]) -> Option<SyntaxRecoveryItem> {
    let skipped = Vec1::try_from_vec(tokens.to_vec()).ok()?;
    Some(new!(SyntaxRecoveryItem::SkippedTokens {
        error_index,
        tokens: skipped,
    }))
}

#[requires(error_index < usize::MAX)]
#[requires(tokens.is_empty())]
#[ensures(true)]
fn fallback_recovery_item(
    tokens: &[Token],
    source: Option<&IndexedSource<'_>>,
    error_index: usize,
    error: &SyntaxError,
) -> SyntaxRecoveryItem {
    let fail_token_index = TokenLocation::eof(0);
    let directive = RecoveryDirective::new(
        RuleInstance::new("text", TokenLocation::eof(0)),
        fail_token_index,
        fail_token_index,
        ResumeTarget::Return,
        error_index,
        error.clone(),
    );
    missing_recovery_item(error_index, tokens, source, &directive)
}

#[requires(effective_fail_token_index <= directive.fail_token_index)]
#[requires(effective_fail_token_index <= directive.resume_token_index)]
#[ensures(true)]
fn skipped_recovery_item(
    error_index: usize,
    tokens: &[Token],
    directive: &RecoveryDirective,
    effective_fail_token_index: TokenLocation,
) -> Option<SyntaxRecoveryItem> {
    let start = effective_fail_token_index.as_index().min(tokens.len());
    let end = directive.resume_token_index.as_index().min(tokens.len());
    if start >= end {
        return None;
    }
    let skipped = Vec1::try_from_vec(tokens[start..end].to_vec()).ok()?;
    Some(new!(SyntaxRecoveryItem::SkippedTokens {
        error_index,
        tokens: skipped,
    }))
}

#[requires(true)]
#[ensures(true)]
fn missing_recovery_item(
    error_index: usize,
    tokens: &[Token],
    source: Option<&IndexedSource<'_>>,
    directive: &RecoveryDirective,
) -> SyntaxRecoveryItem {
    let byte = recovery_byte_at(tokens, directive.fail_token_index);
    let span = source
        .and_then(|source| {
            source
                .span_from_bytes(None, ByteOffset(byte), ByteOffset(byte))
                .ok()
        })
        .unwrap_or_else(|| {
            SourceSpan::new(None, byte, byte, byte, byte)
                .expect("zero-width byte and char span is valid")
        });
    new!(SyntaxRecoveryItem::MissingRequiredField {
        error_index,
        span: Arc::new(span),
        expected: directive.instance.rule.to_owned(),
    })
}

#[requires(true)]
#[ensures(true)]
fn recovery_byte_at(tokens: &[Token], index: TokenLocation) -> usize {
    // Missing items use the full start of the failure token, or the EOF byte.
    tokens
        .get(index.as_index())
        .and_then(|token| tokens::word_byte_range(token).map(|range| range.start))
        .or_else(|| {
            tokens
                .last()
                .and_then(|token| tokens::word_byte_range(token).map(|range| range.end))
        })
        .unwrap_or(0)
}

#[requires(true)]
#[ensures(
    ret.leading_nai.is_clean()
        && ret.leading_nai.payload().is_empty()
        && ret.leading_cmevla.is_clean()
        && ret.leading_cmevla.payload().is_empty()
        && ret.leading_indicators.is_clean()
        && ret.leading_indicators.payload().is_empty()
        && ret.leading_free_modifiers.is_clean()
        && ret.leading_free_modifiers.payload().is_empty()
        && ret.leading_connective.is_clean()
        && ret.leading_connective.payload().is_none()
        && ret.leading_i_statements.is_clean()
        && ret.leading_i_statements.payload().is_empty()
        && ret.paragraphs.is_clean()
        && ret.paragraphs.payload().is_none()
        && ret.trailing.is_empty()
)]
fn empty_recovered_text() -> generated::generated_model::recovered::TextSyntax {
    use generated::generated_model::recovered::{NodeTrailing, RecoveredField};
    generated::generated_model::recovered::TextSyntax {
        leading_nai: RecoveredField::clean(Vec::new()),
        leading_cmevla: RecoveredField::clean(Vec::new()),
        leading_indicators: RecoveredField::clean(Vec::new()),
        leading_free_modifiers: RecoveredField::clean(Vec::new()),
        leading_connective: RecoveredField::clean(None),
        leading_i_statements: RecoveredField::clean(Vec::new()),
        paragraphs: RecoveredField::clean(None),
        trailing: NodeTrailing::empty(),
    }
}

#[requires(true)]
#[ensures(true)]
fn add_generated_construct_warnings(
    text: &generated::generated_model::TextSyntax,
    tokens: &[Token],
    cbm_enabled: bool,
    warnings: &mut Vec<SyntaxWarning>,
) {
    let anchor_token_first_indices = first_anchor_token_indices(tokens.iter().map(Token::identity));
    let mut seen_warnings = FxHashSet::default();
    for warning in warnings.iter() {
        #[cfg(any(test, feature = "parser_work_counters"))]
        note_recovery_warning_duplicate_probe();
        seen_warnings.insert(warning.clone());
    }
    let mut visitor = new!(GeneratedConstructWarningVisitor {
        tokens,
        anchor_token_first_indices,
        seen_warnings: RefCell::new(seen_warnings),
        cbm_enabled,
        warnings: RefCell::new(warnings),
    });
    generated::generated_model::TreeNode::visit_in_order(text, &mut visitor);
    drop(visitor);
    // Parser-attached warnings are collected before structural warnings. Restore source order
    // after combining both streams; the stable sort preserves their existing order at one token.
    warnings.sort_by_key(|warning| warning.anchor_index);
}

#[invariant(
    tokens
        .iter()
        .all(|token| token.core_word().byte_range().is_some()),
    "generated warning anchors require source-backed syntax tokens"
)]
struct GeneratedConstructWarningVisitor<'a> {
    tokens: &'a [Token],
    anchor_token_first_indices: FxHashMap<TokenIdentity, usize>,
    seen_warnings: RefCell<FxHashSet<SyntaxWarning>>,
    cbm_enabled: bool,
    warnings: RefCell<&'a mut Vec<SyntaxWarning>>,
}

impl GeneratedConstructWarningVisitor<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn warn_first_token<T>(&mut self, construct: ExperimentalConstruct, node: &T)
    where
        T: generated::generated_model::TreeNode,
    {
        let mut visitor = new!(FirstTokenVisitor {
            token: Cell::new(None),
        });
        node.visit_in_order(&mut visitor);
        if let Some(anchor) = visitor.token.get() {
            let mut warnings = self.warnings.borrow_mut();
            push_generated_construct_warning(
                &mut warnings,
                &mut self.seen_warnings.borrow_mut(),
                &self.anchor_token_first_indices,
                self.tokens.len(),
                construct,
                anchor,
            );
        }
    }

    #[requires(description.0.value.is_cmavo(Cmavo::La))]
    #[ensures(true)]
    fn warn_cbm_la_name_form(
        &mut self,
        description: &generated::generated_model::DescriptionHeadSyntax,
        tail: &generated::generated_model::DescriptionTailSyntax,
    ) {
        let mut visitor = new!(FirstTokenVisitor {
            token: Cell::new(None),
        });
        generated::generated_model::TreeNode::visit_in_order(&tail.tail, &mut visitor);
        if visitor.token.get().is_some_and(tokens::is_cmevla_word) {
            let anchor = &description.0.value;
            let mut warnings = self.warnings.borrow_mut();
            push_generated_construct_warning(
                &mut warnings,
                &mut self.seen_warnings.borrow_mut(),
                &self.anchor_token_first_indices,
                self.tokens.len(),
                ExperimentalConstruct::ExperimentalCbmLaNameAsDescriptor,
                anchor,
            );
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_exp_run_is_single_unprefixed_fa(
    run: &generated::generated_model::ExpTagAtomRunSyntax,
) -> bool {
    let generated::generated_model::ExpTagAtomRunSyntax(run) = run;
    let generated::generated_model::ExpTagAtomRunBodySyntax { first, additional } = run.as_ref();
    let generated::generated_model::ExpPrefixedTagAtomSyntax { nahe, se, atom } = first.as_ref();
    additional.is_empty()
        && nahe.is_none()
        && se.is_none()
        && matches!(
            atom.value.as_ref(),
            generated::generated_model::ExpTagAtomSyntax::ExpFaTagAtom(_)
        )
}

impl<'tree> TreeVisitor<'tree> for GeneratedConstructWarningVisitor<'_> {
    type Node = generated::generated_model::NodeRef<'tree>;
    type Atom = generated::generated_model::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        match node {
            generated::generated_model::NodeRef::PreposedLinkargsTanruUnitSyntax(unit) => {
                // BE belongs to the shared linkargs product, whose ordinary postposed
                // uses are standard. Warn on this completed preposed field only;
                // visiting its product once also avoids duplication under recursive JAI.
                self.warn_first_token(
                    ExperimentalConstruct::ExperimentalPreposedLinkargs,
                    &unit.linkargs,
                );
            }
            // camxes-exp's raw-mex quantifier has no marker word of its own, so it is diagnosed
            // post-parse at its first token.
            generated::generated_model::NodeRef::QuantifierSyntaxExpMeksoQuantifier(quantifier) => {
                self.warn_first_token(ExperimentalConstruct::ExperimentalMexQuantifier, quantifier);
            }
            generated::generated_model::NodeRef::ExpTagAtomRunSyntax(run)
                if !generated_exp_run_is_single_unprefixed_fa(run) =>
            {
                self.warn_first_token(ExperimentalConstruct::ExperimentalFlattenedTag, run);
            }
            // The loose (T3) term tier is a diagnosed extension: camxes-standard has no
            // term-level connective at all. Its continuations own no token of their own -- the
            // connective belongs to the `joik_connective` / `ek_connective` nodes the sumti and
            // statement tiers share -- so the tier is diagnosed post-parse here, where the
            // continuation node is complete and its first token is exactly its connective. The
            // BO (T4) tier keeps its in-parser `warn` on the `bo` token it does own.
            generated::generated_model::NodeRef::ConnectedTermContinuationSyntax(continuation) => {
                self.warn_first_token(
                    ExperimentalConstruct::ExperimentalTermLooseConnection,
                    continuation,
                );
            }
            // camxes-exp's `(terms CU_elidible?)*` prefix owns no token of its own either: its
            // terms are the shared term machinery and its CU is the sourced word. The run of
            // groups is diagnosed here, ONCE for the whole run, because the run is one node and
            // one ownership decision; the bare `bridi_tail_2` leading CU keeps its in-parser
            // warning on the CU token it does own, and the two never fire for one construct.
            generated::generated_model::NodeRef::ExpPrefixedSimpleBridiTailSyntax(tail) => {
                self.warn_first_token(ExperimentalConstruct::ExperimentalCuTermsSelbri, tail);
            }
            generated::generated_model::NodeRef::ExpPrefixedSimpleBridiTailWithoutTailTermsSyntax(
                tail,
            ) => {
                self.warn_first_token(ExperimentalConstruct::ExperimentalCuTermsSelbri, tail);
            }
            generated::generated_model::NodeRef::ConnectedLinkedTermContinuationSyntax(
                continuation,
            ) => {
                self.warn_first_token(
                    ExperimentalConstruct::ExperimentalTermLooseConnection,
                    continuation,
                );
            }
            // The normal-flavour (D4) loose tier is the same extension one ladder over: it is
            // sourced by camxes-exp's `term_1` and by nothing in camxes-standard, which has no
            // term-level connective at any position. Its
            // continuations own no token of their own for the same reason the sibling tiers'
            // do not, so it is diagnosed here under the same category.
            generated::generated_model::NodeRef::ConnectedNormalTermContinuationSyntax(
                continuation,
            ) => {
                self.warn_first_token(
                    ExperimentalConstruct::ExperimentalTermLooseConnection,
                    continuation,
                );
            }
            generated::generated_model::NodeRef::AtomicMeksoOperatorSyntaxExperimentalConnectiveMeksoOperator(
                operator,
            ) => self.warn_first_token(
                ExperimentalConstruct::ExperimentalMexOperatorConnective,
                operator,
            ),
            // The camxes-exp description-leading route warns at the LEADING SUMTI's own first
            // token rather than at the descriptor head: the head is shared with the baseline
            // route, and what is experimental is the leading element the route admits after it.
            generated::generated_model::NodeRef::ExpFullSumtiDescriptionTailSyntax(tail) => {
                self.warn_first_token(
                    ExperimentalConstruct::ExperimentalExpDescriptionLeadingSumti,
                    tail.leading_sumti.as_ref(),
                );
            }
            generated::generated_model::NodeRef::SumtiBaseSyntaxDescriptorWithGadriSumti(base) => {
                if let generated::generated_model::SumtiBaseSyntax::DescriptorWithGadriSumti(
                    description,
                ) = base
                    && self.cbm_enabled
                    && description.description.0.value.is_cmavo(Cmavo::La)
                {
                    self.warn_cbm_la_name_form(&description.description, &description.tail);
                }
            }
            generated::generated_model::NodeRef::SumtiBaseSyntaxDescriptorWithOuterQuantifierSumti(
                base,
            ) => {
                if let generated::generated_model::SumtiBaseSyntax::DescriptorWithOuterQuantifierSumti(
                    description,
                ) = base
                    && self.cbm_enabled
                    && description.description.0.value.is_cmavo(Cmavo::La)
                {
                    self.warn_cbm_la_name_form(&description.description, &description.tail);
                }
            }
            _ => {}
        }
    }
}

#[invariant(
    token
        .get()
        .is_none_or(|token| token.core_word().byte_range().is_some()),
    "captured warning anchor token must be source-backed"
)]
struct FirstTokenVisitor<'tree> {
    token: Cell<Option<&'tree Token>>,
}

impl<'tree> TreeVisitor<'tree> for FirstTokenVisitor<'tree> {
    type Node = generated::generated_model::NodeRef<'tree>;
    type Atom = generated::generated_model::AtomRef<'tree>;

    /// The search needs only the first token, so the walk stops as soon as it has one.
    /// Without this stop, each nested anchored construct would walk its whole subtree
    /// again, and the work would grow with the square of the nesting depth (#1349).
    #[requires(true)]
    #[ensures(ret.is_break() == self.token.get().is_some())]
    fn visit_status(&self) -> std::ops::ControlFlow<(), ()> {
        if self.token.get().is_some() {
            std::ops::ControlFlow::Break(())
        } else {
            std::ops::ControlFlow::Continue(())
        }
    }

    #[requires(true)]
    #[ensures(self.token.get().is_some())]
    #[ensures(old(self.token.get()).is_none_or(|before| self
        .token
        .get()
        .is_some_and(|after| std::ptr::eq(before, after))))]
    fn visit_atom(&mut self, atom: Self::Atom) {
        // Count before the empty-cell test, so that a walk that does not stop is visible.
        #[cfg(any(test, feature = "parser_work_counters"))]
        note_recovery_warning_first_token_atom_visit();
        let generated::generated_model::AtomRef::Token(token) = atom;
        if self.token.get().is_none() {
            self.token.set(Some(token));
        }
    }
}

#[requires(true)]
#[ensures(warnings.len() == old(warnings.len()) || warnings.len() == old(warnings.len()) + 1)]
fn push_generated_construct_warning(
    warnings: &mut Vec<SyntaxWarning>,
    seen_warnings: &mut FxHashSet<SyntaxWarning>,
    anchor_token_first_indices: &FxHashMap<TokenIdentity, usize>,
    token_count: usize,
    construct: ExperimentalConstruct,
    anchor: &Token,
) {
    let anchor_index =
        generated_warning_anchor_index(anchor_token_first_indices, token_count, anchor);
    let warning = SyntaxWarning::experimental_construct(
        construct,
        anchor_index,
        Token::bare(anchor.core_word().clone()),
    );
    #[cfg(any(test, feature = "parser_work_counters"))]
    note_recovery_warning_duplicate_probe();
    if seen_warnings.insert(warning.clone()) {
        warnings.push(warning);
    }
}

#[requires(true)]
#[ensures(ret <= token_count)]
fn generated_warning_anchor_index(
    anchor_token_first_indices: &FxHashMap<TokenIdentity, usize>,
    token_count: usize,
    anchor: &Token,
) -> usize {
    #[cfg(any(test, feature = "parser_work_counters"))]
    note_recovery_warning_anchor_candidates(1);
    anchor_token_first_indices
        .get(&anchor.identity())
        .copied()
        .unwrap_or(token_count)
}

#[requires(true)]
#[expensive_requires(validate_word_source_attribution_order(words).is_ok())]
#[ensures(true)]
#[expensive_ensures(validate_prepared_token_order(&ret).is_ok())]
pub(crate) fn syntax_tokens(words: &[WordLike]) -> Vec<Token> {
    prepare_syntax_tokens(words.iter().cloned().map(Token::bare).collect())
}

#[requires(true)]
#[expensive_requires(validate_prepared_token_order(&tokens).is_ok())]
#[ensures(true)]
#[expensive_ensures(validate_prepared_token_order(&ret).is_ok())]
fn prepare_syntax_tokens(tokens: Vec<Token>) -> Vec<Token> {
    attach_indicators(attach_bahe(tokens))
}

#[requires(true)]
#[expensive_requires(validate_prepared_token_order(&words).is_ok())]
#[ensures(true)]
#[expensive_ensures(validate_prepared_token_order(&ret).is_ok())]
fn attach_bahe(words: Vec<Token>) -> Vec<Token> {
    let mut out = Vec::with_capacity(words.len());
    let mut pending_bahe = Vec::new();
    let mut iter = words.into_iter().peekable();
    while let Some(word) = iter.next() {
        if iter.peek().is_some()
            && is_bahe_word(&word)
            && let Some(bahe) = modifier_word(&word).cloned()
        {
            pending_bahe.push(bahe);
            continue;
        }

        let mut word = word;
        while let Some(bahe) = pending_bahe.pop() {
            word = word.with_prepended_bahe(bahe);
        }
        out.push(word);
    }
    debug_assert!(pending_bahe.is_empty());
    out
}

#[requires(true)]
#[ensures(true)]
fn is_bahe_word(word: &Token) -> bool {
    modifier_word(word).is_some_and(|word| word.is_one_of_cmavo(&[Cmavo::Bahe, Cmavo::Zahe]))
}

#[requires(true)]
#[expensive_requires(validate_prepared_token_order(&words).is_ok())]
#[ensures(true)]
#[expensive_ensures(validate_prepared_token_order(&ret).is_ok())]
fn attach_indicators(words: Vec<Token>) -> Vec<Token> {
    let mut out = Vec::with_capacity(words.len());
    let mut iter = words.into_iter().peekable();
    while let Some(word) = iter.next() {
        if modifier_word(&word).is_some_and(crate::is_indicator_word) {
            let indicator = modifier_word_with_bahe(&word);
            let nai = if iter
                .peek()
                .and_then(modifier_word)
                .is_some_and(|next| next.is_cmavo(Cmavo::Nai))
            {
                iter.next().and_then(|next| modifier_word_with_bahe(&next))
            } else {
                None
            };
            if let (Some(prev), Some((indicator_bahe, indicator))) = (out.pop(), indicator) {
                let prev_is_leading_indicator_nai = modifier_word(&prev)
                    .is_some_and(|word| word.is_cmavo(Cmavo::Nai))
                    && out
                        .last()
                        .and_then(modifier_word)
                        .is_some_and(crate::is_indicator_word);
                if prev_is_leading_indicator_nai || !should_attach_indicator(&prev, &indicator) {
                    out.push(prev);
                    out.push(word);
                    if let Some((nai_bahe, nai)) = nai {
                        out.push(token_from_modifier_parts(nai_bahe, nai));
                    }
                } else {
                    let (nai_bahe, nai) = nai
                        .map(|(bahe, word)| (bahe, Some(word)))
                        .unwrap_or((Vec::new(), None));
                    out.push(Token::with_indicator_with_modifiers(
                        prev,
                        indicator_bahe,
                        indicator,
                        nai_bahe,
                        nai,
                    ));
                }
            } else {
                out.push(word);
                if let Some((nai_bahe, nai)) = nai {
                    out.push(token_from_modifier_parts(nai_bahe, nai));
                }
            }
        } else {
            out.push(word);
        }
    }
    out
}

#[requires(true)]
#[ensures(true)]
fn modifier_word(word: &Token) -> Option<&Word> {
    word.core_word().bare_word()
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|(bahe, _)| bahe.iter().all(|word| word.is_one_of_cmavo(&[Cmavo::Bahe, Cmavo::Zahe]))))]
fn modifier_word_with_bahe(word: &Token) -> Option<(Vec<Word>, Word)> {
    match word.as_indicators().as_data() {
        data!(WithIndicators::Plain(word_like)) => word_like
            .bare_word()
            .cloned()
            .map(|word| (Vec::new(), word)),
        data!(WithIndicators::Emphasized {
            bahe,
            extra_bahe,
            word_like,
        }) => word_like.bare_word().cloned().map(|word| {
            let mut bahes = Vec::with_capacity(extra_bahe.len() + 1);
            bahes.push(bahe.clone());
            bahes.extend(extra_bahe.iter().cloned());
            (bahes, word)
        }),
        data!(WithIndicators::WithIndicator { .. }) => {
            modifier_word(word).cloned().map(|word| (Vec::new(), word))
        }
    }
}

#[requires(bahe.iter().all(|word| word.is_one_of_cmavo(&[Cmavo::Bahe, Cmavo::Zahe])))]
#[ensures(true)]
fn token_from_modifier_parts(mut bahe: Vec<Word>, word: Word) -> Token {
    if bahe.is_empty() {
        Token::bare(WordLike::bare(word))
    } else {
        let first_bahe = bahe.remove(0);
        Token::from_indicators(WithIndicators::emphasized_with_extra_bahe(
            first_bahe,
            bahe,
            WordLike::bare(word),
        ))
    }
}

#[requires(true)]
#[ensures(true)]
fn should_attach_indicator(prev: &Token, indicator: &Word) -> bool {
    !(indicator.is_selmaho(Selmaho::Roi)
        && modifier_word(prev).is_some_and(|prev| prev.is_selmaho(Selmaho::Pa)))
}

#[invariant(::Observations { .. } => true)]
#[invariant(::Nested { .. } => true)]
#[invariant(::Restricted { .. } => true)]
enum FurthestCandidateFrame<'a, 'tokens> {
    Observations {
        observations: &'a [SyntaxDiagnosticObservation<'tokens>],
        next: usize,
        furthest: Option<TokenLocation>,
    },
    Nested {
        observations: &'a SyntaxDiagnosticObservations<'tokens>,
    },
    Restricted {
        start: TokenLocation,
    },
}

/// The furthest candidate start in a run of observations. It is an upper bound: a restricted
/// region counts its `start` when it has a candidate at or after it. It serves only to skip
/// the observations that cannot have a candidate at a position.
#[requires(true)]
#[ensures(true)]
fn furthest_candidate_start(
    observations: &[SyntaxDiagnosticObservation<'_>],
) -> Option<TokenLocation> {
    let mut frames = vec![FurthestCandidateFrame::Observations {
        observations,
        next: 0,
        furthest: None,
    }];
    let mut returned = None::<Option<TokenLocation>>;
    while !frames.is_empty() {
        match frames
            .last_mut()
            .expect("a furthest-candidate frame is active")
        {
            FurthestCandidateFrame::Observations {
                observations,
                next,
                furthest,
            } => {
                if let Some(nested) = returned.take() {
                    *furthest = (*furthest).max(nested);
                }
                let Some(observation) = observations.get(*next) else {
                    let result = *furthest;
                    frames.pop();
                    returned = Some(result);
                    continue;
                };
                *next += 1;
                match observation.as_data() {
                    data!(SyntaxDiagnosticObservation::Candidate(error)) => {
                        *furthest = (*furthest).max(Some(error.failure_location()));
                    }
                    data!(SyntaxDiagnosticObservation::Nested(nested)) => {
                        if let Some(cached) = nested.observations.furthest_start.get() {
                            *furthest = (*furthest).max(*cached);
                            continue;
                        }
                        frames.push(FurthestCandidateFrame::Nested {
                            observations: &nested.observations,
                        });
                        frames.push(FurthestCandidateFrame::Observations {
                            observations: &nested.observations.observations,
                            next: 0,
                            furthest: None,
                        });
                    }
                    data!(SyntaxDiagnosticObservation::Restricted {
                        start,
                        observations,
                        ..
                    }) => {
                        frames.push(FurthestCandidateFrame::Restricted { start: *start });
                        frames.push(FurthestCandidateFrame::Observations {
                            observations,
                            next: 0,
                            furthest: None,
                        });
                    }
                    data!(SyntaxDiagnosticObservation::Preserved(_)) => {}
                }
            }
            FurthestCandidateFrame::Nested { observations } => {
                let result = returned.take().expect("the nested evaluation returned");
                observations
                    .furthest_start
                    .set(result)
                    .expect("an unevaluated observation caches its result once");
                frames.pop();
                returned = Some(result);
            }
            FurthestCandidateFrame::Restricted { start } => {
                let result = returned.take().expect("the restricted evaluation returned");
                let result = result.filter(|furthest| furthest >= start).map(|_| *start);
                frames.pop();
                returned = Some(result);
            }
        }
    }
    returned.expect("the root observation run returned")
}

/// [`furthest_candidate_start`] for the observations of a memoized evaluation, cached in them.
#[requires(true)]
#[ensures(true)]
fn nested_furthest_candidate_start(
    observations: &SyntaxDiagnosticObservations<'_>,
) -> Option<TokenLocation> {
    *observations
        .furthest_start
        .get_or_init(|| furthest_candidate_start(&observations.observations))
}

#[cfg(test)]
thread_local! {
    static RECOVERY_RANK_ORACLE: Cell<bool> = const { Cell::new(false) };
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn with_recovery_rank_oracle<R>(run: impl FnOnce() -> R) -> R {
    let previous = RECOVERY_RANK_ORACLE.with(|enabled| enabled.replace(true));
    let result = run();
    RECOVERY_RANK_ORACLE.with(|enabled| enabled.set(previous));
    result
}

/// The recovery frame ranks at `position` over every path in the root observations of a
/// parse, ordered by frame.
#[requires(true)]
#[expensive_ensures(ret.iter().enumerate().all(|(index, rank)| ret[..index].iter().all(|earlier| earlier.frame != rank.frame)))]
fn recovery_frame_ranks_at(
    observations: &[SyntaxDiagnosticObservation<'_>],
    position: TokenLocation,
) -> Vec<RecoveryFrameRank> {
    let ranks = rank::recovery_frame_ranks_at(observations, position);
    #[cfg(test)]
    if RECOVERY_RANK_ORACLE.with(Cell::get) {
        assert_eq!(
            ranks,
            recovery_frame_ranks_at_oracle(observations, position)
        );
    }
    ranks
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn recovery_frame_ranks_at_oracle(
    observations: &[SyntaxDiagnosticObservation<'_>],
    position: TokenLocation,
) -> Vec<RecoveryFrameRank> {
    let mut walk = SyntaxFrameRankWalk::new(position);
    walk.observations(observations, 0);
    let mut ranks = walk
        .ranks
        .into_iter()
        .map(|(frame, rank)| RecoveryFrameRank { frame, rank })
        .collect::<Vec<_>>();
    ranks.sort_by(|left, right| {
        (
            left.frame.instance.start,
            left.frame.instance.rule,
            left.rank,
        )
            .cmp(&(
                right.frame.instance.start,
                right.frame.instance.rule,
                right.rank,
            ))
    });
    ranks
}

/// The recovery frame ranks at one position, over every path in a tree of observations.
///
/// Memo hits share the observations of one evaluation between callers, so the tree is a
/// DAG. The walk descends into each evaluation once, at its first occurrence in parse order,
/// and gives its own frames their ranks there: the frames of its candidates above its caller,
/// and the frames between its caller and the point where it invoked a nested evaluation.
/// These ranks do not depend on the caller, and a later occurrence gives the same ranks at a
/// later place, so one visit gives every minimum. A later occurrence only gives the frames of
/// its own caller their ranks, from the smallest inner length of the evaluation.
///
/// The orders are the walk's discovery sequence: each candidate of a first visit, each later
/// occurrence of an evaluation, and each restore stack of a restricted region takes the next
/// number. The walk skips only the inside of a later occurrence, which gives no frame an
/// earlier first occurrence, so the discovery sequence lists the events that give ranks in
/// parse order. A later occurrence stands for its first candidate at the smallest inner
/// length, the only one there that gives a rank. So the orders compare exactly as the places
/// of those candidates among all expanded paths, and they stay below the number of
/// observations. A count of the expanded occurrences would grow with the number of paths,
/// which shared evaluations can make exponential in the number of observations.
#[cfg(test)]
#[invariant(true)]
struct SyntaxFrameRankWalk<'tokens> {
    position: TokenLocation,
    ranks: HashMap<SyntaxRuleFrame, SyntaxFrameRank>,
    next_order: usize,
    /// The smallest inner length of each evaluation visited, with the order of the candidate
    /// that gives it, by the address of its observations. The root observations keep every
    /// evaluation alive during the walk, so an address is not reused.
    min_inner: HashMap<*const SyntaxDiagnosticObservations<'tokens>, Option<SyntaxFrameRank>>,
}

#[cfg(test)]
#[expensive_invariant(self.ranks.values().all(|rank| rank.order < self.next_order))]
impl<'tokens> SyntaxFrameRankWalk<'tokens> {
    #[requires(true)]
    #[ensures(ret.ranks.is_empty() && ret.next_order == 0)]
    fn new(position: TokenLocation) -> Self {
        Self {
            position,
            ranks: HashMap::new(),
            next_order: 0,
            min_inner: HashMap::new(),
        }
    }

    #[requires(true)]
    #[ensures(ret == old(self.next_order) && self.next_order == ret + 1)]
    fn discover(&mut self) -> usize {
        let order = self.next_order;
        self.next_order += 1;
        order
    }

    #[requires(rank.order < self.next_order)]
    #[ensures(self.ranks.get(frame).is_some_and(|kept| *kept <= rank))]
    fn offer(&mut self, frame: &SyntaxRuleFrame, rank: SyntaxFrameRank) {
        self.ranks
            .entry(frame.clone())
            .and_modify(|kept| *kept = (*kept).min(rank))
            .or_insert(rank);
    }

    /// Walks a run of observations whose rule stacks extend a caller stack of `base` frames,
    /// and gives its smallest inner length above the caller.
    #[requires(true)]
    #[ensures(ret.is_none_or(|inner| old(self.next_order) <= inner.order && inner.order < self.next_order))]
    fn observations(
        &mut self,
        observations: &[SyntaxDiagnosticObservation<'tokens>],
        base: usize,
    ) -> Option<SyntaxFrameRank> {
        let mut min_inner = None::<SyntaxFrameRank>;
        let mut found = |inner: SyntaxFrameRank| {
            min_inner = Some(min_inner.map_or(inner, |current| current.min(inner)));
        };
        for observation in observations {
            match observation.as_data() {
                data!(SyntaxDiagnosticObservation::Candidate(error)) => {
                    if error.failure_location() != self.position {
                        continue;
                    }
                    let inner = error.active_rule_frame_count().saturating_sub(base);
                    found(self.offer_stack(error.active_rule_frames_inner_to_outer(), inner));
                }
                data!(SyntaxDiagnosticObservation::Nested(nested)) => {
                    let Some(inner) = self.nested(&nested.observations) else {
                        continue;
                    };
                    let path = nested.invoked_at.len().saturating_sub(base);
                    for (distance, frame) in
                        nested.invoked_at.inner_to_outer().take(path).enumerate()
                    {
                        let rank = SyntaxFrameRank {
                            rank: inner.rank + distance,
                            order: inner.order,
                        };
                        self.offer(frame, rank);
                    }
                    found(SyntaxFrameRank {
                        rank: inner.rank + path,
                        order: inner.order,
                    });
                }
                data!(SyntaxDiagnosticObservation::Restricted {
                    start,
                    observations: restricted,
                    restored_at,
                }) => {
                    if *start != self.position {
                        continue;
                    }
                    let Some(inner) = self.observations(restricted, base) else {
                        continue;
                    };
                    found(inner);
                    // The restore records the kept candidates again under its own rule stack.
                    let inner = restored_at.len().saturating_sub(base);
                    found(self.offer_stack(restored_at.inner_to_outer(), inner));
                }
                data!(SyntaxDiagnosticObservation::Preserved(_)) => {}
            }
        }
        min_inner
    }

    /// Discovers one occurrence with the rule stack `frames`, inner to outer, and offers its
    /// `inner` frames above the caller their distances.
    #[requires(true)]
    #[ensures(ret.rank == inner && ret.order == old(self.next_order))]
    fn offer_stack<'frame>(
        &mut self,
        frames: impl Iterator<Item = &'frame SyntaxRuleFrame>,
        inner: usize,
    ) -> SyntaxFrameRank {
        let order = self.discover();
        for (rank, frame) in frames.take(inner).enumerate() {
            self.offer(frame, SyntaxFrameRank { rank, order });
        }
        SyntaxFrameRank { rank: inner, order }
    }

    /// Walks the observations of a memoized evaluation at its first occurrence, and gives its
    /// smallest inner length at every occurrence: at a later one, with a new order.
    #[requires(true)]
    #[ensures(ret.is_none_or(|inner| inner.order < self.next_order))]
    fn nested(
        &mut self,
        observations: &Rc<SyntaxDiagnosticObservations<'tokens>>,
    ) -> Option<SyntaxFrameRank> {
        if nested_furthest_candidate_start(observations)
            .is_none_or(|furthest| furthest < self.position)
        {
            return None;
        }
        let key = Rc::as_ptr(observations);
        if let Some(min_inner) = self.min_inner.get(&key).copied() {
            return min_inner.map(|inner| SyntaxFrameRank {
                rank: inner.rank,
                order: self.discover(),
            });
        }
        let min_inner = self.observations(&observations.observations, observations.caller_rule_len);
        self.min_inner.insert(key, min_inner);
        min_inner
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{data, ensures, new, requires};
    use jbotci_dialect::parse_dialect_definition;
    use jbotci_morphology::{
        MorphologyOptions, WordLikeData, segment_words_with_modifiers,
        segment_words_with_modifiers_with_options_and_source_id,
    };
    use jbotci_tree::RecoveredFieldState;
    use std::{collections::BTreeMap, fmt::Write as _, fs, path::Path, rc::Rc, time::Duration};
    use vec1::Vec1;

    use crate::tree::{SyntaxRecoveryItem, SyntaxRecoveryItemData, WithFreeModifiers};

    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn replay_pending_meta_records_source_and_index() {
        let source = SyntaxDiagnosticObservationId::Strict {
            frame_id: NonZeroUsize::new(3).expect("nonzero frame id"),
        };
        let meta = ReplayPendingMeta::new(source, 7);
        assert_eq!(meta.source, source);
        assert_eq!(meta.index, 7);
        // In test builds the item carries the provenance; the `cfg(not(test))`
        // const assertion beside `ReplayPendingItem` pins the normal-build item
        // to one reference (8 bytes on 64-bit).
        assert_eq!(
            std::mem::size_of::<ReplayPendingItem<'_, 'static>>(),
            std::mem::size_of::<(
                &SyntaxDiagnosticObservation<'static>,
                SyntaxDiagnosticObservationId,
                usize,
            )>()
        );
    }

    /// Return an ordinal for synthetic state that has no token slice.
    #[requires(true)]
    #[ensures(ret.as_index() == index)]
    fn synthetic_location(index: usize) -> TokenLocation {
        TokenLocation::eof(index)
    }

    #[cfg(feature = "expensive_contracts")]
    #[requires(true)]
    #[ensures(true)]
    fn bare_token(text: &str, byte_start: usize, byte_end: usize) -> Token {
        use jbotci_morphology::{Phonemes, Word, WordKind};
        use jbotci_source::SourceSpan;
        let span = SourceSpan::new(None, byte_start, byte_end, byte_start, byte_end)
            .expect("ordered span");
        let phonemes = Phonemes::from_canonical(text.to_owned()).expect("cmavo phonemes");
        Token::bare(WordLike::bare(Word::from_kind(
            WordKind::Cmavo,
            phonemes,
            span,
        )))
    }

    #[cfg(feature = "expensive_contracts")]
    #[test]
    #[should_panic(expected = "Pre-condition of attach_bahe violated")]
    #[requires(true)]
    #[ensures(true)]
    fn attach_bahe_rejects_unordered_tokens() {
        let tokens = vec![bare_token("do", 3, 5), bare_token("mi", 0, 2)];
        let _ = attach_bahe(tokens);
    }

    #[cfg(feature = "expensive_contracts")]
    #[test]
    #[should_panic(expected = "Pre-condition of attach_indicators violated")]
    #[requires(true)]
    #[ensures(true)]
    fn attach_indicators_rejects_unordered_tokens() {
        let tokens = vec![bare_token("do", 3, 5), bare_token("mi", 0, 2)];
        let _ = attach_indicators(tokens);
    }

    #[requires(true)]
    #[ensures(ret.position() == Some(at))]
    pub(super) fn synthetic_failure(
        span: Span,
        message: &str,
        at: TokenLocation,
    ) -> SyntaxParseError<'static> {
        SyntaxParseError::custom(span, message.to_owned()).at_site(FailureSite::new(at, at))
    }

    const RECOVERY_ANCHOR_SNAPSHOT_PATH: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/recovery-anchor-metadata.snapshot.txt"
    );

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn terminal_success_and_failure_report_the_same_full_token_span() {
        // #1176: drive one terminal parser at an emphasized token and one
        // at an indicated token, once matching and once not. Both outcomes
        // must trace the token's full span, not its core-word span.
        use super::parser_core::{Input, Parser};
        use super::tokens::{cmavo, spanned_tokens};
        // (source, terminal that matches, terminal that does not, full span)
        for (source, matching, other, full) in [
            ("ba'e mi", Cmavo::Mi, Cmavo::Ko, 0..7usize),
            ("mi ui", Cmavo::Mi, Cmavo::Ko, 0..5usize),
        ] {
            let words = syntax_tokens(&segment_words_with_modifiers(source).unwrap());
            let tokens = spanned_tokens(&words);
            let eoi = SimpleSpan::from(
                tokens.last().map_or(0, |token| token.span.end)
                    ..tokens.last().map_or(0, |token| token.span.end),
            );
            let options = ParseOptions::default().with_trace_options(crate::TraceOptions::enabled(
                TraceLevel::Primitives,
                None,
                jbotci_diagnostics::TracePhase::Syntax,
                100,
            ));
            let mut spans = Vec::new();
            let mut token_spans = Vec::new();
            for terminal in [matching, other] {
                let mut state = ParserState::new(&words, &options);
                let _ = cmavo(terminal)
                    .parse_with_state(tokens.as_slice().split_spanned(eoi), &mut state)
                    .into_result();
                let trace = state.finish().trace.expect("traced parse reports events");
                let event = trace
                    .events
                    .iter()
                    .find(|event| {
                        matches!(
                            event.kind,
                            TraceEventKind::TerminalSuccess | TraceEventKind::TerminalFailure
                        )
                    })
                    .expect("the terminal parser traces its outcome");
                spans.push(event.byte_start..event.byte_end);
                let token_event = trace
                    .events
                    .iter()
                    .find(|event| event.kind == TraceEventKind::Token)
                    .expect("reading the token traces a Token event");
                token_spans.push(token_event.byte_start..token_event.byte_end);
            }
            assert_eq!(spans[0], full, "{source}: terminal success span");
            assert_eq!(spans[1], full, "{source}: terminal failure span");
            assert_eq!(spans[0], spans[1], "{source}: success and failure agree");
            assert_eq!(
                token_spans,
                vec![full.clone(), full],
                "{source}: Token events report the full token span"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_location_offsets_use_full_token_spans() {
        // #1174: a location's byte offset is the full span start of its
        // token, including a leading `ba'e` and a trailing indicator, so it
        // can be compared with error and trace spans. On the core-word
        // offsets this reported `le` (14) instead of `ba'e` (9), and the
        // end-of-input offset after `klama ui` was the core end (8)
        // instead of the full end (11).
        let words = segment_words_with_modifiers("mi viska ba'e le ku").unwrap();
        let tokens = syntax_tokens(&words);
        let state = ParserState::new(&tokens, &ParseOptions::default());
        assert_eq!(state.byte_offset_for_location(synthetic_location(2)), 9);
        assert_eq!(
            state.byte_offset_for_location(synthetic_location(2)),
            tokens::word_byte_range(&tokens[2])
                .map(|range| range.start)
                .unwrap()
        );
        let words = segment_words_with_modifiers("mi klama ui").unwrap();
        let tokens = syntax_tokens(&words);
        let state = ParserState::new(&tokens, &ParseOptions::default());
        assert_eq!(state.byte_offset_for_location(synthetic_location(1)), 3);
        assert_eq!(state.byte_offset_for_location(synthetic_location(2)), 11);
        assert_eq!(
            state.byte_offset_for_location(synthetic_location(2)),
            tokens::word_byte_range(&tokens[1])
                .map(|range| range.end)
                .unwrap()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn token_cmavo_caches_both_known_cmavo_and_non_cmavo_results() {
        let words = segment_words_with_modifiers("mi klama").unwrap();
        let options = ParseOptions::default();
        let tokens = syntax_tokens(&words);
        assert_eq!(tokens.len(), 2);
        let mut state = ParserState::new(&tokens, &options);
        for (index, (token, expected)) in tokens.iter().zip([Some(Cmavo::Mi), None]).enumerate() {
            assert!(!state.cmavo_cache.contains_key(&token.identity()));
            assert_eq!(state.token_cmavo(token), expected);
            assert_eq!(state.cmavo_cache.get(&token.identity()), Some(&expected));
            assert_eq!(state.cmavo_cache.len(), index + 1);
            assert_eq!(state.token_cmavo(token), expected);
            assert_eq!(state.cmavo_cache.len(), index + 1);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reachability_filter_observability_guards_are_explicit() {
        let ordinary = ParseOptions::default();
        assert!(recovery_reachability_filter_enabled(&ordinary, None));

        let traced = ordinary
            .clone()
            .with_trace_options(crate::TraceOptions::enabled(
                TraceLevel::Top,
                None,
                TracePhase::Syntax,
                1,
            ));
        assert!(!recovery_reachability_filter_enabled(&traced, None));

        let deadline = Some(ContinuationTimeLimit::new(Duration::from_secs(1)));
        assert!(!recovery_reachability_filter_enabled(&ordinary, deadline));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn finish_distinguishes_untracked_from_tracked_states() {
        // #1089: an untracked finish carries no checkpoints, and a tracked
        // finish carries some (possibly none recorded yet). Collapsing the
        // two is what let an untracked failure reach recovery.
        let words = segment_words_with_modifiers("mi klama").unwrap();
        let options = ParseOptions::default();
        let tokens = syntax_tokens(&words);

        let untracked = ParserState::new(&tokens, &options).finish();
        assert!(untracked.recovery_checkpoints.is_none());

        let mut tracked = ParserState::new_with_recovery_branches(&tokens, &options).finish();
        assert!(tracked.recovery_checkpoints.is_some());
        let _ = tracked.tracked_recovery_checkpoints();
        assert!(tracked.recovery_checkpoints.is_none());
    }

    #[cfg(feature = "expensive_contracts")]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_directive_sensitive_frame_is_rejected() {
        // The ParserState expensive invariant states the directive-trial
        // rule in release contract builds: marking a strict frame
        // directive-sensitive must be rejected, while the same mark inside
        // a recovery trial is accepted.
        let mut strict = ParserState::new(&[], &ParseOptions::default());
        let rejected = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            strict.begin_syntax_memo_rule_frame();
            strict.mark_syntax_memo_rule_directive_sensitive();
            let _ = strict.syntax_memo_context();
        }));
        assert!(
            rejected.is_err(),
            "a directive-sensitive frame without a trial must be rejected"
        );

        let (mut trial, _store) = boundary_recovery_test_state();
        trial.begin_syntax_memo_rule_frame();
        trial.mark_syntax_memo_rule_directive_sensitive();
        assert!(
            trial
                .syntax_memo_rule_frames
                .last()
                .is_some_and(|frame| frame.sensitivity == SyntaxMemoSensitivity::RecoveryDirective)
        );
        let _ = trial.syntax_memo_context();
        trial.finish_syntax_memo_rule_frame();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_memo_rule_entry_names_enter_recursion_and_stop() {
        // #1168: entry, recursion, and a stop are three named outcomes of
        // entering a memo rule; a stopped entry is not recursion and must
        // never be traced as an in-progress replay.
        let words = segment_words_with_modifiers("mi klama").expect("valid morphology");
        let tokens = syntax_tokens(&words);

        let mut strict = ParserState::new(&tokens, &ParseOptions::default());
        strict.begin_syntax_memo_rule_frame();
        let context = strict.syntax_memo_context();
        assert_eq!(
            strict.enter_syntax_memo_rule("example_rule", TokenLocation::eof(0), context),
            SyntaxMemoRuleEntry::Entered
        );
        assert_eq!(
            strict.enter_syntax_memo_rule("example_rule", TokenLocation::eof(0), context),
            SyntaxMemoRuleEntry::AlreadyInProgress
        );
        strict.exit_syntax_memo_rule("example_rule", TokenLocation::eof(0), context);
        strict.finish_syntax_memo_rule_frame();

        let source = jbotci_interrupt::CancellationSource::new();
        let token = source.token();
        source.cancel();
        let cancelled_options = ParseOptions::default().with_cancellation(&token);
        let mut cancelled = ParserState::new(&tokens, &cancelled_options);
        cancelled.begin_syntax_memo_rule_frame();
        let context = cancelled.syntax_memo_context();
        assert_eq!(
            cancelled.enter_syntax_memo_rule("example_rule", TokenLocation::eof(0), context),
            SyntaxMemoRuleEntry::Stopped
        );
        cancelled.finish_syntax_memo_rule_frame();

        let deadline = ContinuationTimeLimit::new(Duration::from_nanos(1));
        let mut timed = ParserState::new_for_expected_continuations(
            &tokens,
            &ParseOptions::default(),
            CompletionCut::new(tokens.len()),
            Some(deadline),
        );
        timed.begin_syntax_memo_rule_frame();
        let context = timed.syntax_memo_context();
        assert_eq!(
            timed.enter_syntax_memo_rule("example_rule", TokenLocation::eof(0), context),
            SyntaxMemoRuleEntry::Stopped
        );
        timed.finish_syntax_memo_rule_frame();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn traced_deadline_attempt_marks_no_in_progress_replay() {
        // #1168: with the continuation deadline already exhausted, every
        // rule entry of the tracked attempt is a stop, so the attempt's
        // trace contains no in-progress replay event.
        let traced_options = ParseOptions::default().with_trace_options(
            crate::TraceOptions::enabled(crate::TraceLevel::Top, None, TracePhase::Syntax, 100_000),
        );
        let words = segment_words_with_modifiers("mi klama").expect("valid morphology");
        let (tokens, cut) = prepare_continuation_tokens(&words);
        let deadline = ContinuationTimeLimit::new(Duration::from_nanos(1));
        while !deadline.exhausted() {
            std::hint::spin_loop();
        }
        reset_rule_enter_stopped_returns();
        let attempt = generated::generated_model::
            parse_text_detailed_tracked_attempt_for_expected_continuations(
                &tokens,
                &traced_options,
                cut,
                Some(deadline),
            );
        let stopped = take_rule_enter_stopped_returns();
        assert!(
            stopped > 0,
            "the deadline attempt must exercise the Stopped arm in rule_enter"
        );
        assert!(attempt.result.is_err());
        let trace = attempt
            .trace
            .as_ref()
            .expect("the traced attempt reports its events");
        assert!(
            !trace.events.iter().any(|event| {
                event.kind == TraceEventKind::ConstructReplayed
                    && event.replay.as_ref().map(|replay| replay.outcome)
                        == Some(TraceReplayOutcome::InProgress)
            }),
            "a deadline stop is not an in-progress replay"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn completion_cut_collects_both_locations_and_only_one_is_a_sentinel() {
        use parser_core::{Input, Parser};

        let options = issue_1180_test_options();
        let words = segment_words_with_modifiers("mi klama ba'e").unwrap();
        let (tokens, cut) = prepare_continuation_tokens(&words);
        let spanned = tokens::spanned_tokens(&tokens);
        let cut_byte = spanned.last().unwrap().span.start;
        let mut state = ParserState::new_for_expected_continuations(&tokens, &options, cut, None);
        parser_core::custom(|input| {
            for index in 0..cut.sentinel().as_index() {
                assert_eq!(
                    input.position(),
                    TokenLocation::at_index(index, tokens.len())
                );
                assert!(!cut.contains(input.position()));
                assert!(!input.next_is_continuation_sentinel());
                assert!(input.next().is_some());
            }
            assert_ne!(cut.sentinel(), cut.eof());
            assert_eq!(input.position(), cut.sentinel());
            assert!(cut.contains(input.position()));
            assert!(input.next_is_continuation_sentinel());
            assert!(input.next().is_some());
            assert_eq!(input.position(), cut.eof());
            assert!(cut.contains(input.position()));
            assert!(!input.next_is_continuation_sentinel());
            assert!(input.next().is_none());
            Ok(())
        })
        .parse_with_state(
            spanned
                .as_slice()
                .split_spanned(SimpleSpan::from(cut_byte..cut_byte)),
            &mut state,
        )
        .into_result()
        .unwrap();

        // Equal source spans must not pull earlier tokens into the cut.
        for index in 0..=tokens.len() {
            let at = TokenLocation::at_index(index, tokens.len());
            let error = SyntaxParseError::expected(
                SimpleSpan::from(cut_byte..cut_byte),
                vec![new!(crate::SyntaxExpectedToken::Named(format!(
                    "token {index}"
                )))],
            )
            .at_site(FailureSite::new(at, at));
            state.record_diagnostic_candidate(error);
        }
        assert_eq!(
            state
                .continuation_diagnostic_candidates
                .iter()
                .map(SyntaxParseError::failure_location)
                .collect::<Vec<_>>(),
            [cut.sentinel(), cut.eof()],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn descriptor_completion_replay_returns_expectations_at_eof() {
        use generated::generated_model::parse_text_detailed_tracked_attempt_for_expected_continuations;

        let words = jbotci_morphology::segment_words_with_modifiers_recovered("mi klama le bar")
            .into_data()
            .words;
        let (tokens, cut) = prepare_continuation_tokens(&words);
        let options = issue_1180_test_options();
        let parser_tokens = tokens::spanned_tokens(&tokens);
        let Err(failure) = parse_text_detailed_tracked_attempt_for_expected_continuations(
            &tokens, &options, cut, None,
        )
        .into_data()
        .result
        else {
            panic!("CMEVLA cannot fill the description tail");
        };
        let descriptor_start = TokenLocation::at_index(2, tokens.len());
        let bar = TokenLocation::at_index(3, tokens.len());
        assert_eq!(failure.reported_location, bar);
        assert_eq!(cut.sentinel().as_index(), 4);
        assert_eq!(cut.eof().as_index(), 5);

        let directive = select_final_recovery_directives(&tokens, &failure, 0)
            .into_iter()
            .find(|directive| directive.instance.rule == "descriptor_with_gadri_sumti")
            .expect("the strict attempt records the description checkpoint");
        assert_eq!(directive.instance.start, descriptor_start);
        assert_eq!(directive.fail_token_index, bar);
        assert_eq!(directive.resume_target, ResumeTarget::Return);
        assert_eq!(directive.resume_token_index, cut.eof());

        let directives = [directive];
        let replay = replay_winning_continuation_attempt(
            SyntaxParseEntry::Text,
            &tokens,
            &parser_tokens,
            None,
            &options,
            &directives,
            cut,
            None,
        )
        .into_data();
        assert!(replay.result.is_ok());
        assert_eq!(replay.unconsumed_directives, 0);
        assert_eq!(replay.effective_fail_token_indices, [bar]);
        assert_eq!(replay.recovery_directives, directives);
        assert!(!replay.continuation_expectations.is_empty());
        assert_eq!(
            expected_continuations(&words, &options, None).unwrap(),
            replay.continuation_expectations,
        );
        assert_eq!(
            replay_winning_continuation_success_expectations(
                SyntaxParseEntry::Text,
                &tokens,
                &parser_tokens,
                None,
                &options,
                &directives,
                0,
                &[descriptor_start],
                cut,
                None,
            ),
            None,
        );

        // Replay compares each exact location even when both are at the cut.
        let at_sentinel = failure.with_data(data! {
            reported_location: cut.sentinel(),
            recovery_location: cut.sentinel(),
        });
        let matching = at_sentinel.clone();
        assert!(continuation_replay_failure_matches(
            &matching,
            &at_sentinel,
            cut
        ));
        let reported_at_eof = matching.with_data(data! { reported_location: cut.eof() });
        assert!(!continuation_replay_failure_matches(
            &reported_at_eof,
            &at_sentinel,
            cut
        ));
        let recovery_at_eof = reported_at_eof.with_data(data! {
            reported_location: cut.sentinel(),
            recovery_location: cut.eof(),
        });
        assert!(!continuation_replay_failure_matches(
            &recovery_at_eof,
            &at_sentinel,
            cut
        ));
    }

    #[requires(true)]
    #[ensures(ret.0.recovery_trial.as_ref().is_some_and(|trial| trial.directives.len() == 1))]
    fn boundary_recovery_test_state() -> (
        ParserState<'static>,
        Rc<RefCell<SyntaxRecoveryMemoStore<'static>>>,
    ) {
        let source = "mi zo'u do .i mi klama";
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let directive = RecoveryDirective::new(
            RuleInstance::new("owner", synthetic_location(0)),
            synthetic_location(3),
            synthetic_location(3),
            ResumeTarget::Field { step: 2 },
            0,
            SyntaxError::NotImplemented,
        )
        .into_boundary_resync(TokenLocation::eof(0));
        let mut session = SyntaxRecoveryMemoSession::new();
        let trial = session.begin_trial(SyntaxMemoGrade::Full);
        let store = Rc::clone(&trial.store);
        (
            ParserState::new_with_recovery(
                &tokens,
                Some(&IndexedSource::borrowed(source)),
                &ParseOptions::default(),
                &[directive],
                trial,
                None,
                None,
            ),
            store,
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn memo_success_for_test(
        start_location: TokenLocation,
        end_location: TokenLocation,
        node: &Rc<SyntaxRuleObservationNode>,
    ) -> SyntaxMemoSuccess<'static> {
        new!(SyntaxMemoSuccess {
            history_serial: 0,
            start_location,
            end_location,
            observed_failure_upper_bound: end_location,
            recovery_index: 0,
            consumed_recovery_directives: 0,
            effective_fail_token_indices: Vec::new(),
            value: SyntaxMemoValue::from_shared(Rc::new(())),
            side_effects: SyntaxMemoSideEffects {
                warnings: WarningSegment::from_vec(Vec::new()),
                accepted_construction_trace: MemoAcceptedConstructionTrace::default(),
                recovery_checkpoint_observations: None,
                caller_rules: SharedStack::empty(),
                diagnostic_observations: None,
            },
            rule_observation_node: Some(Rc::clone(node)),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn memo_failure_for_test(
        start_location: TokenLocation,
        end_location: TokenLocation,
        node: &Rc<SyntaxRuleObservationNode>,
    ) -> SyntaxMemoFailure<'static> {
        new!(SyntaxMemoFailure {
            history_serial: 0,
            start_location,
            end_location,
            observed_failure_upper_bound: end_location,
            exit_location: end_location,
            caller_rules: SharedStack::empty(),
            error: synthetic_failure((1..2).into(), "newest memo", start_location),
            recovery_checkpoint_observations: None,
            diagnostic_observations: None,
            rule_observation_node: Some(Rc::clone(node)),
        })
    }

    #[requires(true)]
    #[ensures(ret.recovery_trial.is_some())]
    fn state_with_newer_ineligible_memos() -> ParserState<'static> {
        let (mut state, store) = boundary_recovery_test_state();
        let node = Rc::new(new!(SyntaxRuleObservationNode {
            id: SyntaxRuleObservationNodeId(NonZeroUsize::MIN),
            observation: RuleInstance::new("shared", synthetic_location(1)),
            observed_bounds: RuleObservationBounds::new(
                synthetic_location(1),
                synthetic_location(1),
            ),
            children: SyntaxRuleObservationChildren::from_vec(Vec::new()),
        }));
        let instance = RuleInstance::new("shared", synthetic_location(1));
        let mut shared = SyntaxSharedMemoTable::default();
        shared.insensitive_successes.insert(
            instance,
            memo_success_for_test(synthetic_location(1), synthetic_location(2), &node),
        );
        shared.insensitive_failures.insert(
            instance,
            memo_failure_for_test(synthetic_location(1), synthetic_location(2), &node),
        );
        state
            .recovery_trial
            .as_mut()
            .expect("the test state is a recovery trial")
            .memo_trial
            .shared_view = SyntaxSharedMemoView::Full(Rc::new(shared));
        store.borrow_mut().insensitive_successes.insert(
            instance,
            memo_success_for_test(synthetic_location(1), synthetic_location(4), &node),
        );
        store.borrow_mut().insensitive_failures.insert(
            instance,
            memo_failure_for_test(synthetic_location(1), synthetic_location(4), &node),
        );
        let trial = state
            .recovery_trial
            .as_mut()
            .expect("the test state is a recovery trial");
        trial.consumed_directives = 1;
        trial
            .effective_fail_token_indices
            .push(TokenLocation::eof(0));
        trial.abandoned_ranges.push(BoundaryAbandonedRange::new(
            synthetic_location(2),
            synthetic_location(3),
        ));
        state.begin_syntax_memo_rule_frame();
        state
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn success_lookup_does_not_fall_back_to_an_older_shared_entry() {
        let mut state = state_with_newer_ineligible_memos();
        let context = state.syntax_memo_context();
        assert!(
            state
                .syntax_memo_success("shared", synthetic_location(1), context)
                .is_none()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn failure_lookup_does_not_fall_back_to_an_older_shared_entry() {
        let mut state = state_with_newer_ineligible_memos();
        let context = state.syntax_memo_context();
        assert!(
            state
                .syntax_memo_failure("shared", synthetic_location(1), context)
                .is_none()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recognition_history_reconstructs_prefixes_and_discards_the_tail() {
        let directive = |rule: &'static str, index| {
            RecoveryDirective::new(
                RuleInstance::new(rule, synthetic_location(index)),
                synthetic_location(index),
                synthetic_location(index),
                ResumeTarget::Field { step: 0 },
                0,
                SyntaxError::NotImplemented,
            )
        };
        let first = directive("first", 0);
        let second = directive("second", 1);
        let saved_second = directive("saved second", 10);
        let third = directive("third", 2);
        let current = vec![first.clone(), second.clone(), third.clone()];
        let mut session =
            generated::generated_model::GeneratedRecoveryParseSession::new_with_continuation_time_limit(
                SyntaxParseEntry::Text,
                None,
            );
        session.queue_recognition_only(&current[..1]);
        session.queue_recognition_only(&[first.clone(), saved_second.clone()]);
        session.queue_recognition_only(&current);
        session.discard_current_recognition_only(&current);

        let first_history = session.pop_recognition_only().expect("first queued trial");
        assert_eq!(first_history.directives_from(&current), current[..1]);
        let second_history = session.pop_recognition_only().expect("second queued trial");
        assert_eq!(
            second_history.directives_from(&current),
            [first.clone(), saved_second.clone()]
        );
        assert_ne!(second_history.directives_from(&current), current[..2]);
        assert!(session.pop_recognition_only().is_none());

        session.queue_recognition_only(&current);
        session.clear_memo();
        assert!(session.pop_recognition_only().is_none());
    }

    /// The frame ranks with each order replaced by its place among the distinct orders. Only
    /// comparisons of orders are meaningful, and the walk numbers a memo hit with one order
    /// where the parse without memo lookups numbers each of its candidates.
    #[requires(true)]
    #[ensures(ret.len() == ranks.len())]
    fn order_ranked_frame_ranks(
        ranks: &[RecoveryFrameRank],
    ) -> Vec<(SyntaxRuleFrame, usize, usize)> {
        let orders = ranks
            .iter()
            .map(|rank| rank.rank.order)
            .collect::<std::collections::BTreeSet<_>>()
            .into_iter()
            .collect::<Vec<_>>();
        ranks
            .iter()
            .map(|rank| {
                let place = orders
                    .binary_search(&rank.rank.order)
                    .expect("every order is listed");
                (rank.frame.clone(), rank.rank.rank, place)
            })
            .collect()
    }

    /// A compact shared graph: evaluation `N0` holds one candidate, and each `N(k+1)` holds two
    /// replays of `N(k)`. `N64` has 65 evaluations and 2^64 expanded occurrences of the
    /// candidate, so counting occurrences overflows `usize`. The walk visits each evaluation
    /// once and numbers its discoveries, so its orders stay small (#979 review).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_frame_ranks_stay_bounded_on_a_compact_shared_graph() {
        const LEVELS: usize = 65;
        let frame = |rule: &'static str, byte_start: usize| {
            SyntaxRuleFrame::new(
                RuleInstance::new(rule, synthetic_location(byte_start)),
                false,
            )
        };
        let observations = |id: usize, observations: Vec<SyntaxDiagnosticObservation<'static>>| {
            Rc::new(new!(SyntaxDiagnosticObservations {
                id: SyntaxDiagnosticObservationId::Strict {
                    frame_id: NonZeroUsize::new(id).unwrap(),
                },
                caller_rule_len: 0,
                observations: SyntaxDiagnosticObservationRun::from_vec(observations),
                furthest_start: std::cell::OnceCell::new(),
            }))
        };
        let candidate = synthetic_failure((8..8).into(), "deep", synthetic_location(8))
            .with_active_rule_contexts(
                SharedStack::empty()
                    .pushed(frame("outer", 0))
                    .pushed(frame("inner", 4)),
            );
        let mut level = observations(
            1,
            vec![new!(SyntaxDiagnosticObservation::Candidate(candidate))],
        );
        for index in 1..LEVELS {
            let caller = frame(["even", "odd"][index % 2], index);
            let replay = |at: SyntaxRuleFrame| {
                new!(SyntaxDiagnosticObservation::Nested(new!(
                    SyntaxDiagnosticReplay {
                        observations: Rc::clone(&level),
                        invoked_at: new!(RulePath::Chain(SharedStack::empty().pushed(at))),
                    }
                )))
            };
            let first = replay(caller.clone());
            let second = replay(frame("other", index));
            level = observations(index + 1, vec![first, second]);
        }
        let root = [new!(SyntaxDiagnosticObservation::Nested(new!(
            SyntaxDiagnosticReplay {
                observations: level,
                invoked_at: RulePath::empty(),
            }
        )))];
        let ranks = recovery_frame_ranks_at(&root, synthetic_location(8));
        let rank_of = |rule: &str, byte_start: usize| {
            ranks
                .iter()
                .find(|rank| {
                    rank.frame.rule() == rule
                        && rank.frame.instance.start == synthetic_location(byte_start)
                })
                .map(|rank| (rank.rank.rank, rank.rank.order))
        };
        assert_eq!(ranks.len(), 2 + 2 * (LEVELS - 1));
        assert_eq!(rank_of("inner", 4), Some((0, 0)));
        assert_eq!(rank_of("outer", 0), Some((1, 0)));
        // The walk discovers the candidate first (order 0). Each level adds one frame above
        // it. The first replay at level `index` reaches that discovery, and the second one is
        // a later occurrence, which the walk discovers as order `index`.
        for index in 1..LEVELS {
            let caller = ["even", "odd"][index % 2];
            assert_eq!(
                rank_of(caller, index),
                Some((index + 1, 0)),
                "{caller} {index}"
            );
            assert_eq!(
                rank_of("other", index),
                Some((index + 1, index)),
                "other {index}"
            );
        }
    }

    /// Evaluates the memoized rule `shared` under the caller frames `caller`, or replays its
    /// memo when it has one. `shared` records two failures at byte 8, with different inner
    /// rule stacks.
    #[requires(true)]
    #[ensures(true)]
    fn evaluate_shared_rule(state: &mut ParserState<'_>, caller: &[(&'static str, usize)]) {
        for (rule, start) in caller {
            state.push_syntax_rule(RuleInstance::new(rule, synthetic_location(*start)));
        }
        state.begin_syntax_memo_rule_frame();
        let context = state.syntax_memo_context();
        if let Some(hit) =
            state.syntax_memo_failure("shared", TokenLocation::eof(0), context.clone())
        {
            state.replay_syntax_diagnostic_observations(
                hit.diagnostic_observations.as_ref(),
                &hit.caller_rules,
            );
        } else {
            state.push_syntax_rule(RuleInstance::new("shared", synthetic_location(4)));
            state.push_syntax_rule(RuleInstance::new("inner", synthetic_location(6)));
            let deep = synthetic_failure((8..8).into(), "deep", synthetic_location(8));
            state.record_diagnostic_candidate(deep);
            state.pop_syntax_rule();
            let shallow = synthetic_failure((8..8).into(), "shallow", synthetic_location(8));
            state.record_diagnostic_candidate(shallow.clone());
            state.pop_syntax_rule();
            state.store_syntax_memo_failure(
                "shared",
                TokenLocation::eof(0),
                context,
                new!(Failure::Report(shallow)),
                TokenLocation::eof(0),
            );
        }
        state.finish_syntax_memo_rule_frame();
        for _ in caller {
            state.pop_syntax_rule();
        }
    }

    /// Two evaluation orders of the same callers give the same recovery frame ranks, and they
    /// equal the ranks of evaluating the rule under each caller (#979). The order of the
    /// candidates that give a rank follows the order of the callers, with and without memo
    /// lookups.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_frame_ranks_are_the_same_for_both_evaluation_orders() {
        let first: &[(&'static str, usize)] = &[("text", 0), ("first", 0), ("first_inner", 2)];
        let second: &[(&'static str, usize)] = &[("text", 0), ("second", 1)];
        let ranks = |order: [&[(&'static str, usize)]; 2], memo: bool| {
            let run = || {
                let mut state = ParserState::new(&[], &ParseOptions::default());
                for caller in order {
                    evaluate_shared_rule(&mut state, caller);
                }
                state.recovery_frame_ranks()
            };
            if memo {
                run()
            } else {
                without_syntax_memo_lookups(run)
            }
        };
        let forward = ranks([first, second], true);
        let backward = ranks([second, first], true);
        assert_eq!(forward.0, Some(synthetic_location(8)));
        assert_eq!(backward.0, Some(synthetic_location(8)));
        let forward = order_ranked_frame_ranks(&forward.1);
        let backward = order_ranked_frame_ranks(&backward.1);
        assert_eq!(
            forward,
            order_ranked_frame_ranks(&ranks([first, second], false).1)
        );
        assert_eq!(
            backward,
            order_ranked_frame_ranks(&ranks([second, first], false).1)
        );
        let rank_of = |ranks: &[(SyntaxRuleFrame, usize, usize)], rule: &str| {
            ranks
                .iter()
                .find(|(frame, _, _)| frame.rule() == rule)
                .map(|(_, rank, order)| (*rank, *order))
        };
        // Each evaluation records `deep`, then `shallow`. The orders, ranked, are those of
        // `deep` and `shallow` under the first caller (0 and 1), then of `shallow` under the
        // second caller (2), whose `deep` gives no frame a rank.
        for (rule, forward_rank, backward_rank) in [
            ("inner", (0, 0), (0, 0)),
            ("shared", (0, 1), (0, 1)),
            ("first_inner", (1, 1), (1, 2)),
            ("first", (2, 1), (2, 2)),
            ("second", (1, 2), (1, 1)),
            ("text", (2, 2), (2, 1)),
        ] {
            assert_eq!(rank_of(&forward, rule), Some(forward_rank), "{rule}");
            assert_eq!(rank_of(&backward, rule), Some(backward_rank), "{rule}");
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn differential_sources() -> Vec<String> {
        let mut sources = [
            "lo nu mi klama lo nu do citka lo kei kei ku ku cu",
            "lo nu mi klama lo kei ku cu",
            "lo nu mi klama lo kei cu",
            "lo nu lo kei cu",
            "lo nu broda lo kei ku cu",
            "lo nu broda lo kei ku cu broda",
            "lo nu mi klama lo nu do citka lo kei kei ku ku cu broda",
            "mi djuno lo du'u lo nu do klama lo kei cu",
            "lo nu mi klama lo vau kei ku cu",
            "lo broda be lo be'o ku cu",
            "lo nu lo nu lo nu mi klama lo kei kei kei cu",
            "lo nu mi klama lo kei ku ku cu",
            "le nu do citka le kei cu xamgu mi le",
            "mi nelci lo nu lo kei .i lo nu do citka lo kei cu",
            "mi klama lo nu do citka lo nu ku ku vau lo",
            "mi viska lo nu lo nu lo nu broda kei ku kei ku kei lo be",
            "ko'a .e lo nu mi klama be lo nu lo zarci bei kei",
            "mi klama lo nu lo nu mi ku kei do noi lo nu ku",
            "lo nu lo nu lo nu lo nu mi ku ku ku ku ku ku ku ku",
            "mi ku i do ku i mi klama",
            "le ku do",
            "mi ku .i do klama lo .i mi ku .i lo nu broda lo kei ku cu .i mi ku",
            "lo nu mi klama lo kei ku cu .i mi ku .i lo broda be lo be'o ku cu .i do ku",
            "mi ku .i mi klama .e ku .i do citka lo .i mi .e ku .i mi ku",
            "mi klama .e ku .i mi .e ku .i do .e ku klama .i mi ku",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        sources.push("mi klama ".to_owned() + &"lo nu ".repeat(16) + "mi ku");
        sources.push("lo nu ".repeat(16));
        sources.push("lo ".repeat(16));
        sources.push("mi ku .i ".repeat(14) + "mukti lo nu");
        sources.push("mi klama lo zarci .i mi ku .i ".repeat(5) + "mi klama");
        sources
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovered_debug_result(source: &str) -> (String, String, String) {
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let recovered = crate::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
        .expect("an uninterrupted recovered parse returns a result");
        (
            format!("{:?}", recovered.parse_tree),
            format!("{:?}", recovered.errors),
            format!("{:?}", recovered.warnings),
        )
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_memo_lookups_preserve_output_on_all_differential_inputs() {
        run_on_fixture_worker_stack(|| {
            for source in differential_sources() {
                let shared = recovered_debug_result(&source);
                let cold = without_shared_memo_lookups(|| recovered_debug_result(&source));
                assert_eq!(shared, cold, "{source}");
            }
        });
    }

    /// Asserts that the recovery frame ranks and the recovery claims of the memoized parse
    /// equal those of the reference parse without memo lookups, where every caller evaluates
    /// each rule itself (#979). The reference is exponential in the worst case, so it suits
    /// only short texts.
    #[requires(true)]
    #[ensures(true)]
    fn assert_recovery_claims_match_reference(sources: &'static [&'static str]) {
        run_on_fixture_worker_stack(move || {
            for source in sources {
                let words = segment_words_with_modifiers(source).unwrap();
                let tokens = syntax_tokens(&words);
                let options = ParseOptions::default();
                let claims = || {
                    let attempt = generated::generated_model::parse_entry_detailed_tracked_attempt(
                        SyntaxParseEntry::Text,
                        &tokens,
                        &options,
                    );
                    let data!(GeneratedParsedTextDetailedAttempt { result, .. }) =
                        attempt.into_data();
                    let Err(failure) = result else {
                        panic!("the text has a syntax error");
                    };
                    let scan = RecoveryTokenScan::new(&tokens);
                    let directives =
                        select_recovery_directives(&tokens, &scan, &failure, &options, 0)
                            .into_iter()
                            .map(|directive| format!("{directive:?}"))
                            .collect::<Vec<_>>();
                    (
                        failure.recovery_location,
                        order_ranked_frame_ranks(&failure.frame_ranks),
                        directives,
                    )
                };
                let memoized = claims();
                let reference = without_syntax_memo_lookups(claims);
                assert_eq!(memoized, reference, "{source}");
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_claims_do_not_depend_on_memo_replay() {
        assert_recovery_claims_match_reference(&[
            "just use pe",
            "a very, very simple game",
            "mi broda .e pu ke do brode ke'e",
            "mi brodi jai ga broda gi brode be ku",
        ]);
    }

    /// The same check on texts whose reference parse takes seconds to minutes. Run it with
    /// `--ignored` after a change to memoization or to the recovery frame ranks.
    #[test]
    #[ignore = "the reference parse without memo lookups takes minutes"]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_claims_do_not_depend_on_memo_replay_on_longer_texts() {
        assert_recovery_claims_match_reference(&[
            "mi ku i do",
            "xaceru",
            "ro can be no",
            "mi pu su'i ba broda",
            "fa je fe ge broda gi brode",
        ]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_frame_ranks_match_old_walk_on_differential_inputs() {
        let mut sources = [
            "lo nu mi klama lo nu do citka lo kei kei ku ku cu",
            "lo nu mi klama lo kei ku cu",
            "lo nu mi klama lo kei cu",
            "lo nu lo kei cu",
            "lo nu broda lo kei ku cu",
            "lo nu broda lo kei ku cu broda",
            "lo nu mi klama lo nu do citka lo kei kei ku ku cu broda",
            "mi djuno lo du'u lo nu do klama lo kei cu",
            "lo nu mi klama lo vau kei ku cu",
            "lo broda be lo be'o ku cu",
            "lo nu lo nu lo nu mi klama lo kei kei kei cu",
            "lo nu mi klama lo kei ku ku cu",
            "le nu do citka le kei cu xamgu mi le",
            "mi nelci lo nu lo kei .i lo nu do citka lo kei cu",
            "mi klama lo nu do citka lo nu ku ku vau lo",
            "mi viska lo nu lo nu lo nu broda kei ku kei ku kei lo be",
            "ko'a .e lo nu mi klama be lo nu lo zarci bei kei",
            "mi klama lo nu lo nu mi ku kei do noi lo nu ku",
            "lo nu lo nu lo nu lo nu mi ku ku ku ku ku ku ku ku",
            "mi ku i do ku i mi klama",
            "le ku do",
        ]
        .into_iter()
        .map(str::to_owned)
        .collect::<Vec<_>>();
        for family in ["L", "U", "K"] {
            for size in [8, 16, 32] {
                sources.push(match family {
                    "L" => "lo ".repeat(size),
                    "U" => "lo nu ".repeat(size),
                    "K" => format!("mi klama {}mi ku", "lo nu ".repeat(size)),
                    _ => unreachable!(),
                });
            }
        }
        run_on_fixture_worker_stack(move || {
            with_recovery_rank_oracle(|| {
                for source in sources {
                    let words = segment_words_with_modifiers(&source).expect("valid morphology");
                    let tokens = syntax_tokens(&words);
                    let attempt = generated::generated_model::parse_entry_detailed_tracked_attempt(
                        SyntaxParseEntry::Text,
                        &tokens,
                        &ParseOptions::default(),
                    );
                    let data!(GeneratedParsedTextDetailedAttempt { result, .. }) =
                        attempt.into_data();
                    assert!(result.is_err(), "expected a syntax error: {source}");
                }
            });
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn run_on_256_kib_stack(test: impl FnOnce() + Send + 'static) {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(test)
            .expect("256 KiB test thread should spawn")
            .join()
            .expect("256 KiB test thread should finish");
    }

    #[requires(id > 0)]
    #[ensures(!ret.observations.observations.is_empty())]
    fn deep_observations(
        id: usize,
        observations: Vec<SyntaxDiagnosticObservation<'static>>,
    ) -> Rc<SyntaxDiagnosticObservations<'static>> {
        Rc::new(new!(SyntaxDiagnosticObservations {
            id: SyntaxDiagnosticObservationId::Strict {
                frame_id: NonZeroUsize::new(id).unwrap(),
            },
            caller_rule_len: 0,
            observations: SyntaxDiagnosticObservationRun::from_vec(observations),
            furthest_start: std::cell::OnceCell::new(),
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    fn deep_candidate() -> SyntaxDiagnosticObservation<'static> {
        new!(SyntaxDiagnosticObservation::Candidate(synthetic_failure(
            (8..8).into(),
            "deep",
            synthetic_location(8),
        )))
    }

    #[requires(true)]
    #[ensures(true)]
    fn deep_nested(
        observations: Rc<SyntaxDiagnosticObservations<'static>>,
    ) -> SyntaxDiagnosticObservation<'static> {
        new!(SyntaxDiagnosticObservation::Nested(new!(
            SyntaxDiagnosticReplay {
                observations,
                invoked_at: RulePath::empty(),
            }
        )))
    }

    #[requires(true)]
    #[ensures(true)]
    fn deep_restricted(
        observations: SyntaxDiagnosticObservation<'static>,
    ) -> SyntaxDiagnosticObservation<'static> {
        new!(SyntaxDiagnosticObservation::Restricted {
            start: synthetic_location(8),
            observations: Rc::new(SyntaxDiagnosticObservationRun::from_vec(vec![observations])),
            restored_at: SharedStack::empty(),
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_observation_drop_supports_100_000_levels() {
        run_on_256_kib_stack(|| {
            let mut level = deep_observations(1, vec![deep_candidate()]);
            for id in 2..=100_000 {
                level = deep_observations(id, vec![deep_nested(level)]);
            }
            let root = [deep_nested(level)];
            assert!(recovery_frame_ranks_at(&root, synthetic_location(8)).is_empty());
            assert!(format!("{:?}", root[0]).contains("SyntaxDiagnosticReplay"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn restricted_observation_drop_supports_100_000_levels() {
        run_on_256_kib_stack(|| {
            let mut observation = deep_candidate();
            for _ in 0..100_000 {
                observation = deep_restricted(observation);
            }
            let root = [observation];
            assert!(recovery_frame_ranks_at(&root, synthetic_location(8)).is_empty());
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn alternating_observation_drop_supports_100_000_levels() {
        run_on_256_kib_stack(|| {
            let mut observation = deep_candidate();
            for id in 1..=100_000 {
                observation = if id % 2 == 0 {
                    deep_restricted(observation)
                } else {
                    deep_nested(deep_observations(id, vec![observation]))
                };
            }
            let root = [observation];
            assert!(recovery_frame_ranks_at(&root, synthetic_location(8)).is_empty());
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_observation_drop_defers_to_the_last_owner() {
        run_on_256_kib_stack(|| {
            let mut level = deep_observations(1, vec![deep_candidate()]);
            for id in 2..=100_000 {
                level = deep_observations(id, vec![deep_nested(level)]);
            }
            let shared = deep_nested(level);
            let first = [shared.clone()];
            let second = [shared];
            drop(first);
            assert!(recovery_frame_ranks_at(&second, synthetic_location(8)).is_empty());
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn checkpoint_drop_supports_100_000_registered_levels() {
        run_on_256_kib_stack(|| {
            let checkpoint = RecoveryCheckpoint::new(
                RuleInstance::new("deep", synthetic_location(0)),
                synthetic_location(0),
                0,
                RecoveryCheckpointKind::FieldStart,
            );
            let bottom = Rc::new(new!(SyntaxRecoveryCheckpointObservations {
                checkpoints: Rc::from(vec![checkpoint]),
                latest_token_index: synthetic_location(0),
                children: SyntaxRecoveryCheckpointObservationChildren::from_vec(vec![]),
            }));
            let mut nodes = vec![bottom];
            for _ in 1..100_000 {
                let parent = Rc::new(new!(SyntaxRecoveryCheckpointObservations {
                    checkpoints: Rc::from(Vec::new()),
                    latest_token_index: synthetic_location(0),
                    children: SyntaxRecoveryCheckpointObservationChildren::from_vec(vec![
                        Rc::clone(nodes.last().unwrap()),
                    ]),
                }));
                nodes.push(parent);
            }
            let mut collection = RecoveryCheckpointCollection::new();
            for node in &nodes {
                collection.record_observation_root(node);
            }
            assert!(
                format!("{:?}", nodes.last().unwrap())
                    .contains("SyntaxRecoveryCheckpointObservations")
            );
            drop(nodes);
            drop(collection);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn latest_target_lookup_supports_100_000_levels() {
        run_on_256_kib_stack(|| {
            let (state, _store) = boundary_recovery_test_state();
            let mut previous = None;
            for index in 0..100_000 {
                previous = Some(Rc::new(new!(SyntaxRuleObservationNode {
                    id: SyntaxRuleObservationNodeId(NonZeroUsize::new(index + 1).unwrap()),
                    observation: RuleInstance::new("deep", synthetic_location(0)),
                    observed_bounds: RuleObservationBounds::new(
                        synthetic_location(0),
                        synthetic_location(0),
                    ),
                    children: SyntaxRuleObservationChildren::from_vec(
                        previous.into_iter().collect(),
                    ),
                })));
            }
            assert_eq!(
                state.syntax_rule_observation_latest_recovery_target_index(
                    previous.as_ref().unwrap(),
                ),
                None
            );
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn observation_test_node(id: usize, start: usize, end: usize) -> Rc<SyntaxRuleObservationNode> {
        Rc::new(new!(SyntaxRuleObservationNode {
            id: SyntaxRuleObservationNodeId(NonZeroUsize::new(id).unwrap()),
            observation: RuleInstance::new("owner", synthetic_location(start)),
            observed_bounds: RuleObservationBounds::new(
                synthetic_location(start),
                synthetic_location(end),
            ),
            children: SyntaxRuleObservationChildren::from_vec(Vec::new()),
        }))
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn observation_suffix_shortcuts_match_exact_target_predicates() {
        let (mut state, _store) = boundary_recovery_test_state();
        let disjoint = observation_test_node(1, 1, 1);
        let touching = observation_test_node(2, 0, 0);
        let assert_matches_exact = |state: &ParserState<'_>, node: &Rc<_>| {
            let pending_suffix_start = state
                .recovery_trial
                .as_ref()
                .unwrap()
                .active_directive
                .as_ref()
                .map_or_else(
                    || state.consumed_recovery_directives(),
                    |_| state.consumed_recovery_directives() - 1,
                );
            let exact = state
                .syntax_rule_observation_latest_recovery_target_index(node)
                .is_none_or(|index| index < pending_suffix_start);
            assert_eq!(state.syntax_rule_observations_are_insensitive(node), exact);
            exact
        };
        assert!(assert_matches_exact(&state, &disjoint));
        assert!(!assert_matches_exact(&state, &touching));
        let trial = state.recovery_trial.as_mut().unwrap();
        trial.active_directive = Some(new!(ActiveRecoveryDirective {
            directive: trial.directives[0].clone(),
            effective_fail_token_index: synthetic_location(0),
            skipped_item_emitted: false,
        }));
        trial.consumed_directives = 1;
        trial.effective_fail_token_indices = vec![synthetic_location(0)];
        assert!(assert_matches_exact(&state, &disjoint));
        let trial = state.recovery_trial.as_mut().unwrap();
        let directive = trial.active_directive.as_ref().unwrap().directive.clone();
        let directive = directive.with_data(data! {
            instance: RuleInstance::new("mismatch", synthetic_location(0))
        });
        let effective_fail_token_index = trial
            .active_directive
            .as_ref()
            .unwrap()
            .effective_fail_token_index;
        let skipped_item_emitted = trial
            .active_directive
            .as_ref()
            .unwrap()
            .skipped_item_emitted;
        trial.active_directive = Some(new!(ActiveRecoveryDirective {
            directive,
            effective_fail_token_index,
            skipped_item_emitted,
        }));
        assert!(!assert_matches_exact(&state, &touching));
        let trial = state.recovery_trial.as_mut().unwrap();
        trial.active_directive = None;
        assert!(assert_matches_exact(&state, &touching));
    }

    #[requires(true)]
    #[ensures(true)]
    fn checkpoint_test_node(
        checkpoint: RecoveryCheckpoint,
        latest: usize,
        children: Vec<Rc<SyntaxRecoveryCheckpointObservations>>,
    ) -> Rc<SyntaxRecoveryCheckpointObservations> {
        Rc::new(new!(SyntaxRecoveryCheckpointObservations {
            checkpoints: Rc::from(vec![checkpoint]),
            latest_token_index: synthetic_location(latest),
            children: SyntaxRecoveryCheckpointObservationChildren::from_vec(children),
        }))
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deferred_checkpoint_walks_match_positions_and_full_witness() {
        let first = RecoveryCheckpoint::new(
            RuleInstance::new("first", synthetic_location(0)),
            synthetic_location(1),
            1,
            RecoveryCheckpointKind::FieldStart,
        );
        let second = RecoveryCheckpoint::new(
            RuleInstance::new("second", synthetic_location(0)),
            synthetic_location(2),
            2,
            RecoveryCheckpointKind::Trailing,
        );
        let third = RecoveryCheckpoint::new(
            RuleInstance::new("third", synthetic_location(0)),
            synthetic_location(3),
            3,
            RecoveryCheckpointKind::FieldStart,
        );
        let first_node = checkpoint_test_node(first.clone(), 1, Vec::new());
        let second_node = checkpoint_test_node(second.clone(), 2, vec![Rc::clone(&first_node)]);
        let third_node = checkpoint_test_node(third.clone(), 3, Vec::new());
        let mut collection = RecoveryCheckpointCollection::new();
        collection.record(second.clone(), None);
        collection.record_observation_root(&second_node);
        collection.record_observation_root(&third_node);
        collection.record_observation_root(&checkpoint_test_node(
            second.clone(),
            2,
            vec![Rc::clone(&first_node), Rc::clone(&third_node)],
        ));
        let names = |checkpoints: Vec<RecoveryCheckpoint>| {
            let mut names = checkpoints
                .into_iter()
                .map(|checkpoint| checkpoint.instance.rule)
                .collect::<Vec<_>>();
            names.sort();
            names
        };
        assert_eq!(
            names(
                collection.checkpoints_for_positions(synthetic_location(1), synthetic_location(2))
            ),
            ["first", "second"]
        );
        assert_eq!(
            names(
                collection.checkpoints_for_positions(synthetic_location(2), synthetic_location(3))
            ),
            ["second", "third"]
        );
        assert_eq!(
            names(
                collection.checkpoints_for_positions(synthetic_location(1), synthetic_location(3))
            ),
            ["first", "third"]
        );
        assert_eq!(
            collection.checkpoints_for_positions(TokenLocation::eof(4), TokenLocation::eof(4),),
            []
        );
        let index = RecoveryCheckpointIndex::from_checkpoints(
            collection.checkpoints_for_positions(synthetic_location(1), synthetic_location(2)),
        );
        assert!(index.contains_local_exact_site(
            first.instance,
            synthetic_location(1),
            ResumeTarget::Field { step: 1 }
        ));
        assert!(!index.contains_local_exact_site(
            third.instance,
            synthetic_location(3),
            ResumeTarget::Field { step: 3 }
        ));
        let complete = collection.into_checkpoints();
        for checkpoint in [first, second, third] {
            assert!(complete.contains(&checkpoint));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn complete_checkpoint_walk_visits_shared_diamond_nodes_once() {
        const DEPTH: usize = 20;
        let mut level = checkpoint_test_node(
            RecoveryCheckpoint::new(
                RuleInstance::new("level-0", synthetic_location(0)),
                synthetic_location(0),
                0,
                RecoveryCheckpointKind::FieldStart,
            ),
            0,
            Vec::new(),
        );
        for index in 1..=DEPTH {
            level = checkpoint_test_node(
                RecoveryCheckpoint::new(
                    RuleInstance::new("level", synthetic_location(index)),
                    synthetic_location(index),
                    index,
                    RecoveryCheckpointKind::FieldStart,
                ),
                index,
                vec![Rc::clone(&level), Rc::clone(&level)],
            );
        }
        let mut collection = RecoveryCheckpointCollection::new();
        collection.record_observation_root(&level);
        let measured = with_recovery_work(|| collection.into_checkpoints());
        assert_eq!(measured.result.len(), DEPTH + 1);
        assert_eq!(measured.work.checkpoint_nodes_visited, (DEPTH + 1) as u64);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_rule_observation_drop_supports_100_000_levels() {
        run_on_256_kib_stack(|| {
            let mut previous = None;
            for index in 0..100_000 {
                previous = Some(Rc::new(new!(SyntaxRuleObservationNode {
                    id: SyntaxRuleObservationNodeId(NonZeroUsize::new(index + 1).unwrap()),
                    observation: RuleInstance::new("deep", synthetic_location(0)),
                    observed_bounds: RuleObservationBounds::new(
                        synthetic_location(0),
                        synthetic_location(0),
                    ),
                    children: SyntaxRuleObservationChildren::from_vec(
                        previous.into_iter().collect(),
                    ),
                })));
            }
            let first = previous.take().unwrap();
            let second = Rc::clone(&first);
            drop(first);
            assert_eq!(second.children.len(), 1);
            drop(second);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_stack_drop_supports_100_000_levels() {
        run_on_256_kib_stack(|| {
            let mut stack = SharedStack::empty();
            for _ in 0..100_000 {
                stack = stack.pushed(SyntaxRuleFrame::new(
                    RuleInstance::new("deep", synthetic_location(0)),
                    false,
                ));
            }
            assert_eq!(stack.len(), 100_000);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn moved_rule_path_drop_and_debug_support_100_000_levels() {
        run_on_256_kib_stack(|| {
            let frame =
                SyntaxRuleFrame::new(RuleInstance::new("deep", synthetic_location(0)), false);
            let mut path = new!(RulePath::Chain(SharedStack::empty().pushed(frame)));
            for _ in 0..100_000 {
                path = path.moved(0, &SharedStack::empty());
            }
            assert!(format!("{path:?}").contains("Moved"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn warning_history_drop_supports_100_000_levels() {
        run_on_256_kib_stack(|| {
            let words = segment_words_with_modifiers("mi").expect("valid morphology");
            let warning = SyntaxWarning::experimental_construct(
                ExperimentalConstruct::ExperimentalSplitNumberLerfu,
                0,
                Token::bare(words[0].clone()),
            );
            let mut history = WarningHistory::empty();
            for _ in 0..100_000 {
                history.push(warning.clone());
            }
            assert_eq!(history.len(), 100_000);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovering_parse_of_k512_fits_a_small_native_stack() {
        std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(|| {
                let source = format!("mi klama {}mi ku", "lo nu ".repeat(512));
                let words = segment_words_with_modifiers(&source).expect("valid morphology");
                let tokens = syntax_tokens(&words);
                let measured = with_recovery_work(|| {
                    crate::parse_syntax_tokens_with_recovery_indexed(
                        &tokens,
                        &jbotci_source::IndexedSource::borrowed(&source),
                        &ParseOptions::default(),
                    )
                });
                let data!(SyntaxRecoveryParse::Recovered { parse }) =
                    measured.result.result.into_data()
                else {
                    panic!("K(512) should return its recovered diagnostic");
                };
                assert_eq!(parse.errors.len(), 1);
                assert_eq!(measured.work.rank_short_labels, 0);
            })
            .expect("small-stack rank test thread should spawn")
            .join()
            .expect("K(512) rank computation should fit a 256 KiB stack");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn diagnostic_transactions_replay_success_failure_and_isolate_rejected_parent() {
        for recovered in [false, true] {
            for failure in [false, true] {
                let mut state = if recovered {
                    boundary_recovery_test_state().0
                } else {
                    ParserState::new(&[], &ParseOptions::default())
                };
                let root = state.diagnostic_checkpoint(); // no active frame
                state.begin_syntax_memo_rule_frame();
                state.observe_syntax_rule(RuleInstance::new("parent", synthetic_location(0)));
                let parent_context = state.syntax_memo_context();
                let parent = state.diagnostic_checkpoint();
                state.begin_syntax_memo_rule_frame();
                state.observe_syntax_rule(RuleInstance::new("child", synthetic_location(0)));
                let context = state.syntax_memo_context();
                let error =
                    synthetic_failure((0..0).into(), "child diagnostic", TokenLocation::eof(0));
                state.record_diagnostic_candidate(error.clone());
                if failure {
                    state.store_syntax_memo_failure(
                        "child",
                        TokenLocation::eof(0),
                        context,
                        new!(Failure::Report(error)),
                        TokenLocation::eof(0),
                    );
                } else {
                    state.store_syntax_memo_success(
                        "child",
                        TokenLocation::eof(0),
                        context,
                        TokenLocation::eof(0),
                        SyntaxMemoValue::from_shared(Rc::new(())),
                        Vec::new(),
                    );
                }
                state.finish_syntax_memo_rule_frame();
                let fresh = state.diagnostic_candidates_snapshot();
                assert_eq!(fresh.len(), 1);
                state.restore_diagnostics(parent);
                assert!(state.diagnostic_candidates.len() == 0);
                assert!(
                    state
                        .syntax_memo_rule_frames
                        .last()
                        .unwrap()
                        .diagnostic_observations
                        .is_empty()
                );
                state.store_syntax_memo_success(
                    "parent",
                    TokenLocation::eof(0),
                    parent_context,
                    TokenLocation::eof(0),
                    SyntaxMemoValue::from_shared(Rc::new(())),
                    Vec::new(),
                );
                state.finish_syntax_memo_rule_frame();
                state.restore_diagnostics(root);

                state.begin_syntax_memo_rule_frame();
                let context = state.syntax_memo_context();
                let hit = state
                    .syntax_memo_success("parent", TokenLocation::eof(0), context)
                    .expect("actual parent cache hit");
                let effects = state.apply_syntax_memo_success(hit);
                state.replay_syntax_memo_side_effects(&effects.side_effects);
                state.finish_syntax_memo_rule_frame();
                assert!(
                    state.diagnostic_candidates.len() == 0,
                    "rejected child cannot leak through parent memo"
                );

                let reset = state.diagnostic_checkpoint();
                for repeat in 0..2 {
                    state.begin_syntax_memo_rule_frame();
                    let context = state.syntax_memo_context();
                    if failure {
                        let hit = state
                            .syntax_memo_failure("child", TokenLocation::eof(0), context)
                            .expect("actual failure cache hit");
                        state.replay_syntax_diagnostic_observations(
                            hit.diagnostic_observations.as_ref(),
                            &hit.caller_rules,
                        );
                    } else {
                        let hit = state
                            .syntax_memo_success("child", TokenLocation::eof(0), context)
                            .expect("actual success cache hit");
                        let effects = state.apply_syntax_memo_success(hit);
                        state.replay_syntax_memo_side_effects(&effects.side_effects);
                    }
                    assert!(
                        !state
                            .syntax_memo_rule_frames
                            .last()
                            .unwrap()
                            .diagnostic_observations
                            .is_empty(),
                        "repeat {repeat} still captures a Nested recipe"
                    );
                    state.finish_syntax_memo_rule_frame();
                    assert_eq!(state.diagnostic_candidates.len(), fresh.len());
                    assert!(
                        state
                            .diagnostic_candidates
                            .iter()
                            .zip(&fresh)
                            .all(|(a, b)| a.same_report_content(b))
                    );
                }
                state.restore_diagnostics(reset);
                assert!(state.diagnostic_candidates.len() == 0);
                state.begin_syntax_memo_rule_frame();
                let context = state.syntax_memo_context();
                let (observations, caller_rules) = if failure {
                    let hit = state
                        .syntax_memo_failure("child", TokenLocation::eof(0), context)
                        .unwrap();
                    (
                        hit.diagnostic_observations.clone(),
                        hit.caller_rules.clone(),
                    )
                } else {
                    let hit = state
                        .syntax_memo_success("child", TokenLocation::eof(0), context)
                        .unwrap();
                    let side_effects = state.apply_syntax_memo_success(hit).side_effects;
                    (
                        side_effects.diagnostic_observations,
                        side_effects.caller_rules,
                    )
                };
                state.replay_syntax_diagnostic_observations(observations.as_ref(), &caller_rules);
                state.finish_syntax_memo_rule_frame();
                assert_eq!(state.diagnostic_candidates.len(), fresh.len());
                assert!(
                    state
                        .diagnostic_candidates
                        .iter()
                        .zip(&fresh)
                        .all(|(a, b)| a.same_report_content(b))
                );
            }
        }
    }

    /// What a failed parse reports after a probe ran: the furthest-failure diagnostic
    /// candidates and the parser errors, both rendered as text.
    #[invariant(true)]
    struct ProbedFailureReport {
        candidates: String,
        errors: String,
    }

    /// Parses "mi klama do" as: an abandoned alternative that fails at the first token, then the
    /// probe that `probed` builds, then a parser that fails at the first token.
    ///
    /// Errors at one position are merged by keeping the one whose span starts furthest, and the
    /// earlier one on a tie, so the pending alternative is what a correct parse reports, and a
    /// leaked probe error would win over it.
    ///
    /// `probed` receives two inner parsers. Both record a diagnostic candidate at the last token
    /// and leave an alternative error there; the first then matches one token, the second fails.
    #[requires(true)]
    #[ensures(true)]
    fn probed_failure_report(
        probed: impl Fn(Boxed<'static, ()>, Boxed<'static, ()>) -> Boxed<'static, ()>,
    ) -> ProbedFailureReport {
        use super::parser_core::{Input, Parser, custom, empty};
        use super::tokens::spanned_tokens;

        let words = segment_words_with_modifiers("mi klama do").unwrap();
        let words: &'static [Token] = Box::leak(syntax_tokens(&words).into_boxed_slice());
        let tokens: &'static [SpannedToken] = Box::leak(spanned_tokens(words).into_boxed_slice());
        let first = tokens[0].span;
        let far = tokens[2].span;
        let eoi = SimpleSpan::from(far.end..far.end);
        let options = ParseOptions::default();
        let mut state = ParserState::new(words, &options);
        let far_failure = custom(move |input| {
            input.state().record_diagnostic_candidate(synthetic_failure(
                far,
                "probe candidate",
                TokenLocation::at_index(2, tokens.len()),
            ));
            Err::<(), _>(new!(Failure::Report(synthetic_failure(
                far,
                "probe alternative",
                TokenLocation::at_index(2, tokens.len()),
            ))))
        })
        .boxed();
        let matching = far_failure
            .clone()
            .or(custom(|input| {
                let _ = input.next();
                Ok(())
            }))
            .boxed();
        let pending = custom(move |_| {
            Err::<(), _>(new!(Failure::Report(synthetic_failure(
                first,
                "pending alternative",
                TokenLocation::eof(0),
            ))))
        })
        .or(empty())
        .boxed();
        let failure = custom(move |_| {
            Err::<(), _>(new!(Failure::Report(synthetic_failure(
                first,
                "real failure",
                TokenLocation::eof(0),
            ))))
        });
        let parser = pending
            .ignore_then(probed(matching, far_failure))
            .ignore_then(failure);
        let errors = parser
            .parse_with_state(tokens.split_spanned(eoi), &mut state)
            .into_result()
            .expect_err("the parse fails after the probe");
        ProbedFailureReport {
            candidates: format!("{:?}", state.diagnostic_candidates_snapshot()),
            errors: format!("{errors:?}"),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lookahead_probes_leave_no_diagnostics_behind() {
        use super::generated_runtime::{followed_by, lookahead, not, warn_if};
        use super::parser_core::{Parser, empty};

        let reports = [
            (
                "warn_if success",
                probed_failure_report(|matching, _| {
                    warn_if(
                        matching,
                        ExperimentalConstruct::ExperimentalSplitNumberLerfu,
                        &[],
                    )
                }),
            ),
            (
                "warn_if failure",
                probed_failure_report(|_, failing| {
                    warn_if(
                        failing,
                        ExperimentalConstruct::ExperimentalSplitNumberLerfu,
                        &[],
                    )
                }),
            ),
            (
                "lookahead",
                probed_failure_report(|matching, _| lookahead(matching, Some("probed")).boxed()),
            ),
            (
                "failing lookahead",
                probed_failure_report(|_, failing| lookahead(failing, Some("probed")).boxed()),
            ),
            (
                "not",
                probed_failure_report(|_, failing| not(failing).boxed()),
            ),
            (
                "failing not",
                probed_failure_report(|matching, _| not(matching).boxed()),
            ),
            (
                "followed_by",
                // An empty `inner` keeps the real failure at the first token.
                probed_failure_report(|matching, _| {
                    followed_by(empty(), matching, Some("probed")).boxed()
                }),
            ),
            (
                "failing followed_by",
                probed_failure_report(|_, failing| {
                    followed_by(empty(), failing, Some("probed")).boxed()
                }),
            ),
        ];
        for (probe, report) in reports {
            // The probe's own failure ("probed") may join the pending alternative at the same
            // position; what must not appear is anything from inside the probe.
            assert!(
                !report.candidates.contains("probe candidate")
                    && !report.candidates.contains("probe alternative"),
                "{probe}: probe candidates leaked: {}",
                report.candidates
            );
            assert!(
                !report.errors.contains("probe candidate")
                    && !report.errors.contains("probe alternative"),
                "{probe}: probe errors leaked: {}",
                report.errors
            );
            assert!(
                report.errors.contains("pending alternative"),
                "{probe}: the alternative pending before the probe survives: {}",
                report.errors
            );
        }
    }

    /// A failing positive probe reports its own failure at the probe position, and nothing
    /// from inside the probe. Here the probe runs at the second token of "mi ku do".
    ///
    /// A parser that consumes `ku` and fails at `do` failed further in, so the probe reports
    /// its construct label, or the positive-predicate label. A parser that fails at `ku`
    /// itself failed at the probe position, so the probe reports what the parser expected
    /// there, under the construct label if there is one.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn failing_positive_probes_report_at_the_probe_position() {
        use super::generated_runtime::{POSITIVE_PREDICATE_LABEL, followed_by, lookahead};
        use super::parser_core::{Input, Parser, custom};
        use super::tokens::{cmavo, spanned_tokens};

        let words = segment_words_with_modifiers("mi ku do").unwrap();
        let words: &'static [Token] = Box::leak(syntax_tokens(&words).into_boxed_slice());
        let tokens: &'static [SpannedToken] = Box::leak(spanned_tokens(words).into_boxed_slice());
        let probe_position = tokens[1].span;
        let far = tokens[2].span;
        let eoi = SimpleSpan::from(far.end..far.end);
        let further_in = custom(move |input| {
            let _ = input.next();
            input.state().record_diagnostic_candidate(synthetic_failure(
                far,
                "probe candidate",
                TokenLocation::at_index(2, tokens.len()),
            ));
            Err::<(), _>(new!(Failure::Report(synthetic_failure(
                far,
                "probe alternative",
                TokenLocation::at_index(2, tokens.len()),
            ))))
        })
        .boxed();
        // Two token alternatives fail at the probe position. Both are expectations there, so
        // the report holds both (#926).
        let at_probe_position = cmavo(Cmavo::Kei).or(cmavo(Cmavo::Vau)).map(|_| ()).boxed();
        let first_token = custom(|input| {
            let _ = input.next();
            Ok(())
        })
        .boxed();
        // (probed parser, construct label, texts that the error must contain, text that it
        // must not contain)
        let both_tokens = vec![format!("{:?}", Cmavo::Kei), format!("{:?}", Cmavo::Vau)];
        let cases: [(&Boxed<'static, ()>, Option<&'static str>, Vec<String>, &str); 4] = [
            (
                &further_in,
                Some("probed construct"),
                vec!["Named(\"probed construct\")".to_owned()],
                "Cmavo(",
            ),
            (
                &further_in,
                None,
                vec![format!("Named({POSITIVE_PREDICATE_LABEL:?})")],
                "Cmavo(",
            ),
            (&at_probe_position, None, both_tokens.clone(), "Named("),
            (&at_probe_position, Some("tag"), both_tokens, "Named("),
        ];
        for (probed, construct, wanted, unwanted) in cases {
            let probes: [(&str, Boxed<'static, ()>); 2] = [
                (
                    "lookahead",
                    first_token
                        .clone()
                        .ignore_then(lookahead(probed.clone(), construct))
                        .boxed(),
                ),
                (
                    "followed_by",
                    followed_by(first_token.clone(), probed.clone(), construct).boxed(),
                ),
            ];
            for (probe, parser) in probes {
                let options = ParseOptions::default();
                let mut state = ParserState::new(words, &options);
                let errors = parser
                    .parse_with_state(tokens.split_spanned(eoi), &mut state)
                    .into_result()
                    .expect_err("the probe fails");
                let candidates = format!("{:?}", state.diagnostic_candidates_snapshot());
                assert!(
                    !candidates.contains("probe"),
                    "{probe} {construct:?}: probe candidates leaked: {candidates}"
                );
                let [error] = errors.as_slice() else {
                    panic!("{probe} {construct:?}: one error expected: {errors:?}");
                };
                assert_eq!(
                    error.span().start,
                    probe_position.start,
                    "{probe} {construct:?}: the failure is reported at the probe position: \
                     {error:?}"
                );
                assert!(
                    matches!(
                        error.found().map(|found| found.as_data()),
                        Some(data!(SyntaxFound::Token(_)))
                    ),
                    "{probe} {construct:?}: the failure names the token at the probe \
                     position: {error:?}"
                );
                let error = format!("{error:?}");
                assert!(
                    wanted.iter().all(|wanted| error.contains(wanted)) && !error.contains(unwanted),
                    "{probe} {construct:?}: the failure expects {wanted:?}: {error}"
                );
                assert!(
                    !error.contains("probe alternative"),
                    "{probe} {construct:?}: the inner error leaked: {error}"
                );
                if let Some(construct) = construct.filter(|_| unwanted == "Named(") {
                    assert!(
                        error.contains(&format!("{construct:?}")),
                        "{probe}: the expectations at the probe position are labelled with \
                         the construct: {error}"
                    );
                }
            }
        }
    }

    /// Dialect expansion gives several tokens the same source span: `jboponei` expands `po` to
    /// co-spanned LO and SUhU. A probe at LO that consumes LO and fails at SUhU failed further
    /// in, although both failures start at the same byte, so it reports its construct label
    /// and not the SUhU-position expectation.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn probes_classify_failures_by_logical_position_over_co_spanned_tokens() {
        use super::generated_runtime::lookahead;
        use super::parser_core::{Input, Parser, custom};
        use super::tokens::{cmavo, spanned_tokens};

        let dialect = parse_dialect_definition("(jboponei)").expect("built-in dialect parses");
        let source = "mi cusku po do klama";
        let words = segment_words_with_modifiers_with_options_and_source_id(
            source,
            &MorphologyOptions::default().with_dialect_definition(&dialect),
            None,
        )
        .expect("valid dialect morphology");
        let words: &'static [Token] = Box::leak(syntax_tokens(&words).into_boxed_slice());
        let tokens: &'static [SpannedToken] = Box::leak(spanned_tokens(words).into_boxed_slice());
        let lo_index = words
            .windows(2)
            .position(|pair| pair[0].source_spans() == pair[1].source_spans())
            .expect("jboponei po expands to co-spanned lo and su'u");
        let last = tokens.last().expect("the text has tokens").span;
        let eoi = SimpleSpan::from(last.end..last.end);
        let parser = custom(move |input| {
            for _ in 0..lo_index {
                let _ = input.next();
            }
            Ok(())
        })
        .ignore_then(lookahead(
            cmavo(Cmavo::Lo).ignore_then(cmavo(Cmavo::Kei)),
            Some("probed construct"),
        ))
        .boxed();
        let options = ParseOptions::default().with_dialect_definition(&dialect);
        let mut state = ParserState::new(words, &options);
        let errors = parser
            .parse_with_state(tokens.split_spanned(eoi), &mut state)
            .into_result()
            .expect_err("the probe fails at su'u");
        let [error] = errors.as_slice() else {
            panic!("one error expected: {errors:?}");
        };
        assert_eq!(
            error.position(),
            Some(TokenLocation::at_index(lo_index, tokens.len())),
            "{error:?}"
        );
        let error = format!("{error:?}");
        assert!(
            error.contains("Named(\"probed construct\")") && !error.contains("Kei"),
            "a failure past the probe position reports the construct label: {error}"
        );
    }

    /// An ordered-choice alternative under a disabled dialect feature is skipped, so it adds no
    /// expectation to the choice's error. With the feature on, it runs as usual. When every
    /// alternative is skipped, the choice reports the disabled feature.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn disabled_feature_alternatives_add_no_expectation() {
        use super::generated_runtime::{
            choice_cons, choice_feature_cons, choice_nil, strict_ordered_choice,
        };
        use super::parser_core::{Input, Parser, custom};
        use super::tokens::spanned_tokens;
        use jbotci_dialect::{DialectFeature, DialectFeatureCondition};

        let words = segment_words_with_modifiers("mi").unwrap();
        let words: &'static [Token] = Box::leak(syntax_tokens(&words).into_boxed_slice());
        let tokens: &'static [SpannedToken] = Box::leak(spanned_tokens(words).into_boxed_slice());
        let first = tokens[0].span;
        let eoi = SimpleSpan::from(first.end..first.end);
        let failing = |message: &'static str| {
            custom(move |_| {
                Err::<(), _>(new!(Failure::Report(synthetic_failure(
                    first,
                    message,
                    TokenLocation::eof(0)
                ))))
            })
            .boxed()
        };
        let report = |parser: Boxed<'static, ()>, options: &ParseOptions| {
            let mut state = ParserState::new(words, options);
            let errors = parser
                .parse_with_state(tokens.split_spanned(eoi), &mut state)
                .into_result()
                .expect_err("every alternative fails");
            format!("{errors:?}")
        };
        let gated_first = || {
            strict_ordered_choice(choice_feature_cons(
                &[DialectFeatureCondition {
                    feature: DialectFeature::Cbm,
                    negated: false,
                }],
                failing("gated alternative"),
                choice_cons(failing("plain alternative"), choice_nil()),
            ))
            .boxed()
        };
        let default_options = ParseOptions::default();
        let off = report(gated_first(), &default_options);
        assert!(
            off.contains("plain alternative") && !off.contains("gated alternative"),
            "a disabled alternative is skipped: {off}"
        );
        assert!(
            !off.contains("CBM feature"),
            "a disabled alternative adds no expectation: {off}"
        );
        let feature_options = ParseOptions::default().with_dialect_definition(
            &jbotci_dialect::DialectDefinition::new(
                Vec::new(),
                [jbotci_dialect::DialectFeature::Cbm].into(),
            ),
        );
        let on = report(gated_first(), &feature_options);
        assert!(
            on.contains("gated alternative"),
            "an enabled alternative runs, and as the earlier error it wins the tie: {on}"
        );
        let negated = strict_ordered_choice(choice_feature_cons(
            &[DialectFeatureCondition {
                feature: DialectFeature::Cbm,
                negated: true,
            }],
            failing("negated alternative"),
            choice_cons(failing("baseline alternative"), choice_nil()),
        ))
        .boxed();
        let skipped = report(negated, &feature_options);
        assert!(skipped.contains("baseline alternative"));
        assert!(!skipped.contains("negated alternative"));
        assert!(!skipped.contains("CBM feature"));
        let only_gated = strict_ordered_choice(choice_feature_cons(
            &[DialectFeatureCondition {
                feature: DialectFeature::Cbm,
                negated: false,
            }],
            failing("gated alternative"),
            choice_feature_cons(
                &[DialectFeatureCondition {
                    feature: DialectFeature::NaJoik,
                    negated: false,
                }],
                failing("second gated alternative"),
                choice_nil(),
            ),
        ))
        .boxed();
        let all_skipped = report(only_gated, &default_options);
        assert!(
            all_skipped.contains("NA-JOIK feature") && !all_skipped.contains("gated alternative"),
            "a choice whose alternatives are all skipped reports a disabled feature: {all_skipped}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn space_before_time_warning_preserves_incomplete_space_recovery() {
        run_on_normal_stack(|| {
            let source = "fe'eki'a";
            let words = segment_words_with_modifiers(source).unwrap();
            let options = ParseOptions::default();
            let recovered = crate::parse_syntax_tree_recovered_with_source_and_options(
                &words, source, &options,
            )
            .expect("an uninterrupted recovered parse returns a tree");
            assert_eq!(recovered.errors.len(), 1);
            assert!(recovered.parse_tree.leading_nai.is_clean());
            assert!(recovered.parse_tree.leading_nai.payload().is_empty());
            assert!(recovered.parse_tree.paragraphs.payload().is_some());
            assert!(!recovered.warnings.iter().any(|warning| {
                warning.kind == ExperimentalConstruct::ExperimentalSpaceBeforeTimeTense
            }));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cardinality_warnings_anchor_strict_and_recovered_constructs() {
        run_on_normal_stack(|| {
            for (source, kind, span) in [
                (
                    "zo'u",
                    ExperimentalConstruct::ExperimentalEmptyPrenex,
                    [0, 4],
                ),
                (
                    "zo'u mi klama",
                    ExperimentalConstruct::ExperimentalEmptyPrenex,
                    [0, 4],
                ),
                (
                    "lo broda poi zo'u mi brode ku'o cu brodi",
                    ExperimentalConstruct::ExperimentalEmptyPrenex,
                    [13, 17],
                ),
                (
                    "na na na",
                    ExperimentalConstruct::ExperimentalMultipleNaFragment,
                    [0, 2],
                ),
                (
                    "na ui na",
                    ExperimentalConstruct::ExperimentalMultipleNaFragment,
                    [0, 2],
                ),
                (
                    "mi klama na",
                    ExperimentalConstruct::ExperimentalBareNaTerm,
                    [9, 11],
                ),
                (
                    "na cu klama",
                    ExperimentalConstruct::ExperimentalBareNaTerm,
                    [0, 2],
                ),
            ] {
                let words = segment_words_with_modifiers(source).unwrap();
                let options = ParseOptions::default();
                let strict =
                    crate::parse_syntax_tree_with_source_and_options(&words, source, &options)
                        .unwrap();
                let recovered = crate::parse_syntax_tree_recovered_with_source_and_options(
                    &words, source, &options,
                )
                .expect("an uninterrupted recovered parse returns a tree");
                assert!(recovered.errors.is_empty(), "{source}");
                for warnings in [&strict.warnings, &recovered.warnings] {
                    let mut matching = warnings.iter().filter(|warning| warning.kind == kind);
                    assert_eq!(warning_span(matching.next().unwrap()), span, "{source}");
                    assert!(matching.next().is_none(), "{source}");
                }
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cardinality_warnings_exclude_standard_forms_and_abandoned_candidates() {
        run_on_normal_stack(|| {
            for source in [
                "da zo'u da klama",
                "da zo'u",
                "na",
                "na ui",
                "na sei gleki se'u",
                "na ku",
                "mi na ku klama",
                "mi na klama",
                "na klama",
                "mi cu klama",
                "cu klama",
                "sei mi cu klama se'u",
                "pa",
                "vei pa su'i re ve'o",
            ] {
                let words = segment_words_with_modifiers(source).unwrap();
                let options = ParseOptions::default();
                let strict =
                    crate::parse_syntax_tree_with_source_and_options(&words, source, &options)
                        .unwrap();
                let recovered = crate::parse_syntax_tree_recovered_with_source_and_options(
                    &words, source, &options,
                )
                .expect("an uninterrupted recovered parse returns a tree");
                for warnings in [&strict.warnings, &recovered.warnings] {
                    assert!(
                        !warnings.iter().any(|warning| matches!(
                            warning.kind,
                            ExperimentalConstruct::ExperimentalEmptyPrenex
                                | ExperimentalConstruct::ExperimentalMultipleNaFragment
                                | ExperimentalConstruct::ExperimentalBareNaTerm
                        )),
                        "{source}"
                    );
                }
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cardinality_warnings_survive_an_error_after_the_construct() {
        run_on_normal_stack(|| {
            for (source, kind) in [
                (
                    "zo'u mi klama .i ku",
                    ExperimentalConstruct::ExperimentalEmptyPrenex,
                ),
                (
                    "na na .i ku",
                    ExperimentalConstruct::ExperimentalMultipleNaFragment,
                ),
                (
                    "mi klama na .i ku",
                    ExperimentalConstruct::ExperimentalBareNaTerm,
                ),
            ] {
                let words = segment_words_with_modifiers(source).unwrap();
                let recovered = crate::parse_syntax_tree_recovered_with_source_and_options(
                    &words,
                    source,
                    &ParseOptions::default(),
                )
                .expect("an uninterrupted recovered parse returns a tree");
                assert!(!recovered.errors.is_empty(), "{source}");
                assert_eq!(
                    recovered
                        .warnings
                        .iter()
                        .filter(|warning| warning.kind == kind)
                        .count(),
                    1,
                    "{source}"
                );
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cardinality_cu_boundaries_hold_in_every_feature() {
        run_on_normal_stack(|| {
            for feature in
                std::iter::once(None).chain(DialectFeature::ALL.iter().copied().map(Some))
            {
                let options = match feature {
                    Some(feature) => ParseOptions::default().with_dialect_definition(
                        &jbotci_dialect::parse_dialect_definition(&format!(
                            "(+{})",
                            feature.name()
                        ))
                        .unwrap(),
                    ),
                    None => ParseOptions::default(),
                };
                for source in [
                    "sei cu klama se'u",
                    "mi sei cu gleki se'u klama",
                    "sei cu klama",
                    "sei to ui toi cu klama se'u",
                    "cu cu klama",
                    "cu sei gleki se'u cu klama",
                ] {
                    let words = segment_words_with_modifiers(source).unwrap();
                    assert!(
                        crate::parse_syntax_tree_with_source_and_options(&words, source, &options)
                            .is_err(),
                        "{source}: {feature:?}"
                    );
                }
                for source in [
                    "sei klama se'u",
                    "sei mi cu klama se'u",
                    "sei zo cu cu klama se'u",
                    "sei to ui toi mi cu klama se'u",
                    "cu klama",
                    "cu mi cu klama",
                    "mi cu do cu klama",
                    "mi cu cu klama",
                    "mi cu ui cu klama",
                ] {
                    let words = segment_words_with_modifiers(source).unwrap();
                    assert!(
                        crate::parse_syntax_tree_with_source_and_options(&words, source, &options)
                            .is_ok(),
                        "{source}: {feature:?}"
                    );
                }
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cardinality_changes_keep_the_deferred_exp_acceptances_rejected() {
        run_on_normal_stack(|| {
            for source in ["na mi", "na sei gleki se'u na", "pa su'i re"] {
                let words = segment_words_with_modifiers(source).unwrap();
                assert!(
                    crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                        .is_err(),
                    "{source}"
                );
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn space_before_time_warning_anchors_the_space_part() {
        run_on_normal_stack(|| {
            for (source, start, end) in [
                ("lo ni'azu crino pezli", 3, 7),
                ("mi va pu klama", 3, 5),
                ("mi .e vi pu bo do klama", 6, 8),
                ("mi na'e va pu klama", 8, 10),
            ] {
                let words = segment_words_with_modifiers(source).unwrap();
                let options = ParseOptions::default();
                let strict =
                    crate::parse_syntax_tree_with_source_and_options(&words, source, &options)
                        .unwrap();
                let recovered = crate::parse_syntax_tree_recovered_with_source_and_options(
                    &words, source, &options,
                )
                .expect("an uninterrupted recovered parse returns a tree");
                for warnings in [&strict.warnings, &recovered.warnings] {
                    let matching: Vec<_> = warnings
                        .iter()
                        .filter(|warning| {
                            warning.kind == ExperimentalConstruct::ExperimentalSpaceBeforeTimeTense
                        })
                        .collect();
                    assert_eq!(matching.len(), 1, "{source}");
                    assert_eq!(warning_span(matching[0]), [start, end], "{source}");
                }
            }
            for source in [
                "mi pu va klama",
                "mi va klama",
                "mi pu klama",
                "mi .e pu vi bo do klama",
            ] {
                let words = segment_words_with_modifiers(source).unwrap();
                let options = ParseOptions::default();
                let strict =
                    crate::parse_syntax_tree_with_source_and_options(&words, source, &options)
                        .unwrap();
                let recovered = crate::parse_syntax_tree_recovered_with_source_and_options(
                    &words, source, &options,
                )
                .expect("an uninterrupted recovered parse returns a tree");
                for warnings in [&strict.warnings, &recovered.warnings] {
                    assert!(
                        !warnings.iter().any(|warning| {
                            warning.kind == ExperimentalConstruct::ExperimentalSpaceBeforeTimeTense
                        }),
                        "{source}"
                    );
                }
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn split_warning_anchors_the_continuation_in_strict_and_recovered_parsing() {
        run_on_normal_stack(|| {
            let source = "mi panzi be ny ci mei";
            let words = segment_words_with_modifiers(source).unwrap();
            let dialect =
                jbotci_dialect::parse_dialect_definition("(+split-number-lerfu)").unwrap();
            let options = ParseOptions::default().with_dialect_definition(&dialect);
            let strict =
                crate::parse_syntax_tree_with_source_and_options(&words, source, &options).unwrap();
            let recovered = crate::parse_syntax_tree_recovered_with_source_and_options(
                &words, source, &options,
            )
            .expect("an uninterrupted recovered parse returns a tree");
            for warnings in [&strict.warnings, &recovered.warnings] {
                let matching = warnings
                    .iter()
                    .filter(|warning| {
                        warning.kind == ExperimentalConstruct::ExperimentalSplitNumberLerfu
                    })
                    .collect::<Vec<_>>();
                assert_eq!(matching.len(), 1);
                assert_eq!(warning_span(matching[0]), [15, 17]);
                assert!(matching[0].anchor.is_cmavo(Cmavo::Ci));
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn inline_warning_probes_leave_no_memo_or_recovery_observations() {
        use super::generated_runtime::{inline_warn_if, rule_wrapper};
        use super::parser_core::{Input, Parser};
        use super::tokens::{cmavo, spanned_tokens};
        let words = syntax_tokens(&segment_words_with_modifiers("mi do").unwrap());
        let tokens = spanned_tokens(&words);
        let eoi = SimpleSpan::from(5..5);
        let options = ParseOptions::default();
        for success in [true, false] {
            let mut state = ParserState::new_with_recovery_branches(&words, &options);
            state.record_recovery_checkpoint(
                RuleInstance::new("existing", synthetic_location(0)),
                TokenLocation::eof(0),
                0,
                RecoveryCheckpointKind::FieldStart,
            );
            state.begin_syntax_memo_rule_frame();
            let context = state.syntax_memo_context();
            state.store_syntax_memo_failure(
                "existing",
                TokenLocation::eof(0),
                context,
                new!(Failure::Report(synthetic_failure(
                    (0..0).into(),
                    "existing memo",
                    TokenLocation::eof(0)
                ))),
                TokenLocation::eof(0),
            );
            state.finish_syntax_memo_rule_frame();
            let inner = cmavo(Cmavo::Mi)
                .map_with(|token, extra| {
                    extra
                        .state()
                        .warn(ExperimentalConstruct::ExperimentalSplitNumberLerfu, &token);
                    extra.state().record_diagnostic_candidate(synthetic_failure(
                        (3..5).into(),
                        "probe candidate",
                        TokenLocation::at_index(1, 2),
                    ));
                    extra.state().record_recovery_checkpoint(
                        RuleInstance::new("probe", synthetic_location(0)),
                        TokenLocation::eof(0),
                        0,
                        RecoveryCheckpointKind::FieldStart,
                    );
                    token
                })
                .then(cmavo(if success { Cmavo::Do } else { Cmavo::Ko }));
            inline_warn_if(
                rule_wrapper("inline_probe", None, inner),
                ExperimentalConstruct::ExperimentalSpaceBeforeTimeTense,
            )
            .ignore_then(cmavo(Cmavo::Mi))
            .then(cmavo(Cmavo::Do))
            .parse_with_state(tokens.as_slice().split_spanned(eoi), &mut state)
            .into_result()
            .expect("the probe leaves the real input unchanged");
            assert_eq!(state.warning_count(), usize::from(success));
            if success {
                assert_eq!(
                    state.warnings_since(0).to_vec()[0].kind,
                    ExperimentalConstruct::ExperimentalSpaceBeforeTimeTense
                );
            }
            assert!(state.diagnostic_candidates_snapshot().is_empty());
            assert!(state.syntax_memo.is_empty());
            assert_eq!(state.syntax_failure_memo.len(), 1);
            assert!(
                state
                    .syntax_failure_memo
                    .contains_key(&RuleInstance::new("existing", TokenLocation::eof(0)))
            );
            let RecoveryCheckpointStorage::Strict(index) = &state.recovery_checkpoint_collection
            else {
                panic!("the tracked state has a strict checkpoint index");
            };
            assert_eq!(index.checkpoints.len(), 1);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn warning_probe_retains_only_its_warning_and_preserves_input() {
        use super::generated_runtime::warn_if;
        use super::parser_core::{Input, Parser};
        use super::tokens::{cmavo, spanned_tokens};
        let source = "mi do";
        let words = segment_words_with_modifiers(source).unwrap();
        let words = syntax_tokens(&words);
        let tokens = spanned_tokens(&words);
        let eoi = SimpleSpan::from(source.len()..source.len());
        let options = ParseOptions::default();
        for success in [true, false] {
            let mut state = ParserState::new(&words, &options);
            let inner = cmavo(Cmavo::Mi)
                .map_with(|token, extra| {
                    extra.state().warn(
                        ExperimentalConstruct::ExperimentalNaheArgumentWithoutBo,
                        &token,
                    );
                    extra.state().record_diagnostic_candidate(synthetic_failure(
                        SimpleSpan::from(3..5),
                        "probe candidate",
                        TokenLocation::at_index(1, 2),
                    ));
                    token
                })
                .then(cmavo(if success { Cmavo::Do } else { Cmavo::Ko }));
            let parsed = warn_if(
                inner,
                ExperimentalConstruct::ExperimentalSplitNumberLerfu,
                &[],
            )
            .ignore_then(cmavo(Cmavo::Mi))
            .then(cmavo(Cmavo::Do))
            .parse_with_state(tokens.as_slice().split_spanned(eoi), &mut state)
            .into_result()
            .expect("the probe preserves both real input tokens");
            assert!(parsed.0.is_cmavo(Cmavo::Mi));
            assert!(state.diagnostic_candidates_snapshot().is_empty());
            assert_eq!(state.warning_count(), usize::from(success));
            if success {
                let warning = &state.warnings_since(0).to_vec()[0];
                assert_eq!(
                    warning,
                    &SyntaxWarning::experimental_construct(
                        ExperimentalConstruct::ExperimentalSplitNumberLerfu,
                        0,
                        Token::bare(words[0].core_word().clone())
                    )
                );
            }
        }
    }

    /// A matched `not` expects nothing. When it is the only error, the diagnostic names what
    /// was found, with no "needs one of" note and no empty expectation group.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn refusal_errors_render_without_expectations() {
        use super::generated_runtime::not;
        use super::parser_core::{Input, Parser};
        use super::tokens::{cmavo, spanned_tokens, syntax_error};

        let source = "mi";
        let words = segment_words_with_modifiers(source).unwrap();
        let words: &'static [Token] = Box::leak(syntax_tokens(&words).into_boxed_slice());
        let tokens: &'static [SpannedToken] = Box::leak(spanned_tokens(words).into_boxed_slice());
        let eoi = SimpleSpan::from(tokens[0].span.end..tokens[0].span.end);
        let options = ParseOptions::default();
        let mut state = ParserState::new(words, &options);
        let errors = not(cmavo(Cmavo::Mi))
            .boxed()
            .parse_with_state(tokens.split_spanned(eoi), &mut state)
            .into_result()
            .expect_err("the not refuses mi");
        let error = syntax_error(errors, options.error_context_depth);
        let SyntaxError::Parse {
            kind,
            expectations,
            expected,
            ..
        } = &error
        else {
            panic!("a parse error: {error:?}");
        };
        assert!(expectations.is_empty(), "{error:?}");
        assert!(expected.is_empty(), "{error:?}");
        assert_eq!(*kind, crate::SyntaxErrorKind::UnexpectedCmavo, "{error:?}");
        let diagnostic = error.to_diagnostic(None, source);
        assert!(diagnostic.styled_notes.is_empty(), "{diagnostic:?}");
        let rendered = format!("{diagnostic:?}");
        assert!(
            !rendered.contains("needs one of") && !rendered.contains("negative predicate"),
            "{rendered}"
        );
    }

    /// A refusal can stay the primary error and receive the expectation groups of another
    /// alternative at the same position. A construct label applies to those groups, while a
    /// lone refusal still gets no expectation from the label.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn labels_apply_to_groups_that_a_refusal_receives() {
        use super::generated_runtime::{lookahead, not};
        use super::parser_core::{Input, Parser};
        use super::tokens::{cmavo, spanned_tokens};

        let words = segment_words_with_modifiers("mi").unwrap();
        let words: &'static [Token] = Box::leak(syntax_tokens(&words).into_boxed_slice());
        let tokens: &'static [SpannedToken] = Box::leak(spanned_tokens(words).into_boxed_slice());
        let eoi = SimpleSpan::from(tokens[0].span.end..tokens[0].span.end);
        let options = ParseOptions::default();
        let probed = not(cmavo(Cmavo::Mi))
            .or(cmavo(Cmavo::Ku).map(|_| ()))
            .boxed();
        let mut state = ParserState::new(words, &options);
        let errors = lookahead(probed, Some("tag"))
            .boxed()
            .parse_with_state(tokens.split_spanned(eoi), &mut state)
            .into_result()
            .expect_err("both alternatives fail at mi");
        let [error] = errors.as_slice() else {
            panic!("one error expected: {errors:?}");
        };
        let expectations = error.expectations();
        let [group] = expectations.as_slice() else {
            panic!("the KU group expected: {error:?}");
        };
        assert!(
            format!("{:?}", group.tokens).contains(&format!("{:?}", Cmavo::Ku)),
            "{error:?}"
        );
        assert!(
            format!("{:?}", group.reason).contains("\"tag\""),
            "the KU group carries the tag label: {error:?}"
        );

        let mut state = ParserState::new(words, &options);
        let errors = lookahead(not(cmavo(Cmavo::Mi)).boxed(), Some("tag"))
            .boxed()
            .parse_with_state(tokens.split_spanned(eoi), &mut state)
            .into_result()
            .expect_err("the not refuses mi");
        let [error] = errors.as_slice() else {
            panic!("one error expected: {errors:?}");
        };
        assert!(!error.has_expectations(), "{error:?}");
    }

    /// A failing `not` names the token at the probe position as the one found, not the end
    /// of input.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn failing_not_names_the_token_at_the_probe_position() {
        use super::generated_runtime::not;
        use super::parser_core::{Input, Parser, custom};
        use super::tokens::spanned_tokens;

        let words = segment_words_with_modifiers("mi ku do").unwrap();
        let words: &'static [Token] = Box::leak(syntax_tokens(&words).into_boxed_slice());
        let tokens: &'static [SpannedToken] = Box::leak(spanned_tokens(words).into_boxed_slice());
        let eoi = SimpleSpan::from(tokens[2].span.end..tokens[2].span.end);
        let skip = || {
            custom(|input| {
                let _ = input.next();
                Ok(())
            })
            .boxed()
        };
        let parser = skip().ignore_then(not(skip())).boxed();
        let options = ParseOptions::default();
        let mut state = ParserState::new(words, &options);
        let errors = parser
            .parse_with_state(tokens.split_spanned(eoi), &mut state)
            .into_result()
            .expect_err("the not fails");
        let [error] = errors.as_slice() else {
            panic!("one error expected: {errors:?}");
        };
        assert_eq!(error.span().start, tokens[1].span.start, "{error:?}");
        let Some(data!(SyntaxFound::Token(found))) = error.found().map(|found| found.as_data())
        else {
            panic!("the failure names a token: {error:?}");
        };
        assert_eq!(*found, words[1], "{error:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn diagnostic_checkpoint_rejects_mismatched_frame_marks() {
        for mismatch in 0..4 {
            let mut state = ParserState::new(&[], &ParseOptions::default());
            if mismatch != 0 {
                state.begin_syntax_memo_rule_frame();
            }
            let checkpoint = state.diagnostic_checkpoint();
            match mismatch {
                0 | 1 => state.begin_syntax_memo_rule_frame(), // None/Some or depth mismatch
                2 => {
                    state.finish_syntax_memo_rule_frame();
                } // Some/None
                3 => {
                    // same depth, different identity
                    state.finish_syntax_memo_rule_frame();
                    state.begin_syntax_memo_rule_frame();
                }
                _ => unreachable!(),
            }
            let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                state.restore_diagnostics(checkpoint);
            }));
            assert!(result.is_err(), "mismatch {mismatch} must fail closed");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn diagnostic_restore_empty_checkpoint_clears_frame_and_replay_state() {
        let mut state = ParserState::new(&[], &ParseOptions::default());
        let checkpoint = state.diagnostic_checkpoint();
        state.begin_syntax_memo_rule_frame();
        state.observe_syntax_rule(RuleInstance::new("empty-restore", synthetic_location(0)));
        state.record_diagnostic_candidate(synthetic_failure(
            (0..0).into(),
            "transient diagnostic",
            TokenLocation::eof(0),
        ));
        state.finish_syntax_memo_rule_frame();
        assert!(state.diagnostic_candidates.len() > 0);
        state.restore_diagnostics(checkpoint);
        assert!(state.diagnostic_candidates.len() == 0);
        assert!(state.applied_syntax_diagnostic_log.is_empty());
        assert!(state.replayed_syntax_diagnostic_observations.is_empty());
        assert!(state.syntax_memo_rule_frames.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn diagnostic_restore_many_candidates_at_one_eof_restores_order_without_rebuilding() {
        let mut state = ParserState::new(&[], &ParseOptions::default());
        for index in 0..64 {
            let error = SyntaxParseError::expected(
                (0..0).into(),
                vec![new!(crate::SyntaxExpectedToken::Named(format!(
                    "token-{index}"
                )))],
            )
            .at_site(FailureSite::new(
                synthetic_location(0),
                synthetic_location(0),
            ));
            state.record_diagnostic_candidate(error);
        }
        let checkpoint = state.diagnostic_checkpoint();
        let expected = state.diagnostic_candidates_snapshot();
        let expected_mark = checkpoint.candidate_mark;
        state.record_diagnostic_candidate(
            SyntaxParseError::expected(
                (1..1).into(),
                vec![new!(crate::SyntaxExpectedToken::EndOfInput)],
            )
            .at_site(FailureSite::new(
                synthetic_location(1),
                synthetic_location(1),
            )),
        );
        assert_eq!(state.diagnostic_candidates.len(), 1);

        state.restore_diagnostics(checkpoint);

        assert_eq!(state.diagnostic_candidates.mark(), expected_mark);
        assert_eq!(state.diagnostic_candidates.len(), 64);
        for (actual, expected) in state.diagnostic_candidates.iter().zip(&expected) {
            assert!(actual.same_parser_candidate(expected));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn diagnostic_capture_survives_global_suppression_and_preserving_start_is_local() {
        for recovered in [false, true] {
            let mut state = if recovered {
                boundary_recovery_test_state().0
            } else {
                ParserState::new(&[], &ParseOptions::default())
            };
            let empty = state.diagnostic_checkpoint();
            state.record_diagnostic_candidate(synthetic_failure(
                (2..2).into(),
                "far",
                synthetic_location(2),
            ));
            state.begin_syntax_memo_rule_frame();
            state.observe_syntax_rule(RuleInstance::new("near", synthetic_location(0)));
            let context = state.syntax_memo_context();
            let near = synthetic_failure((1..1).into(), "near", synthetic_location(1))
                .with_rule_context("description", (0..1).into());
            state.record_diagnostic_candidate(near.clone());
            assert_eq!(state.diagnostic_candidates[0].span().start, 2);
            state.store_syntax_memo_success(
                "near",
                TokenLocation::eof(0),
                context,
                TokenLocation::eof(0),
                SyntaxMemoValue::from_shared(Rc::new(())),
                Vec::new(),
            );
            state.finish_syntax_memo_rule_frame();
            state.restore_diagnostics(empty);
            state.begin_syntax_memo_rule_frame();
            let context = state.syntax_memo_context();
            let hit = state
                .syntax_memo_success("near", TokenLocation::eof(0), context)
                .expect("actual suppressed-child memo hit");
            let effects = state.apply_syntax_memo_success(hit);
            state.replay_syntax_memo_side_effects(&effects.side_effects);
            state.finish_syntax_memo_rule_frame();
            assert_eq!(state.diagnostic_candidates.len(), 1);
            assert!(state.diagnostic_candidates[0].same_report_content(&near));

            state.begin_syntax_memo_rule_frame();
            state.observe_syntax_rule(RuleInstance::new("retaining-parent", synthetic_location(0)));
            let checkpoint = state.diagnostic_checkpoint();
            state.begin_syntax_memo_rule_frame();
            state.observe_syntax_rule(RuleInstance::new("mixed-child", synthetic_location(0)));
            state.record_diagnostic_candidate(near);
            let retained = synthetic_failure((2..2).into(), "retained", synthetic_location(2))
                .with_rule_context("sumti", (0..2).into());
            state.record_diagnostic_candidate(retained.clone());
            state.finish_syntax_memo_rule_frame();
            state.restore_diagnostics_preserving_location(checkpoint, synthetic_location(2));
            assert_eq!(state.diagnostic_candidates.len(), 1);
            assert!(state.diagnostic_candidates[0].same_report_content(&retained));
            // The removed child stays as a region restricted to the kept start, for the
            // recovery frame ranks, and the retained candidate is recorded again for the
            // report.
            let frame = state.syntax_memo_rule_frames.last().unwrap();
            assert_eq!(frame.diagnostic_observations.len(), 2);
            assert!(matches!(
                frame.diagnostic_observations[0].as_data(),
                data!(SyntaxDiagnosticObservation::Restricted { start, .. }) if *start == synthetic_location(2)
            ));
            match frame.diagnostic_observations[1].as_data() {
                data!(SyntaxDiagnosticObservation::Preserved(error)) => {
                    assert!(error.same_report_content(&retained))
                }
                _ => panic!("must recapture only retained leaf"),
            }
            state.finish_syntax_memo_rule_frame();
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn diagnostic_shared_nodes_distinguish_overlapping_trial_frame_ids() {
        let mut session = SyntaxRecoveryMemoSession::new();
        let directive = RecoveryDirective::new(
            RuleInstance::new("owner", synthetic_location(0)),
            TokenLocation::eof(0),
            TokenLocation::eof(0),
            ResumeTarget::Field { step: 0 },
            0,
            SyntaxError::NotImplemented,
        );
        let mut first = ParserState::new_with_recovery(
            &[],
            None,
            &ParseOptions::default(),
            std::slice::from_ref(&directive),
            session.begin_trial(SyntaxMemoGrade::Full),
            None,
            None,
        );
        first.begin_syntax_memo_rule_frame();
        first.observe_syntax_rule(RuleInstance::new("first", synthetic_location(0)));
        first.record_diagnostic_candidate(
            synthetic_failure((0..0).into(), "first", TokenLocation::eof(0))
                .with_rule_context("description", (0..0).into()),
        );
        let (_, earlier) = first.current_syntax_memo_observations();
        let earlier = earlier.unwrap();
        first.finish_syntax_memo_rule_frame();
        session.finish_trial(1);
        let mut second = ParserState::new_with_recovery(
            &[],
            None,
            &ParseOptions::default(),
            std::slice::from_ref(&directive),
            session.begin_trial(SyntaxMemoGrade::Full),
            None,
            None,
        );
        second.begin_syntax_memo_rule_frame();
        second.observe_syntax_rule(RuleInstance::new("second", synthetic_location(0)));
        second.record_diagnostic_candidate(
            synthetic_failure((0..0).into(), "second", TokenLocation::eof(0))
                .with_rule_context("sumti", (0..0).into()),
        );
        let (_, later) = second.current_syntax_memo_observations();
        let later = later.unwrap();
        match (earlier.observations.id, later.observations.id) {
            (
                SyntaxDiagnosticObservationId::Recovered {
                    trial_id: a,
                    frame_id: x,
                },
                SyntaxDiagnosticObservationId::Recovered {
                    trial_id: b,
                    frame_id: y,
                },
            ) => {
                assert_eq!(x, y, "deliberately overlapping frame counters");
                assert_ne!(a, b, "shared-store trial allocator separates states");
            }
            _ => panic!("both nodes must originate in recovered trials"),
        }
        second.finish_syntax_memo_rule_frame();
        let reset = second.diagnostic_checkpoint();
        second.begin_syntax_memo_rule_frame();
        second.replay_syntax_diagnostic_observations(Some(&earlier), &SharedStack::empty());
        second.finish_syntax_memo_rule_frame();
        let combined = second.diagnostic_candidates_snapshot();
        assert_eq!(combined.len(), 2);
        second.restore_diagnostics(reset);
        assert_eq!(second.diagnostic_candidates.len(), 1);
        second.begin_syntax_memo_rule_frame();
        second.replay_syntax_diagnostic_observations(Some(&earlier), &SharedStack::empty());
        second.finish_syntax_memo_rule_frame();
        assert_eq!(second.diagnostic_candidates.len(), 2);
        assert!(
            second
                .diagnostic_candidates
                .iter()
                .zip(&combined)
                .all(|(a, b)| a.same_report_content(b))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn incomplete_boundary_resync_is_retracted_before_driver_acceptance() {
        let (mut state, _store) = boundary_recovery_test_state();
        let action = state.boundary_resync_field_action_after_failure(
            RuleInstance::new("owner", synthetic_location(0)),
            0,
            TokenLocation::eof(0),
        );
        let (kind, item, resume_token_index) = action.into_parts();
        assert_eq!(kind, RecoveryFieldActionKind::BoundaryResync);
        assert!(item.is_some());
        assert_eq!(resume_token_index, Some(synthetic_location(3)));
        assert_eq!(state.consumed_recovery_directives(), 1);
        assert!(
            state
                .recovery_trial
                .as_ref()
                .is_some_and(|trial| trial.active_directive.is_some())
        );

        // Model a second failure before generated traversal reaches the resume
        // field. Finishing the failed attempt makes the fired directive pending
        // again, so #533 cannot accept a stranded half-consumed chain.
        let finish = state.finish();
        assert_eq!(finish.unconsumed_recovery_directives, 1);
        assert!(finish.effective_fail_token_indices.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn consumed_boundary_resync_rejects_intersecting_insensitive_sibling_memo() {
        let (mut state, store) = boundary_recovery_test_state();
        let node = Rc::new(new!(SyntaxRuleObservationNode {
            id: SyntaxRuleObservationNodeId(NonZeroUsize::MIN),
            observation: RuleInstance::new("sibling", synthetic_location(0)),
            observed_bounds: RuleObservationBounds::new(
                synthetic_location(0),
                synthetic_location(0),
            ),
            children: SyntaxRuleObservationChildren::from_vec(Vec::new()),
        }));
        let mut store = store.borrow_mut();
        let memo = |start_location, end_location| {
            new!(SyntaxMemoSuccess {
                history_serial: 0,
                start_location,
                end_location,
                observed_failure_upper_bound: end_location,
                recovery_index: 0,
                consumed_recovery_directives: 0,
                effective_fail_token_indices: Vec::new(),
                value: SyntaxMemoValue::from_shared(Rc::new(())),
                side_effects: SyntaxMemoSideEffects {
                    warnings: WarningSegment::from_vec(Vec::new()),
                    accepted_construction_trace: MemoAcceptedConstructionTrace::default(),
                    recovery_checkpoint_observations: None,
                    caller_rules: SharedStack::empty(),
                    diagnostic_observations: None,
                },
                rule_observation_node: Some(Rc::clone(&node)),
            })
        };
        store.insensitive_successes.insert(
            RuleInstance::new("intersecting", synthetic_location(1)),
            memo(synthetic_location(1), synthetic_location(2)),
        );
        store.insensitive_successes.insert(
            RuleInstance::new("disjoint", synthetic_location(3)),
            memo(synthetic_location(3), synthetic_location(4)),
        );
        drop(store);

        let trial = state
            .recovery_trial
            .as_mut()
            .expect("the boundary test state is a recovery trial");
        trial.consumed_directives = 1;
        trial
            .effective_fail_token_indices
            .push(TokenLocation::eof(0));
        trial.abandoned_ranges.push(BoundaryAbandonedRange::new(
            TokenLocation::eof(0),
            synthetic_location(3),
        ));
        state.begin_syntax_memo_rule_frame();
        let context = state.syntax_memo_context();
        assert!(
            state
                .syntax_memo_success("intersecting", synthetic_location(1), context)
                .is_none(),
            "a sibling memo evaluated inside the abandoned range is stale",
        );
        assert!(
            state
                .syntax_memo_success("disjoint", synthetic_location(3), context)
                .is_some(),
            "memo reuse outside the abandoned range remains available",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn incremental_checkpoint_index_keeps_minimum_and_ordered_unique_witness() {
        let instance = RuleInstance::new("observed", synthetic_location(7));
        let token = synthetic_location(11);
        let mut index = RecoveryCheckpointIndex::default();
        for (field, kind) in [
            (5, RecoveryCheckpointKind::FieldStart),
            (2, RecoveryCheckpointKind::Trailing),
            (5, RecoveryCheckpointKind::FieldStart),
        ] {
            index.record(RecoveryCheckpoint::new(instance, token, field, kind));
        }
        assert_eq!(index.checkpoints.len(), 2);
        assert_eq!(index.checkpoints[0].field_index, 5);
        assert_eq!(index.checkpoints[1].field_index, 2);
        assert!(!index.contains_local_exact_site(instance, token, ResumeTarget::Field { step: 1 }));
        assert!(index.contains_local_exact_site(instance, token, ResumeTarget::Field { step: 2 }));
        assert!(!index.contains_local_exact_site(
            RuleInstance::new("observed", synthetic_location(8)),
            token,
            ResumeTarget::Field { step: 5 }
        ));
        assert!(!index.contains_local_exact_site(
            instance,
            synthetic_location(12),
            ResumeTarget::Field { step: 5 }
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_checkpoint_index_retains_records_from_rewound_alternatives() {
        use super::parser_core::{Input, Parser, custom};
        use super::tokens::spanned_tokens;
        let words: Vec<Token> = Vec::new();
        let tokens = spanned_tokens(&words);
        let mut state = ParserState::new_with_recovery_branches(&words, &ParseOptions::default());
        let location = TokenLocation::eof(0);
        let instance = RuleInstance::new("observed", location);
        let parser = custom(move |input| {
            let first = input.save();
            input.state().record_recovery_checkpoint(
                instance,
                location,
                5,
                RecoveryCheckpointKind::FieldStart,
            );
            input.rewind(first);
            let second = input.save();
            input.state().record_recovery_checkpoint(
                instance,
                location,
                2,
                RecoveryCheckpointKind::Trailing,
            );
            input.rewind(second);
            input.state().record_recovery_checkpoint(
                instance,
                location,
                5,
                RecoveryCheckpointKind::FieldStart,
            );
            Ok::<(), Failure<'_>>(())
        });
        parser
            .parse_with_state(
                tokens.as_slice().split_spanned(SimpleSpan::from(0..0)),
                &mut state,
            )
            .into_result()
            .expect("the synthetic alternatives complete");
        let mut finish = state.finish();
        let index = finish.tracked_recovery_checkpoints();
        assert!(!index.contains_local_exact_site(
            instance,
            location,
            ResumeTarget::Field { step: 1 }
        ));
        assert!(index.contains_local_exact_site(
            instance,
            location,
            ResumeTarget::Field { step: 2 }
        ));
        assert!(!index.contains_local_exact_site(
            RuleInstance::new("other", location),
            location,
            ResumeTarget::Field { step: 5 }
        ));
        assert!(!index.contains_local_exact_site(
            instance,
            synthetic_location(1),
            ResumeTarget::Field { step: 5 }
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_checkpoint_index_preserves_exact_site_semantics() {
        let checkpoints = vec![
            RecoveryCheckpoint::new(
                RuleInstance::new("observed", synthetic_location(7)),
                synthetic_location(11),
                4,
                RecoveryCheckpointKind::Trailing,
            ),
            RecoveryCheckpoint::new(
                RuleInstance::new("observed", synthetic_location(7)),
                synthetic_location(11),
                1,
                RecoveryCheckpointKind::FieldStart,
            ),
        ];
        let index = RecoveryCheckpointIndex::from_checkpoints(checkpoints);

        assert!(!index.contains_local_exact_site(
            RuleInstance::new("observed", synthetic_location(7)),
            synthetic_location(11),
            ResumeTarget::Field { step: 0 }
        ));
        assert!(index.contains_local_exact_site(
            RuleInstance::new("observed", synthetic_location(7)),
            synthetic_location(11),
            ResumeTarget::Field { step: 1 }
        ));
        assert!(index.contains_local_exact_site(
            RuleInstance::new("observed", synthetic_location(7)),
            synthetic_location(11),
            ResumeTarget::Field { step: 4 }
        ));
        assert!(!index.contains_local_exact_site(
            RuleInstance::new("other", synthetic_location(7)),
            synthetic_location(11),
            ResumeTarget::Field { step: 4 }
        ));
        assert!(!index.contains_local_exact_site(
            RuleInstance::new("observed", synthetic_location(8)),
            synthetic_location(11),
            ResumeTarget::Field { step: 4 }
        ));
        assert!(!index.contains_local_exact_site(
            RuleInstance::new("observed", synthetic_location(7)),
            synthetic_location(12),
            ResumeTarget::Field { step: 4 }
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_checkpoint_collection_deduplicates_captured_ranges() {
        let first = RecoveryCheckpoint::new(
            RuleInstance::new("first", synthetic_location(0)),
            synthetic_location(1),
            2,
            RecoveryCheckpointKind::FieldStart,
        );
        let second = RecoveryCheckpoint::new(
            RuleInstance::new("second", synthetic_location(0)),
            synthetic_location(2),
            3,
            RecoveryCheckpointKind::Trailing,
        );
        let mut collection = RecoveryCheckpointCollection::new();
        collection.record(first.clone(), None);
        let frame_start = collection.observation_count();
        collection.record(first.clone(), Some(frame_start));
        collection.record(first.clone(), Some(frame_start));
        collection.record(second.clone(), Some(frame_start));

        assert_eq!(collection.observation_count(), 3);
        assert_eq!(
            collection.capture_range(frame_start, 3).as_ref(),
            [first.clone(), second.clone()],
            "an observation before the frame does not suppress the frame's copy",
        );
        let sibling_start = collection.observation_count();
        collection.record(first.clone(), Some(sibling_start));
        assert_eq!(
            collection.capture_range(sibling_start, 4).as_ref(),
            [first.clone()],
            "a sibling frame receives its own observation range",
        );
        assert_eq!(collection.into_checkpoints(), [first, second]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn memo_checkpoint_observations_share_child_nodes_and_replay_recursively() {
        let (mut state, store) = boundary_recovery_test_state();
        let parent_checkpoint = RecoveryCheckpoint::new(
            RuleInstance::new("parent", synthetic_location(0)),
            synthetic_location(1),
            1,
            RecoveryCheckpointKind::FieldStart,
        );
        let child_checkpoint = RecoveryCheckpoint::new(
            RuleInstance::new("child", synthetic_location(0)),
            synthetic_location(2),
            2,
            RecoveryCheckpointKind::Trailing,
        );

        state.begin_syntax_memo_rule_frame();
        let parent_context = state.syntax_memo_context();
        state.observe_syntax_rule(RuleInstance::new("parent-memo", synthetic_location(0)));
        state.record_recovery_checkpoint(
            parent_checkpoint.instance,
            parent_checkpoint.token_index,
            parent_checkpoint.field_index,
            parent_checkpoint.kind,
        );

        state.begin_syntax_memo_rule_frame();
        let child_context = state.syntax_memo_context();
        state.observe_syntax_rule(RuleInstance::new("child-memo", synthetic_location(0)));
        state.record_recovery_checkpoint(
            child_checkpoint.instance,
            child_checkpoint.token_index,
            child_checkpoint.field_index,
            child_checkpoint.kind,
        );
        state.store_syntax_memo_success(
            "child-memo",
            TokenLocation::eof(0),
            child_context,
            TokenLocation::eof(0),
            SyntaxMemoValue::from_shared(Rc::new(())),
            Vec::new(),
        );
        state.finish_syntax_memo_rule_frame();

        state.store_syntax_memo_success(
            "parent-memo",
            TokenLocation::eof(0),
            parent_context,
            TokenLocation::eof(0),
            SyntaxMemoValue::from_shared(Rc::new(())),
            Vec::new(),
        );
        state.finish_syntax_memo_rule_frame();

        let store_ref = store.borrow();
        let child_observations = Rc::clone(
            store_ref
                .insensitive_successes
                .get(&RuleInstance::new("child-memo", TokenLocation::eof(0)))
                .and_then(|memo| memo.side_effects.recovery_checkpoint_observations.as_ref())
                .expect("the child memo retained checkpoint observations"),
        );
        let parent_observations = Rc::clone(
            store_ref
                .insensitive_successes
                .get(&RuleInstance::new("parent-memo", TokenLocation::eof(0)))
                .and_then(|memo| memo.side_effects.recovery_checkpoint_observations.as_ref())
                .expect("the parent memo retained checkpoint observations"),
        );
        assert_eq!(
            parent_observations.checkpoints.as_ref(),
            [parent_checkpoint.clone()],
        );
        assert_eq!(parent_observations.children.len(), 1);
        assert!(Rc::ptr_eq(
            &parent_observations.children[0],
            &child_observations,
        ));
        assert_eq!(
            child_observations.checkpoints.as_ref(),
            [child_checkpoint.clone()],
        );
        drop(store_ref);

        state
            .recovery_checkpoint_collection
            .full_mut()
            .expect("the recovery state tracks checkpoints")
            .clear();
        state.begin_syntax_memo_rule_frame();
        let replay_context = state.syntax_memo_context();
        let hit = state
            .syntax_memo_success("parent-memo", TokenLocation::eof(0), replay_context)
            .expect("the parent memo can be reused");
        let replay = state.apply_syntax_memo_success(hit);
        state.replay_syntax_memo_side_effects(&replay.side_effects);
        state.finish_syntax_memo_rule_frame();
        assert_eq!(
            match state.recovery_checkpoint_collection {
                RecoveryCheckpointStorage::Full(collection) => collection.into_checkpoints(),
                _ => panic!("the recovery state tracks checkpoint observations"),
            },
            [parent_checkpoint, child_checkpoint],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn memo_side_effects_retain_duplicate_checkpoint_observations() {
        let (mut state, store) = boundary_recovery_test_state();
        let checkpoint = RecoveryCheckpoint::new(
            RuleInstance::new("observed", synthetic_location(0)),
            synthetic_location(1),
            2,
            RecoveryCheckpointKind::FieldStart,
        );
        state.record_recovery_checkpoint(
            checkpoint.instance,
            checkpoint.token_index,
            checkpoint.field_index,
            checkpoint.kind,
        );

        state.begin_syntax_memo_rule_frame();
        let context = state.syntax_memo_context();
        state.observe_syntax_rule(RuleInstance::new("memo", synthetic_location(0)));
        state.record_recovery_checkpoint(
            checkpoint.instance,
            checkpoint.token_index,
            checkpoint.field_index,
            checkpoint.kind,
        );
        state.store_syntax_memo_success(
            "memo",
            TokenLocation::eof(0),
            context,
            TokenLocation::eof(0),
            SyntaxMemoValue::from_shared(Rc::new(())),
            Vec::new(),
        );
        state.finish_syntax_memo_rule_frame();

        let store = store.borrow();
        let memo = store
            .insensitive_successes
            .get(&RuleInstance::new("memo", TokenLocation::eof(0)))
            .expect("the insensitive memo was stored");
        assert_eq!(
            memo.side_effects
                .recovery_checkpoint_observations
                .as_ref()
                .expect("the memo retained its checkpoint observations")
                .checkpoints
                .as_ref(),
            [checkpoint.clone()],
            "the memo must replay observations that were already globally deduplicated",
        );
        assert!(
            memo.side_effects
                .recovery_checkpoint_observations
                .as_ref()
                .expect("the memo retained its checkpoint observations")
                .children
                .is_empty(),
        );
        drop(store);

        state
            .recovery_checkpoint_collection
            .full_mut()
            .expect("the recovery state tracks checkpoints")
            .clear();
        state.begin_syntax_memo_rule_frame();
        let replay_context = state.syntax_memo_context();
        let hit = state
            .syntax_memo_success("memo", TokenLocation::eof(0), replay_context)
            .expect("the insensitive memo can be reused");
        let replay = state.apply_syntax_memo_success(hit);
        state.replay_syntax_memo_side_effects(&replay.side_effects);
        state.finish_syntax_memo_rule_frame();
        assert_eq!(
            match state.recovery_checkpoint_collection {
                RecoveryCheckpointStorage::Full(collection) => collection.into_checkpoints(),
                _ => panic!("the recovery state tracks checkpoint observations"),
            },
            [checkpoint],
            "a fresh trial receives the checkpoint from the memo replay",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_observation_target_index_cache_tracks_pending_suffix() {
        let source = "mi klama";
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let directives = [
            RecoveryDirective::new(
                RuleInstance::new("a", synthetic_location(0)),
                TokenLocation::eof(0),
                synthetic_location(1),
                ResumeTarget::Field { step: 0 },
                0,
                SyntaxError::NotImplemented,
            ),
            RecoveryDirective::new(
                RuleInstance::new("b", synthetic_location(0)),
                TokenLocation::eof(0),
                synthetic_location(1),
                ResumeTarget::Field { step: 0 },
                1,
                SyntaxError::NotImplemented,
            ),
            RecoveryDirective::new(
                RuleInstance::new("a", synthetic_location(0)),
                TokenLocation::eof(0),
                synthetic_location(1),
                ResumeTarget::Field { step: 0 },
                2,
                SyntaxError::NotImplemented,
            ),
        ];
        let mut session = SyntaxRecoveryMemoSession::new();
        let trial = session.begin_trial(SyntaxMemoGrade::Full);
        let mut state = ParserState::new_with_recovery(
            &tokens,
            Some(&IndexedSource::borrowed(source)),
            &ParseOptions::default(),
            &directives,
            trial,
            None,
            None,
        );
        let nodes = [
            Rc::new(new!(SyntaxRuleObservationNode {
                id: SyntaxRuleObservationNodeId(NonZeroUsize::new(1).unwrap()),
                observation: RuleInstance::new("a", synthetic_location(0)),
                observed_bounds: RuleObservationBounds::new(
                    synthetic_location(0),
                    synthetic_location(0),
                ),
                children: SyntaxRuleObservationChildren::from_vec(vec![]),
            })),
            Rc::new(new!(SyntaxRuleObservationNode {
                id: SyntaxRuleObservationNodeId(NonZeroUsize::new(2).unwrap()),
                observation: RuleInstance::new("b", synthetic_location(0)),
                observed_bounds: RuleObservationBounds::new(
                    synthetic_location(0),
                    synthetic_location(0),
                ),
                children: SyntaxRuleObservationChildren::from_vec(vec![]),
            })),
            Rc::new(new!(SyntaxRuleObservationNode {
                id: SyntaxRuleObservationNodeId(NonZeroUsize::new(3).unwrap()),
                observation: RuleInstance::new("c", synthetic_location(0)),
                observed_bounds: RuleObservationBounds::new(
                    synthetic_location(0),
                    synthetic_location(0),
                ),
                children: SyntaxRuleObservationChildren::from_vec(vec![]),
            })),
        ];
        let a = Rc::new(new!(SyntaxRuleObservationNode {
            id: SyntaxRuleObservationNodeId(NonZeroUsize::new(4).unwrap()),
            observation: RuleInstance::new("a", synthetic_location(0)),
            observed_bounds: RuleObservationBounds::new(
                synthetic_location(0),
                synthetic_location(0),
            ),
            children: SyntaxRuleObservationChildren::from_vec(vec![Rc::clone(&nodes[1])]),
        }));

        assert_eq!(
            state.syntax_rule_observation_latest_recovery_target_index(&a),
            Some(2),
        );
        assert_eq!(
            state.syntax_rule_observation_latest_recovery_target_index(&nodes[1]),
            Some(1),
        );
        assert_eq!(
            state.syntax_rule_observation_latest_recovery_target_index(&nodes[2]),
            None,
        );
        assert!(!state.syntax_rule_observations_are_insensitive(&a));
        let trial = state
            .recovery_trial
            .as_mut()
            .expect("the boundary test state is a recovery trial");
        trial.consumed_directives = 3;
        trial.effective_fail_token_indices = vec![TokenLocation::eof(0); 3];
        assert!(state.syntax_rule_observations_are_insensitive(&a));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn boundary_scan_does_not_escape_through_nested_tuhe_i() {
        let source = "tu'e mi ku .i do tu'u .i mi klama";
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let scan = RecoveryTokenScan::new(&tokens);
        let i_anchor = [generated::generated_model::SyntaxGrammarAnchorToken::Cmavo(
            Cmavo::I,
        )];
        let inner_i = tokens
            .iter()
            .position(|token| token.is_cmavo(Cmavo::I))
            .expect("nested I exists");
        let outer_i = tokens
            .iter()
            .rposition(|token| token.is_cmavo(Cmavo::I))
            .expect("outer I exists");
        assert_ne!(inner_i, outer_i);

        let index = RecoveryAnchorIndex::new(synthetic_location(1));
        for base_depth in [0, 1] {
            assert_eq!(
                index.scan(&scan, base_depth, &i_anchor),
                scan_for_recovery_anchor_reference(
                    &scan,
                    synthetic_location(1),
                    base_depth,
                    &i_anchor,
                ),
            );
        }
        assert_eq!(
            index.scan(&scan, 0, &i_anchor),
            Some(TokenLocation::at_index(outer_i, tokens.len())),
            "an outer owner must ignore the I inside TUhE",
        );
        assert_eq!(
            index.scan(&scan, 1, &i_anchor),
            Some(TokenLocation::at_index(inner_i, tokens.len())),
            "the nested text owner may use its same-depth I",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn co_spanned_dialect_tokens_retain_distinct_warning_anchor_indices() {
        let dialect = parse_dialect_definition("(jboponei)").expect("built-in dialect parses");
        let source = "mi cusku po do klama";
        let words = segment_words_with_modifiers_with_options_and_source_id(
            source,
            &MorphologyOptions::default().with_dialect_definition(&dialect),
            None,
        )
        .expect("valid dialect morphology");
        let options = ParseOptions::default().with_dialect_definition(&dialect);
        let tokens = syntax_tokens(&words);
        let first_sibling_index = tokens
            .windows(2)
            .position(|pair| pair[0].source_spans() == pair[1].source_spans())
            .expect("jboponei po expands to co-spanned lo and su'u");
        let second_sibling_index = first_sibling_index + 1;

        let generated_indices = first_anchor_token_indices(tokens.iter().map(Token::identity));
        assert_eq!(
            generated_warning_anchor_index(
                &generated_indices,
                tokens.len(),
                &tokens[second_sibling_index],
            ),
            second_sibling_index,
        );
        let state = ParserState::new(&tokens, &options);
        assert_eq!(
            state.anchor_index(&tokens[second_sibling_index]),
            second_sibling_index,
        );
    }

    #[test]
    #[ignore = "requires the owner document path in JBOTCI_ISSUE_463_REPRO"]
    #[requires(true)]
    #[ensures(true)]
    fn owner_repro_unbounded_completion_reaches_the_deep_cut() {
        run_on_fixture_worker_stack(|| {
            let path = std::env::var_os("JBOTCI_ISSUE_463_REPRO")
                .expect("set JBOTCI_ISSUE_463_REPRO to the private owner-document path");
            let source = fs::read_to_string(path).expect("owner document should be readable");
            let phrase_start = source
                .find("mukti lo nu")
                .expect("owner document should contain the issue #463 completion phrase");
            let prefix_end = phrase_start + "mukti ".len();
            let prefix = &source[..prefix_end];
            let words = segment_words_with_modifiers(prefix)
                .expect("the owner-document prefix should have valid morphology");
            let options = ParseOptions::default();
            let tokens = syntax_tokens(&words);
            let cut_byte = tokens
                .last()
                .and_then(tokens::word_byte_range)
                .map(|range| range.end)
                .expect("the non-empty prefix should have a final syntax token");
            assert_eq!(
                cut_byte,
                phrase_start + "mukti".len(),
                "the syntax cut must follow mukti immediately before the current lo seed",
            );
            // Diagnostics recovery uses this prefix and no completion sentinel.
            // Sentinel completion appends the sentinel and asks for that cut.
            // The cut names the sentinel token by its position.
            // Both parses share the recovery memo across trials.
            // Completion then replays the winning chain once.
            // A parse that clears the memo between sentinel trials repeats that work.
            let recover = |parse_tokens: Vec<Token>, cut: Option<CompletionCut>| {
                let tracked = match cut {
                    Some(cut) => {
                        generated::generated_model::parse_text_detailed_tracked_attempt_for_expected_continuations(
                            &parse_tokens,
                            &options,
                            cut,
                            None,
                        )
                    }
                    None => generated::generated_model::parse_entry_detailed_tracked_attempt(
                        SyntaxParseEntry::Text,
                        &parse_tokens,
                        &options,
                    ),
                };
                let data!(GeneratedParsedTextDetailedAttempt {
                    result,
                    trace,
                    continuation_expectations: _,
                }) = tracked.into_data();
                let failure = match result {
                    Ok(_) => panic!("the prefix fails the strict root parser"),
                    Err(failure) => failure,
                };
                recover_after_strict_failure(
                    SyntaxParseEntry::Text,
                    parse_tokens,
                    None,
                    &options,
                    failure,
                    trace,
                    cut,
                    None,
                )
            };

            // This release run records 241 trials, 339,587 recovery stores, and
            // 366,875 syntax stores. The recorded owner run has the same counts.
            // The ceiling is 2 times the trials and 3 times each store count.
            // A parse that does not reuse the syntax memo passes 1,100,625 syntax stores.
            let baseline_budget = crate::ParserWorkBudget {
                trials: Some(482),
                recovery_memo_stores: Some(1_018_761),
                syntax_memo_stores: Some(1_100_625),
            };
            let diagnostics_run =
                with_parser_work_budget(baseline_budget, || recover(tokens.clone(), None));
            let crate::ParserWorkRun {
                result: diagnostics,
                work: diagnostics_work,
            } = diagnostics_run;
            let data!(RecoveryParseOutcome::Recovered { .. }) = diagnostics.into_data() else {
                panic!("diagnostics recovery did not finish");
            };

            let mut completion_tokens = tokens;
            completion_tokens.push(expected_continuation_sentinel(cut_byte));
            let cut = CompletionCut::new(completion_tokens.len());
            assert!(
                diagnostics_work.trials > 0,
                "diagnostics recovery recorded no trials"
            );
            assert!(
                diagnostics_work.recovery_memo_stores > 0,
                "diagnostics recovery recorded no recovery memo stores"
            );
            assert!(
                diagnostics_work.syntax_memo_stores > 0,
                "diagnostics recovery recorded no syntax memo stores"
            );
            // A release run records completion stores at 1.91 times the diagnostics stores.
            // The two parses record the same trial count.
            // Diagnostics recovery keeps one memo across its trials.
            // Sentinel completion does that search, then replays the winning chain once.
            // The replay builds a fresh memo, and that walk is about as large as the search.
            // Two times the diagnostics count sits about 5 percent above this measurement.
            // The caps are 3 times the diagnostics counts, so the replay can grow and the
            // test still passes. Those counts are above 0, so the caps are above 0.
            // A parse that clears the memo between sentinel trials repeats the search on
            // every trial, far above 3 times.
            // The completion parse installs these caps before it walks.
            // The charge panics inside that walk when a count passes its cap.
            let completion_budget = crate::ParserWorkBudget {
                trials: Some(
                    diagnostics_work
                        .trials
                        .checked_mul(3)
                        .expect("the trial cap overflows"),
                ),
                recovery_memo_stores: Some(
                    diagnostics_work
                        .recovery_memo_stores
                        .checked_mul(3)
                        .expect("the recovery store cap overflows"),
                ),
                syntax_memo_stores: Some(
                    diagnostics_work
                        .syntax_memo_stores
                        .checked_mul(3)
                        .expect("the syntax store cap overflows"),
                ),
            };
            let completion_run = with_parser_work_budget(completion_budget, || {
                recover(completion_tokens, Some(cut))
            });
            let crate::ParserWorkRun {
                result: recovered,
                work: completion_work,
            } = completion_run;
            let data!(RecoveryParseOutcome::Recovered {
                parse,
                continuation_cut_reached,
                ..
            }) = recovered.into_data()
            else {
                panic!("unbounded recovery finishes");
            };
            assert!(
                continuation_cut_reached,
                "unbounded recovery must reach the requested completion cut",
            );
            // This owner document's winning recovery reports 49 errors.
            assert_eq!(
                parse.errors.len(),
                49,
                "the winning recovery must retain every prior owner-document error",
            );
            assert!(
                completion_work.trials > 0,
                "sentinel completion recorded no trials"
            );
            assert!(
                completion_work.recovery_memo_stores > 0,
                "sentinel completion recorded no recovery memo stores"
            );
            assert!(
                completion_work.syntax_memo_stores > 0,
                "sentinel completion recorded no syntax memo stores"
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_basic_predicate_with_leading_and_tail_terms() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("do mamta mi").expect("valid morphology");

            let parsed = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");

            assert!(format!("{:?}", parsed.parse_tree).contains("Paragraph"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_model_strict_parser_parses_basic_text() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("mi klama").expect("valid morphology");
            let tokens = syntax_tokens(&words);

            let parsed = generated::generated_model::parse_text(&tokens, &ParseOptions::default())
                .expect("valid generated-model syntax");
            let mut visitor = GeneratedModelNoopVisitor;
            generated::generated_model::TreeNode::visit_in_order(&parsed, &mut visitor);

            let regular_text = parsed;
            assert!(regular_text.paragraphs.is_some());
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_model_strict_parser_keeps_leading_i_statement_marker() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("i mi klama").expect("valid morphology");
            let tokens = syntax_tokens(&words);

            let parsed = generated::generated_model::parse_text(&tokens, &ParseOptions::default())
                .expect("valid generated-model syntax");
            let regular_text = parsed;

            assert_eq!(regular_text.leading_i_statements.len(), 1);
            assert!(regular_text.paragraphs.is_some());
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_generated_model_round_trips_representative_valid_sources() {
        run_on_normal_stack(|| {
            for source in [
                "mi klama",
                "i mi klama",
                "do mamta mi",
                "lo gerku cu batci lo nanmu",
            ] {
                let words = segment_words_with_modifiers(source).expect("valid morphology");
                let parsed =
                    crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                        .expect("valid syntax");
                let valid = parsed.parse_tree.as_ref().clone();
                let recovered =
                    generated::generated_model::recovered::TextSyntax::from_valid(valid.clone());

                assert_eq!(recovered.recovery_error_slots(), 0);
                assert_eq!(recovered.clone().try_into_valid(), Ok(valid.clone()));

                let mut valid_spans = Vec::new();
                valid.visit_source_spans(&mut |span| valid_spans.push(span.clone()));
                let mut recovered_spans = Vec::new();
                recovered.visit_source_spans(&mut |span| recovered_spans.push(span.clone()));
                assert_eq!(recovered_spans, valid_spans);

                let json = serde_json::to_string(&recovered)
                    .expect("recovered valid tree should serialize");
                let decoded: generated::generated_model::recovered::TextSyntax =
                    serde_json::from_str(&json).expect("recovered valid tree should deserialize");
                assert_eq!(decoded, recovered);
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_generated_model_error_slots_block_strict_conversion() {
        run_on_normal_stack(|| {
            let (tree, skipped_item, _missing_item, _missing_span) =
                recovered_text_with_skipped_and_missing_slots();

            assert_eq!(tree.recovery_error_slots(), 2);
            assert_eq!(tree.invalid_error_slots(), 1);
            assert_eq!(tree.missing_error_slots(), 1);
            let error = tree
                .try_into_valid()
                .expect_err("error slots must prevent strict conversion");
            assert_eq!(error.item, skipped_item);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_generated_model_visits_recovery_spans_in_tree_order() {
        run_on_normal_stack(|| {
            let (tree, _skipped_item, _missing_item, missing_span) =
                recovered_text_with_skipped_and_missing_slots();

            let mut spans = Vec::new();
            tree.visit_source_spans(&mut |span| spans.push(span.clone()));

            assert_eq!(spans.len(), 2);
            assert_eq!((spans[0].byte_start, spans[0].byte_end), (0, 2));
            assert_eq!(spans[1], missing_span);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_generated_model_error_slots_serde_round_trip() {
        run_on_normal_stack(|| {
            let (tree, _skipped_item, _missing_item, _missing_span) =
                recovered_text_with_skipped_and_missing_slots();

            let json =
                serde_json::to_string(&tree).expect("recovered tree with errors should serialize");
            let decoded: generated::generated_model::recovered::TextSyntax =
                serde_json::from_str(&json).expect("recovered tree with errors should deserialize");

            assert_eq!(decoded, tree);
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovered_text_with_skipped_and_missing_slots() -> (
        generated::generated_model::recovered::TextSyntax,
        SyntaxRecoveryItem,
        SyntaxRecoveryItem,
        jbotci_source::SourceSpan,
    ) {
        let source = "mi";
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let skipped_token = tokens[0].clone();
        let skipped_item = new!(SyntaxRecoveryItem::SkippedTokens {
            error_index: 0,
            tokens: Vec1::try_from_vec(vec![skipped_token]).expect("one skipped token"),
        });
        let missing_span = jbotci_source::IndexedSource::borrowed(source)
            .span_from_bytes(
                None,
                jbotci_source::ByteOffset(2),
                jbotci_source::ByteOffset(2),
            )
            .expect("valid zero-width source span");
        let missing_item = new!(SyntaxRecoveryItem::MissingRequiredField {
            error_index: 1,
            span: Arc::new(missing_span.clone()),
            expected: "paragraphs".to_owned(),
        });

        let missing_paragraphs =
            generated::generated_model::recovered::Recovered::error(missing_item.clone());
        let tree = generated::generated_model::recovered::TextSyntax {
            leading_nai: generated::generated_model::recovered::RecoveredField::clean(Vec::new()),
            leading_cmevla: generated::generated_model::recovered::RecoveredField::clean(Vec::new()),
            leading_indicators: generated::generated_model::recovered::RecoveredField::clean(
                Vec::new(),
            ),
            leading_free_modifiers: generated::generated_model::recovered::RecoveredField::clean(
                Vec::new(),
            ),
            leading_connective: generated::generated_model::recovered::RecoveredField::clean(None),
            leading_i_statements: generated::generated_model::recovered::RecoveredField::clean(
                Vec::new(),
            ),
            paragraphs: generated::generated_model::recovered::RecoveredField::prefixed(
                vec1::vec1![generated::generated_model::recovered::RecoveryError::new(
                    skipped_item.clone()
                )],
                Some(Arc::new(missing_paragraphs)),
            ),
            trailing: generated::generated_model::recovered::NodeTrailing::empty(),
        };
        (tree, skipped_item, missing_item, missing_span)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_model_reports_farthest_soft_failure_before_eof() {
        run_on_fixture_worker_stack(|| {
            let source = "cadga fa lo nu ro lo prenu goi ko'a cu troci lo nu ko'a tarti lo ko ce'u xendo ije cnikansa ro lo jmive ta'i lo racli";
            let words = segment_words_with_modifiers(source).expect("valid morphology");
            let tokens = syntax_tokens(&words);

            let error = generated::generated_model::parse_text(&tokens, &ParseOptions::default())
                .expect_err("syntax should reject the malformed description tail");
            let SyntaxError::Parse {
                byte_start,
                byte_end,
                expected,
                contexts,
                ..
            } = error
            else {
                panic!("expected syntax parse error");
            };

            assert_eq!(byte_start, 68);
            assert_eq!(byte_end, 72);
            assert!(!expected.iter().any(|item| item == "end of input"));
            assert_eq!(
                contexts.first().map(|context| context.construct.as_str()),
                Some("description tail")
            );
        });
    }

    #[invariant(true)]
    struct GeneratedModelNoopVisitor;

    impl<'tree> jbotci_tree::TreeVisitor<'tree> for GeneratedModelNoopVisitor {
        type Node = generated::generated_model::NodeRef<'tree>;
        type Atom = generated::generated_model::AtomRef<'tree>;
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn recovery_anchor_metadata_snapshot() -> String {
        let mut snapshot = String::new();
        writeln!(
            &mut snapshot,
            "rules: {}",
            generated::generated_model::SYNTAX_GRAMMAR_RECOVERY_ANCHORS.len()
        )
        .expect("writing to string cannot fail");
        for metadata in generated::generated_model::SYNTAX_GRAMMAR_RECOVERY_ANCHORS {
            writeln!(&mut snapshot, "rule {}", metadata.rule)
                .expect("writing to string cannot fail");
            for first in metadata.first {
                writeln!(
                    &mut snapshot,
                    "  first {} conditions {}",
                    format_anchor_tokens(first.tokens),
                    format_anchor_conditions(first.conditions),
                )
                .expect("writing to string cannot fail");
            }
            for field in metadata.fields {
                writeln!(
                    &mut snapshot,
                    "  field {} {}",
                    field.field_index, field.field_name
                )
                .expect("writing to string cannot fail");
                for anchor in field.anchors {
                    let boundary = if anchor.boundary_resync {
                        " boundary-resync"
                    } else {
                        ""
                    };
                    writeln!(
                        &mut snapshot,
                        "    resume {} origin {:?}{} start {} conditions {}",
                        anchor.resume_field,
                        anchor.origin,
                        boundary,
                        format_anchor_tokens(anchor.start_tokens),
                        format_anchor_conditions(anchor.conditions),
                    )
                    .expect("writing to string cannot fail");
                }
            }
            for site in metadata.closing_sites {
                writeln!(
                    &mut snapshot,
                    "  close {} {} {:?} node {} conditions {}",
                    site.parser_step,
                    site.field_name,
                    site.cmavo,
                    site.constructor,
                    format_anchor_conditions(site.conditions),
                )
                .expect("writing to string cannot fail");
            }
        }
        writeln!(&mut snapshot, "subtext-containers").expect("writing to string cannot fail");
        for container in generated::generated_model::SYNTAX_GRAMMAR_SUBTEXT_CONTAINERS {
            writeln!(
                &mut snapshot,
                "  {} opener {} {} text {} closer {} {}",
                container.rule,
                container.opener_field,
                format_anchor_tokens(container.opener_tokens),
                container.text_field,
                container.closer_field,
                format_anchor_tokens(container.closer_tokens),
            )
            .expect("writing to string cannot fail");
        }
        snapshot
    }

    #[requires(true)]
    #[ensures(ret.starts_with('['))]
    fn format_anchor_tokens(
        tokens: &[generated::generated_model::SyntaxGrammarAnchorToken],
    ) -> String {
        let mut rendered = String::new();
        rendered.push('[');
        for (index, token) in tokens.iter().enumerate() {
            if index > 0 {
                rendered.push_str(", ");
            }
            match token {
                generated::generated_model::SyntaxGrammarAnchorToken::Cmavo(cmavo) => {
                    write!(&mut rendered, "Cmavo({cmavo:?})")
                        .expect("writing to string cannot fail");
                }
                generated::generated_model::SyntaxGrammarAnchorToken::Selmaho(selmaho) => {
                    write!(&mut rendered, "Selmaho({selmaho:?})")
                        .expect("writing to string cannot fail");
                }
            }
        }
        rendered.push(']');
        rendered
    }

    #[requires(true)]
    #[ensures(ret.starts_with('['))]
    fn format_anchor_conditions(
        conditions: &[generated::generated_model::SyntaxGrammarCondition],
    ) -> String {
        let mut rendered = String::new();
        rendered.push('[');
        for (index, condition) in conditions.iter().enumerate() {
            if index > 0 {
                rendered.push_str(", ");
            }
            write!(
                &mut rendered,
                "{}Feature({:?})",
                if condition.negated { "!" } else { "" },
                condition.feature
            )
            .expect("writing to string cannot fail");
        }
        rendered.push(']');
        rendered
    }

    #[requires(!rule.is_empty())]
    #[ensures(ret.rule == rule)]
    fn generated_anchor_metadata(
        rule: &str,
    ) -> &'static generated::generated_model::SyntaxGrammarRuleAnchorMetadata {
        generated::generated_model::syntax_grammar_anchor_metadata_by_rule_name(rule)
            .expect("generated anchor metadata exists")
    }

    #[requires(true)]
    #[ensures(true)]
    fn anchor_tokens_contain(
        tokens: &[generated::generated_model::SyntaxGrammarAnchorToken],
        token: generated::generated_model::SyntaxGrammarAnchorToken,
    ) -> bool {
        tokens.contains(&token)
    }

    #[requires(!rule.is_empty())]
    #[requires(!field.is_empty())]
    #[ensures(true)]
    fn assert_field_anchor_contains(
        rule: &str,
        field: &str,
        token: generated::generated_model::SyntaxGrammarAnchorToken,
    ) {
        let metadata = generated_anchor_metadata(rule);
        let field_metadata = metadata
            .fields
            .iter()
            .find(|field_metadata| field_metadata.field_name == field)
            .expect("field metadata exists");
        assert!(
            field_metadata
                .anchors
                .iter()
                .any(|anchor| anchor_tokens_contain(anchor.start_tokens, token)),
            "{rule}.{field} does not contain anchor token {token:?}",
        );
    }

    #[requires(!rule.is_empty())]
    #[requires(!field.is_empty())]
    #[ensures(true)]
    fn assert_field_anchor_contains_origin(
        rule: &str,
        field: &str,
        token: generated::generated_model::SyntaxGrammarAnchorToken,
        origin: generated::generated_model::SyntaxGrammarAnchorOrigin,
    ) {
        let metadata = generated_anchor_metadata(rule);
        let field_metadata = metadata
            .fields
            .iter()
            .find(|field_metadata| field_metadata.field_name == field)
            .expect("field metadata exists");
        assert!(
            field_metadata.anchors.iter().any(|anchor| {
                anchor.origin == origin && anchor_tokens_contain(anchor.start_tokens, token)
            }),
            "{rule}.{field} does not contain {origin:?} anchor token {token:?}",
        );
    }

    #[requires(!rule.is_empty())]
    #[requires(!field.is_empty())]
    #[ensures(true)]
    fn assert_field_anchor_is_boundary(
        rule: &str,
        field: &str,
        token: generated::generated_model::SyntaxGrammarAnchorToken,
    ) {
        let metadata = generated_anchor_metadata(rule);
        let field_metadata = metadata
            .fields
            .iter()
            .find(|field_metadata| field_metadata.field_name == field)
            .expect("field metadata exists");
        assert!(
            field_metadata.anchors.iter().any(|anchor| {
                anchor.boundary_resync && anchor_tokens_contain(anchor.start_tokens, token)
            }),
            "{rule}.{field} does not mark anchor token {token:?} as a recovery boundary",
        );
    }

    #[requires(!rule.is_empty())]
    #[ensures(ret.rule == rule)]
    fn subtext_container(
        rule: &str,
    ) -> &'static generated::generated_model::SyntaxGrammarSubtextContainer {
        generated::generated_model::SYNTAX_GRAMMAR_SUBTEXT_CONTAINERS
            .iter()
            .find(|container| container.rule == rule)
            .expect("subtext container exists")
    }

    #[requires(!rule.is_empty())]
    #[ensures(true)]
    fn assert_subtext_container(
        rule: &str,
        opener_field: usize,
        opener: generated::generated_model::SyntaxGrammarAnchorToken,
        text_field: usize,
        closer_field: usize,
        closer: generated::generated_model::SyntaxGrammarAnchorToken,
    ) {
        let container = subtext_container(rule);
        assert_eq!(container.opener_field, opener_field);
        assert_eq!(container.text_field, text_field);
        assert_eq!(container.closer_field, closer_field);
        assert!(anchor_tokens_contain(container.opener_tokens, opener));
        assert!(anchor_tokens_contain(container.closer_tokens, closer));
    }

    #[requires(!rule.is_empty())]
    #[ensures(!ret.is_empty())]
    fn enum_rule_branches(
        rule: &str,
    ) -> BTreeMap<&'static str, &'static [generated::generated_model::SyntaxGrammarCondition]> {
        let metadata = generated::generated_model::syntax_grammar_rule_by_name(rule)
            .unwrap_or_else(|| panic!("grammar rule `{rule}` exists"));
        assert_eq!(metadata.kind, "enum", "`{rule}` is an enum rule");
        metadata
            .fields
            .iter()
            .map(|field| {
                assert_eq!(field.kind, "variant", "`{rule}` lists only branches");
                (field.name, field.conditions)
            })
            .collect()
    }

    /// The calls of a parser expression `choice((rule(arguments).ignored(), ...))`, written
    /// without whitespace as the rule metadata records it: each called rule with its argument
    /// names, in order. Any other shape of the expression fails the calling test.
    #[requires(!parser.chars().any(char::is_whitespace))]
    #[ensures(ret.iter().all(|(rule, _)| !rule.is_empty()))]
    fn ignored_choice_calls(parser: &str) -> Vec<(&str, Vec<&str>)> {
        let arms = parser
            .strip_prefix("choice((")
            .and_then(|rest| rest.strip_suffix("))"))
            .unwrap_or_else(|| panic!("`{parser}` is a `choice((...))` expression"));
        let mut calls = Vec::new();
        let mut depth = 0usize;
        let mut start = 0;
        for (index, character) in arms.char_indices() {
            match character {
                '(' => depth += 1,
                ')' => depth -= 1,
                ',' if depth == 0 => {
                    calls.push(&arms[start..index]);
                    start = index + 1;
                }
                _ => {}
            }
        }
        calls.push(&arms[start..]);
        calls
            .into_iter()
            .filter(|call| !call.is_empty())
            .map(|call| {
                let call = call
                    .strip_suffix(").ignored()")
                    .unwrap_or_else(|| panic!("`{call}` is an ignored rule call"));
                let (rule, arguments) = call
                    .split_once('(')
                    .unwrap_or_else(|| panic!("`{call}` calls a rule"));
                let arguments = if arguments.is_empty() {
                    Vec::new()
                } else {
                    arguments.split(',').collect()
                };
                (rule, arguments)
            })
            .collect()
    }

    /// Guards the copy of camxes-exp's `sumti_6` tier in `exp_sumti_6_guard` (#982).
    ///
    /// The guard of the raw-mex quantifier calls the arms of `sumti_base` that carry no outer
    /// quantifier. It cannot splice them: the two quantifier-bearing arms sit between them in
    /// `sumti_base`, and moving those arms to the front changes recovered readings. So the guard
    /// lists the arms itself, and this test keeps the list in step with `sumti_base`. It fails
    /// when the guard misses an arm, has an extra arm, calls the arms in another order, or calls
    /// an arm with other parser arguments than `sumti_base` passes. An arm under a feature
    /// condition fails it too, because the guard has no way to gate one arm.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn exp_sumti_6_guard_calls_the_sumti_6_arms_of_sumti_base() {
        const QUANTIFIER_BEARING_ARMS: [&str; 2] = [
            "descriptor_with_outer_quantifier_sumti",
            "descriptor_without_gadri_sumti",
        ];
        let rule = |name: &str| {
            generated::generated_model::syntax_grammar_rule_by_name(name)
                .unwrap_or_else(|| panic!("grammar rule `{name}` exists"))
        };
        let sumti_base = rule("sumti_base");
        assert_eq!(sumti_base.kind, "enum");
        for excluded in QUANTIFIER_BEARING_ARMS {
            assert!(
                sumti_base.fields.iter().any(|field| field.name == excluded),
                "`sumti_base` still has the excluded arm `{excluded}`",
            );
        }
        let expected = sumti_base
            .fields
            .iter()
            .filter(|field| !QUANTIFIER_BEARING_ARMS.contains(&field.name))
            .map(|field| {
                assert!(
                    field.conditions.is_empty(),
                    "the guard cannot gate the `sumti_base` arm `{}`",
                    field.name,
                );
                assert!(
                    !sumti_base.arguments.contains(&field.name),
                    "the `sumti_base` arm `{}` is a rule call, not a parser argument",
                    field.name,
                );
                // An enum branch calls its rule with the rule's declared arguments, by name.
                (field.name, rule(field.name).arguments.to_vec())
            })
            .collect::<Vec<_>>();

        let guard = rule("exp_sumti_6_guard");
        assert_eq!(guard.kind, "alias");
        assert_eq!(
            guard.arguments, sumti_base.arguments,
            "the guard has the parser arguments of `sumti_base`",
        );
        let [parser] = guard.fields else {
            panic!("an alias has one parser field");
        };
        assert_eq!(
            ignored_choice_calls(parser.parser),
            expected,
            "`exp_sumti_6_guard` drifted from the `sumti_6` arms of `sumti_base`",
        );
    }

    /// Guards the one leaf inventory of the term hierarchy that a splice cannot share.
    ///
    /// Every level of the term ladders gets the variants of the level below it through a
    /// `splice` entry, so the levels agree by construction (#797). `normal_term_atom` cannot
    /// splice `simple_term`: it has the same leaves in the same order, except that the two
    /// absorption-guarded tag leaves are replaced by their unguarded `nonabs` twins. This test
    /// fails when a leaf is added to only one of the two rules, when the leaf order differs, and
    /// when a shared leaf has different feature conditions in the two rules.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn normal_term_atom_swaps_only_the_guarded_tag_leaves() {
        let ordered_branches = |rule: &str| {
            let branches = enum_rule_branches(rule);
            generated::generated_model::syntax_grammar_rule_by_name(rule)
                .expect("the rule exists")
                .fields
                .iter()
                .map(|field| (field.name, branches[field.name]))
                .collect::<Vec<_>>()
        };
        let expected = ordered_branches("simple_term")
            .into_iter()
            .map(|(leaf, conditions)| {
                let leaf = match leaf {
                    "tagged_sumti_term" => "nonabs_tagged_sumti_term",
                    "fa_chain_tagged_sumti_term" => "nonabs_fa_chain_tagged_sumti_term",
                    leaf => leaf,
                };
                (leaf, conditions)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            ordered_branches("normal_term_atom"),
            expected,
            "`normal_term_atom` drifted from the leaves of `simple_term`",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn experimental_mex_free_modifier_start_sets_exclude_false_starts() {
        use generated::generated_model::SyntaxGrammarAnchorToken::{
            Cmavo as AnchorCmavo, Selmaho as AnchorSelmaho,
        };

        let rules = generated::generated_model::SYNTAX_GRAMMAR_RECOVERY_ANCHORS;
        let peho = rules
            .iter()
            .find(|rule| rule.rule == "exp_peho_forethought_call_mekso")
            .expect("the PEhO-only rule exists");
        assert_eq!(peho.first.len(), 1);
        assert_eq!(peho.first[0].tokens, &[AnchorCmavo(Cmavo::Peho)]);

        let fuha = rules
            .iter()
            .find(|rule| rule.rule == "exp_reverse_polish_mex")
            .expect("the reverse Polish rule exists");
        assert_eq!(fuha.first.len(), 1);
        assert_eq!(fuha.first[0].tokens, &[AnchorCmavo(Cmavo::Fuha)]);

        let false_starts = [
            AnchorCmavo(Cmavo::Ke),
            AnchorCmavo(Cmavo::Maho),
            AnchorCmavo(Cmavo::Nahu),
            AnchorSelmaho(Selmaho::A),
            AnchorSelmaho(Selmaho::Guha),
            AnchorSelmaho(Selmaho::Vuhu),
        ];
        for name in [
            "exp_mex_2",
            "exp_mex_2_mai_probe",
            "exp_mex_2_mai_free_modifier",
            "free_modifier",
        ] {
            let rule = rules
                .iter()
                .find(|rule| rule.rule == name)
                .expect("the experimental mex rule exists");
            assert!(
                rule.first
                    .iter()
                    .any(|first| { first.tokens.contains(&AnchorCmavo(Cmavo::Fuha)) }),
                "{name} must admit FUhA"
            );
            for first in rule.first {
                assert!(
                    first
                        .tokens
                        .iter()
                        .all(|token| !false_starts.contains(token)),
                    "{name} contains a false start"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn i_boundary_metadata_uses_the_declared_connection_tiers() {
        use generated::generated_model::SyntaxGrammarAnchorToken::Cmavo as AnchorCmavo;

        for rule in [
            "statement_join",
            "standard_bo_statement_connective",
            "exp_bo_statement_connective",
        ] {
            let metadata = generated_anchor_metadata(rule);
            assert!(!metadata.first.is_empty(), "{rule}");
            for start in metadata.first {
                assert_eq!(start.tokens, &[AnchorCmavo(Cmavo::I)], "{rule}");
            }
        }
        let paragraph = generated_anchor_metadata("paragraph");
        assert!(
            paragraph
                .first
                .iter()
                .all(|start| { !start.tokens.contains(&AnchorCmavo(Cmavo::I)) })
        );
        for rule in ["statement_join", "bo_statement_connection"] {
            let metadata = generated_anchor_metadata(rule);
            assert_eq!(metadata.fields.len(), 3, "{rule}");
            assert_eq!(metadata.fields[2].field_name, "trailing_statement");
            assert_eq!(metadata.fields[2].field_index, 2);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_recovery_anchor_metadata_snapshot_matches() {
        let snapshot = recovery_anchor_metadata_snapshot();
        let path = Path::new(RECOVERY_ANCHOR_SNAPSHOT_PATH);
        if std::env::var_os("JBOTCI_UPDATE_RECOVERY_ANCHOR_SNAPSHOT").is_some() {
            fs::write(path, &snapshot).expect("snapshot can be updated");
        }
        let expected = fs::read_to_string(path).expect("checked-in recovery anchor snapshot");
        assert_eq!(snapshot, expected);
    }

    /// The closing sites come from the annotations of the grammar. The anchors come from the field
    /// parsers, so each closing step must also have an anchor that can start with its word.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn closing_sites_match_the_field_parsers() {
        use std::collections::BTreeSet;

        use generated::generated_model::{
            GENERATED_MODEL_ELIDABLE_TERMINATORS, SYNTAX_GRAMMAR_RECOVERY_ANCHORS,
            SyntaxGrammarAnchorToken, syntax_grammar_closing_site,
        };

        let mut words = BTreeSet::new();
        let mut count = 0;
        for metadata in SYNTAX_GRAMMAR_RECOVERY_ANCHORS {
            for site in metadata.closing_sites {
                count += 1;
                words.insert(format!("{:?}", site.cmavo));
                assert_eq!(site.rule, metadata.rule);
                assert!(
                    metadata.fields.iter().any(|field| {
                        field.field_name == site.field_name
                            && field.anchors.iter().any(|anchor| {
                                anchor.resume_field == site.parser_step
                                    && anchor
                                        .start_tokens
                                        .contains(&SyntaxGrammarAnchorToken::Cmavo(site.cmavo))
                            })
                    }),
                    "{site:?}"
                );
                assert_eq!(
                    syntax_grammar_closing_site(site.constructor, site.field_name)
                        .map(|found| found.cmavo),
                    Some(site.cmavo),
                    "{site:?}"
                );
            }
        }
        let mut expected = GENERATED_MODEL_ELIDABLE_TERMINATORS
            .iter()
            .map(|terminator| format!("{:?}", terminator.cmavo))
            .collect::<BTreeSet<_>>();
        assert_eq!(expected.len(), 23);
        expected.extend([format!("{:?}", Cmavo::Fihau), format!("{:?}", Cmavo::Foi)]);
        assert_eq!(words, expected);
        assert_eq!(count, 78);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_recovery_anchor_metadata_spot_checks() {
        use generated::generated_model::SyntaxGrammarAnchorOrigin::{
            FieldFirst, LiteralRun, RepetitionElementFirst,
        };
        use generated::generated_model::SyntaxGrammarAnchorToken::{
            Cmavo as AnchorCmavo, Selmaho as AnchorSelmaho,
        };

        assert_eq!(
            generated::generated_model::SYNTAX_GRAMMAR_RECOVERY_ANCHORS.len(),
            generated::generated_model::SYNTAX_GRAMMAR_RULES.len()
        );

        assert_field_anchor_contains(
            "descriptor_with_gadri_sumti",
            "tail",
            AnchorCmavo(Cmavo::Ku),
        );
        assert_field_anchor_contains(
            "abstraction_tanru_unit",
            "subbridi",
            AnchorCmavo(Cmavo::Kei),
        );
        assert_field_anchor_contains(
            "restrictive_bridi_relative_clause",
            "subbridi",
            AnchorCmavo(Cmavo::Kuho),
        );
        assert_field_anchor_contains("selbri_simple_bridi_tail", "terms", AnchorCmavo(Cmavo::Vau));
        assert_field_anchor_contains(
            "paragraph_statement_sequence",
            "following",
            AnchorCmavo(Cmavo::I),
        );
        assert_field_anchor_is_boundary(
            "paragraph_statement_sequence",
            "initial",
            AnchorCmavo(Cmavo::I),
        );
        assert_field_anchor_contains(
            "text_paragraph_with_additional_niho",
            "additional_niho",
            AnchorSelmaho(Selmaho::Niho),
        );
        assert_field_anchor_contains_origin(
            "descriptor_with_gadri_sumti",
            "tail",
            AnchorCmavo(Cmavo::Ku),
            LiteralRun,
        );
        assert_field_anchor_contains_origin(
            "descriptor_with_gadri_sumti",
            "tail",
            AnchorCmavo(Cmavo::Noi),
            FieldFirst,
        );
        assert_field_anchor_contains_origin(
            "paragraph_statement_sequence",
            "following",
            AnchorCmavo(Cmavo::I),
            RepetitionElementFirst,
        );

        assert_subtext_container(
            "text_quote",
            0,
            AnchorCmavo(Cmavo::Lu),
            1,
            2,
            AnchorCmavo(Cmavo::Lihu),
        );
        assert_subtext_container(
            "parenthetical_text",
            0,
            AnchorSelmaho(Selmaho::To),
            1,
            2,
            AnchorCmavo(Cmavo::Toi),
        );
        assert_subtext_container(
            "text_group_statement",
            1,
            AnchorCmavo(Cmavo::Tuhe),
            2,
            3,
            AnchorCmavo(Cmavo::Tuhu),
        );
        for container in generated::generated_model::SYNTAX_GRAMMAR_SUBTEXT_CONTAINERS {
            assert!(
                single_literal_closer(container.closer_tokens).is_some(),
                "{} must have one literal closer",
                container.rule
            );
        }
        for cmavo in Cmavo::ALL {
            let mut closers = Vec::new();
            for container in generated::generated_model::SYNTAX_GRAMMAR_SUBTEXT_CONTAINERS {
                let opens = container
                    .opener_tokens
                    .iter()
                    .any(|anchor| recovery_anchor_matches_cmavo(*anchor, Some(*cmavo)));
                if opens {
                    closers.push(single_literal_closer(container.closer_tokens));
                }
            }
            assert!(
                closers.len() <= 1,
                "{cmavo:?} matches more than one subtext pair"
            );
            let expected = closers.first().copied().flatten();
            assert_eq!(syntax_text_closer_for_opener(*cmavo), expected, "{cmavo:?}");
        }
        assert_eq!(syntax_text_closer_for_opener(Cmavo::Lahau), None);
        assert_eq!(syntax_text_closer_for_opener(Cmavo::Tuhai), None);
        assert_eq!(syntax_text_closer_for_opener(Cmavo::Tohi), Some(Cmavo::Toi));

        for token in [AnchorCmavo(Cmavo::Doi), AnchorSelmaho(Selmaho::Coi)] {
            assert!(
                generated_anchor_metadata("vocative_free_modifier")
                    .first
                    .iter()
                    .any(|entry| entry.conditions.is_empty() && entry.tokens.contains(&token)),
                "the vocative marker must start without the modifier feature: {token:?}",
            );
        }
        let vocative =
            generated::generated_model::syntax_grammar_rule_by_name("vocative_free_modifier")
                .expect("the vocative rule exists");
        let generated::generated_model::SyntaxGrammarRecoveryExpr::WithFreeModifiers {
            condition: Some(condition),
            ..
        } = vocative.fields[0].recovery
        else {
            panic!("the modifier boundary must keep its feature condition");
        };
        assert_eq!(
            condition.feature,
            jbotci_dialect::DialectFeature::UnrestrictedFree,
        );
        assert!(!condition.negated);
        for rule in ["text", "statement", "sumti", "selbri"] {
            assert!(
                !generated_anchor_metadata(rule).first.is_empty(),
                "{rule} should have non-empty FIRST metadata",
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_v1_anchor_origin_filter_ignores_field_first() {
        use generated::generated_model::SyntaxGrammarAnchorOrigin::{
            FieldFirst, LiteralRun, RepetitionElementFirst,
        };

        assert!(recovery_anchor_origin_is_v1(LiteralRun));
        assert!(recovery_anchor_origin_is_v1(RepetitionElementFirst));
        assert!(!recovery_anchor_origin_is_v1(FieldFirst));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_anchor_conditions_respect_dialect_features() {
        use generated::generated_model::SyntaxGrammarCondition;

        let unrestricted_free = [SyntaxGrammarCondition {
            feature: jbotci_dialect::DialectFeature::UnrestrictedFree,
            negated: false,
        }];
        let baseline_env =
            generated_runtime::SyntaxGrammarEnv::from_options(&ParseOptions::default());
        let unrestricted = parse_dialect_definition("(+UNRESTRICTED-FREE)")
            .expect("unrestricted-free dialect parses");
        let unrestricted_env = generated_runtime::SyntaxGrammarEnv::from_options(
            &ParseOptions::default().with_dialect_definition(&unrestricted),
        );

        assert!(!recovery_conditions_match(&unrestricted_free, baseline_env));
        assert!(recovery_conditions_match(
            &unrestricted_free,
            unrestricted_env
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejects_stray_cu() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("cu").expect("valid morphology");

            let error = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect_err("invalid");

            assert!(matches!(error, SyntaxError::Parse { .. }));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_grouped_math_operator() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("li re ke su'i ke'e ci du li mu")
                .expect("valid morphology");

            let parsed = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");

            assert!(format!("{:#?}", parsed.parse_tree).contains("GroupedMeksoOperator"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_bo_connected_math_operator() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("li re su'i je bo vu'u ci du li mu")
                .expect("valid morphology");

            let parsed = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");

            assert!(format!("{:#?}", parsed.parse_tree).contains("Bo"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_pehe_termset_with_cehe_connectives_under_contracts() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers(
                "mi klama le zarci ce'e le briju pe'e je le zdani ce'e le ckule",
            )
            .expect("valid morphology");

            let parsed = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");
            let raw = format!("{:?}", parsed.parse_tree);

            assert!(raw.contains("PeheTermsetConnection"));
            assert!(raw.contains("PeheTermsetConnectionContinuation"));
            assert!(raw.contains("pe'e"));
            assert!(raw.contains("je"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_emphasized_goha_relation_under_contracts() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("le lojbo cu ba'e du le loglo")
                .expect("valid morphology");

            let parsed = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");
            let raw = format!("{:?}", parsed.parse_tree);

            assert!(raw.contains("Emphasized"));
            assert!(raw.contains("du"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_statement_connective_with_flattened_fiho_relation_under_contracts() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("i fi'o ke broda brode bo mi klama")
                .expect("valid morphology");

            let parsed = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");
            let raw = format!("{:?}", parsed.parse_tree);

            assert!(raw.contains("StandardParagraphBoConnective"));
            assert!(raw.contains("FihoTense"));
            assert!(raw.contains("GroupedTanruUnit"));
            assert!(raw.contains("fi'o"));
            assert!(raw.contains("bróda"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_fiho_modal_with_full_linked_selbri() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("mi tavla fi'o tavla be do fe'u do")
                .expect("valid morphology");

            let parsed = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");
            let raw = format!("{:?}", parsed.parse_tree);

            assert!(raw.contains("FihoTense"));
            assert!(raw.contains("LinkedTanruUnit"));
            assert!(raw.contains("Linkargs"));
            assert!(raw.contains("be"));
            assert!(raw.contains("fe'u"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_connected_fiho_tags_as_one_tagged_term() {
        run_on_normal_stack(|| {
            let words =
                segment_words_with_modifiers(".e'a casnu fi'o selsnu ja fi'o bangu la lojban")
                    .expect("valid morphology");

            let parsed = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");
            let raw = format!("{:?}", parsed.parse_tree);

            assert!(raw.contains("TaggedSumtiTerm"));
            assert!(raw.contains("ConnectedTenseModal"));
            assert!(raw.contains("ConnectedTenseModalContinuation"));
            assert!(raw.contains("sél"));
            assert!(raw.contains("snu"));
            assert!(raw.contains("bángu"));
            assert!(!raw.contains("TermConnection"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn keeps_i_connectives_out_of_tail_terms() {
        run_on_normal_stack(|| {
            let raw = parse_tree_debug("mi ca pilno .ije ca'o nelci", &ParseOptions::default());

            assert!(raw.contains("StatementConnection"));
            assert!(raw.contains("leading_statement"));
            assert!(raw.contains("trailing_statement"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn classifies_mohi_as_spatial_movement_not_koha() {
        run_on_normal_stack(|| {
            let raw = parse_tree_debug(
                "le verba mo'i ri'u cadzu le bisli",
                &ParseOptions::default(),
            );

            assert!(raw.contains("TaggedSelbri"));
            assert!(raw.contains("mo'i"));
            assert!(!raw.contains("ProSumti(WithFreeModifiers { value: Plain(PlainWord(Cmavo { phonemes: Phonemes { text: \"mo'i\" }"));

            let words = segment_words_with_modifiers("da poi palci vimo'i selklama")
                .expect("valid morphology");
            assert!(
                crate::parse_syntax_tree_with_options(&words, &ParseOptions::default()).is_err()
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_joik_connective_cases() {
        run_on_normal_stack(|| {
            for source in [
                "la djeimyz. cebo la djordj. bruna remei",
                "mi joibo do cu broda",
                "ju'a nai cy pa ka ce'u ce ke do ke'e simxu cy no kei",
            ] {
                parse_source(source, &ParseOptions::default());
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn text_envelope_keeps_initial_indicators_and_boundaries() {
        run_on_normal_stack(|| {
            for source in [
                "ui mi klama",
                "cai mi klama",
                "ui nai mi klama",
                "fu'e ui mi klama",
                "fu'e cai mi klama",
                "fu'e da'o mi klama",
                "fu'e fu'o mi klama",
                "da'o mi klama",
                "fu'o mi klama",
                "ui da'o fu'o mi klama",
                "fu'e ui nai cai mi klama",
                "nai fu'e ui mi klama",
                "fu'e ui",
                "da'o",
                "fu'o",
                "ui bu",
                "ba'e fu'e ui mi klama",
                "fu'e ui fu'o mi klama",
                "mi fu'e ui klama",
                "y mi klama",
                ".alis. ui mi klama",
                ".alis. fu'e ui mi klama",
                ".alis. mi klama",
            ] {
                parse_source(source, &ParseOptions::default());
            }
            // Token attachment remains the subject of #1029 and #1030.
            for source in [
                "fu'e",
                "fu'e mi klama",
                "mi fu'e klama",
                "da'o nai mi klama",
            ] {
                parse_source(source, &ParseOptions::default());
            }
            let words = segment_words_with_modifiers("ui .alis. mi klama").unwrap();
            assert!(
                crate::parse_syntax_tree_with_options(&words, &ParseOptions::default()).is_err()
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn standard_indicator_controls_keep_attachment_and_reject_other_daho() {
        run_on_normal_stack(|| {
            for source in [
                "fu'e .ui mi klama fu'o",
                "mi da'o klama",
                "mi fu'e nai klama",
            ] {
                let parsed = parse_source(source, &ParseOptions::default());
                assert!(
                    parsed.warnings.is_empty(),
                    "{source}: {:?}",
                    parsed.warnings
                );
            }
            for source in ["mi dai'o klama", "mi do'ai klama"] {
                let words = segment_words_with_modifiers(source).expect("valid morphology");
                let error = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                    .expect_err("other DAhO members are not indicators");
                let diagnostic = error.to_diagnostic(None, source);
                assert_eq!(diagnostic.code, "syntax.unexpected-cmavo", "{source}");
                let column = jbotci_source::IndexedSource::borrowed(source)
                    .lf_location(jbotci_source::ScalarOffset(
                        diagnostic.primary_label().span.char_start,
                    ))
                    .column;
                assert_eq!(column, 4, "{source}");
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn text_envelope_excludes_leading_cehe_and_keeps_gek_guard() {
        run_on_normal_stack(|| {
            for source in [
                "ce'e",
                "ce'e di",
                "ce'e mi klama",
                "ce'e nai mi klama",
                "ce'e ui mi klama",
            ] {
                let words = segment_words_with_modifiers(source).unwrap();
                assert!(
                    crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                        .is_err(),
                    "{source}"
                );
            }
            for source in ["je mi klama", "joi mi klama"] {
                assert!(
                    parse_source(source, &ParseOptions::default())
                        .parse_tree
                        .leading_connective
                        .is_some()
                );
            }
            for source in ["joi gi mi klama gi do cadzu", "pu gi mi klama gi do cadzu"] {
                let parsed = parse_source(source, &ParseOptions::default());
                assert!(parsed.parse_tree.leading_connective.is_none());
                assert!(parsed.parse_tree.paragraphs.is_some());
            }
            parse_source("mi ce'e do klama", &ParseOptions::default());
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn text_envelope_limits_tuhe_to_text_body() {
        run_on_normal_stack(|| {
            for source in [
                "tu'e mi klama tu'u",
                "tu'e .i mi klama tu'u",
                "tu'e ni'o mi klama tu'u",
                "tu'e .i je bo mi klama tu'u",
                "tu'e tu'u",
                "tu'e ui mi klama tu'u",
                "tu'e fu'e ui mi klama tu'u",
                "tu'e da'o mi klama tu'u",
                "tu'e fu'o mi klama tu'u",
                "ba tu'e mi klama tu'u",
                "lu nai mi klama li'u",
                "lu .alis. mi klama li'u",
                "to nai mi klama toi",
                "to .alis. mi klama toi",
            ] {
                parse_source(source, &ParseOptions::default());
            }
            for source in [
                "tu'e nai mi klama tu'u",
                "tu'e .alis. mi klama tu'u",
                "tu'e .alis. tu'u",
                "tu'e je mi klama tu'u",
                "tu'e joi mi klama tu'u",
                "tu'e ce'e mi klama tu'u",
                "tu'e to zo'e toi nai mi klama tu'u",
                "tu'e to zo'e toi .alis. mi klama tu'u",
            ] {
                let words = segment_words_with_modifiers(source).unwrap();
                assert!(
                    crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                        .is_err(),
                    "{source}"
                );
            }
            let dialect = parse_dialect_definition("(+cbm)").unwrap();
            let options = ParseOptions::default().with_dialect_definition(&dialect);
            for source in [
                "tu'e .alis. tu'u",
                "tu'e .alis. mi tu'u",
                "tu'e ni'o .alis. tu'u",
            ] {
                parse_source(source, &options);
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sumti_connective_excludes_cehe_at_all_three_levels() {
        run_on_normal_stack(|| {
            for source in [
                "tu'a mi ce'e do lu'u cu broda",
                "tu'a mi ce'e bo do lu'u cu broda",
                "tu'a mi ce'e ke do ke'e lu'u cu broda",
            ] {
                let words = segment_words_with_modifiers(source).expect("valid morphology");
                assert!(
                    crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                        .is_err(),
                    "CEhE must not parse as a sumti connective: {source}",
                );
            }

            let tree = parse_tree_debug("mi ce'e do cu broda", &ParseOptions::default());
            assert!(tree.contains("TermsetGroup"));
            assert!(!tree.contains("SumtiConnectiveSyntax::CeheConnective"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sumti_connective_retains_all_jehi_spellings_without_warnings() {
        run_on_normal_stack(|| {
            for spelling in ["ja", "je", "je'i", "jo", "ju"] {
                let source = format!("tu'a mi {spelling} do lu'u cu broda");
                let parsed = parse_source(&source, &ParseOptions::default());
                assert!(
                    parsed.warnings.is_empty(),
                    "JEhI vocabulary-waiver spelling must remain warning-free: {source}",
                );
                assert!(
                    format!("{:?}", parsed.parse_tree).contains("JehiConnective"),
                    "JEhI spelling must retain the JEhI sumti-connective arm: {source}",
                );
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vuhu_sumti_connective_is_warning_gated() {
        run_on_normal_stack(|| {
            let source = "tu'a mi su'i do lu'u cu broda";
            let parsed = parse_source(source, &ParseOptions::default());
            assert_warning_kind(
                source,
                &ParseOptions::default(),
                ExperimentalConstruct::ExperimentalVuhuConnective,
            );
            assert!(format!("{:?}", parsed.parse_tree).contains("ExperimentalVuhuSumtiConnective"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_nested_descriptor_tail_on_fixture_worker_stack() {
        run_on_fixture_worker_stack(|| {
            let source = "mi pensi ledu'u mi ba stidi fi la nitcion. fe le pu selsnu be mi joi do poi ckini lei bifce poi pu xabju le mi zdani kei";
            let words = segment_words_with_modifiers(source).expect("valid morphology");

            crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_modal_abstraction_tail_on_fixture_worker_stack() {
        run_on_fixture_worker_stack(|| {
            let source = ".ino'iji'a pa makcu nixli cu pleji fi mi lenu kelci ki'u lenu te cusku fe lesedu'u mi xamgu to malglico toi kelci";
            let words = segment_words_with_modifiers(source).expect("valid morphology");

            crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_grouped_argument_recursion_on_fixture_worker_stack() {
        run_on_fixture_worker_stack(|| {
            let source = concat!(
                " i abu zi ba le nu facki le du'u makau drani tadji le nu kurji cy ",
                "to no'u le nu tongau cy ja'e lo jgena gi'e tagji jgari le cy pritu ",
                "kerlo ku joi le cy zunle jamfu ja'e le nu rivbi le nu cy sezytolplo ",
                "toi cu bevri cy le bartu vacri i lu lei du romu'ei le du'u mi na ",
                "lebna le vi cifnu sei la alis pensi cu ba catra cy za lo djedi be ",
                "li ji'ire i xu na zekri fa le nu cliva cy li'u i abu cladu cusku ",
                "lei romoi valsi i le cmalu cu spuda cmoni to cy ca ba'o senci toi ",
                "i lu ko na cmoni sei la alis cusku i nasai drani tadji le nu cusku li'u ",
            );
            let words = segment_words_with_modifiers(source).expect("valid morphology");

            crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bare_vowel_cmavo_are_not_implicit_letters() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("a cmene").expect("valid morphology");
            assert!(
                crate::parse_syntax_tree_with_options(&words, &ParseOptions::default()).is_err()
            );

            let raw = parse_tree_debug("a bu cmene", &ParseOptions::default());
            assert!(raw.contains("LerfuWord"));

            let raw = parse_tree_debug("abu cmene", &ParseOptions::default());
            assert!(raw.contains("LerfuWord"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn core_word_strips_syntax_wrappers_but_preserves_word_like_unit() {
        run_on_normal_stack(|| {
            let words = segment_words_with_modifiers("ba'e zo coi ui").expect("valid morphology");
            let quote = &words[1];
            let mut tokens = syntax_tokens(&words);
            assert_eq!(tokens.len(), 1);
            let wrapped: WithFreeModifiers<Token, generated::generated_model::FreeModifierSyntax> =
                WithFreeModifiers::new(tokens.pop().unwrap(), Vec::new());

            assert_eq!(wrapped.core_word(), quote);
            assert_eq!(wrapped.quote_marker_cmavo(), Some(Cmavo::Zo));
            assert!(!wrapped.is_cmavo(Cmavo::Zo));
            assert!(!wrapped.is_selmaho(Selmaho::Zo));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn quote_warning_anchor_covers_whole_core_word_like() {
        run_on_normal_stack(|| {
            let parsed = parse_source("mi tavla zo'oi broda", &ParseOptions::default());
            let quote_warning = parsed
                .warnings
                .iter()
                .find(|warning| warning.kind == ExperimentalConstruct::ExperimentalZohOiQuote)
                .expect("ZOhOI warning");

            assert_eq!(warning_span(quote_warning), [9, 20]);
            assert!(matches!(
                quote_warning.anchor.core_word().as_data(),
                data!(WordLike::DelimitedWordQuote { .. })
            ));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mahoi_quote_warns_on_the_experimental_marker() {
        run_on_normal_stack(|| {
            let parsed = parse_source("ma'oi ba", &ParseOptions::default());
            let warning = parsed
                .warnings
                .iter()
                .find(|warning| warning.kind == ExperimentalConstruct::ExperimentalCmavo)
                .expect("experimental MAhOI warning");

            assert_eq!(warning_span(warning), [0, 5]);
            assert!(warning.anchor.is_cmavo(Cmavo::Mahoi));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mehoi_selbri_unit_warns_only_as_a_selbri_unit() {
        run_on_normal_stack(|| {
            let parsed = parse_source("mi me'oi broda", &ParseOptions::default());

            assert_eq!(
                parsed
                    .warnings
                    .iter()
                    .map(|warning| warning.kind)
                    .collect::<Vec<_>>(),
                [ExperimentalConstruct::ExperimentalMehOiSelbriUnit],
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn non_lu_quotes_do_not_warn_for_quoted_experimental_cmavo() {
        run_on_normal_stack(|| {
            for source in [
                "mi tavla zo li'oi",
                "mi tavla zo'oi li'oi",
                "mi tavla lo'u li'oi le'u",
            ] {
                let parsed = parse_source(source, &ParseOptions::default());
                assert!(
                    !has_warning_kind(
                        &parsed,
                        ExperimentalConstruct::ExperimentalDictionaryUiIndicator
                    ),
                    "{source}"
                );
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lu_quote_warns_for_inner_experimental_cmavo() {
        run_on_normal_stack(|| {
            let parsed = parse_source("mi cusku lu li'oi li'u", &ParseOptions::default());
            assert!(has_warning_kind(
                &parsed,
                ExperimentalConstruct::ExperimentalDictionaryUiIndicator
            ));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn experimental_indicator_warning_anchors_indicator_word() {
        run_on_normal_stack(|| {
            let parsed = parse_source("mi li'oi klama", &ParseOptions::default());
            let warning = parsed
                .warnings
                .iter()
                .find(|warning| {
                    warning.kind == ExperimentalConstruct::ExperimentalDictionaryUiIndicator
                })
                .expect("experimental UI warning");

            assert_eq!(warning.anchor_index, 0);
            assert_eq!(warning_span(warning), [3, 8]);
            assert!(warning.anchor.is_cmavo(Cmavo::Lihoi));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_experimental_ui_warning_stays_on_xoho() {
        run_on_normal_stack(|| {
            let source = "mi fu'e .xo'o klama";
            let words = segment_words_with_modifiers(source).expect("valid morphology");
            let tokens = syntax_tokens(&words);
            let parsed = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid syntax");
            assert_eq!(parsed.warnings.len(), 1, "{:?}", parsed.warnings);
            let warning = &parsed.warnings[0];
            assert_eq!(warning.kind.code(), "syntax.warning.experimental-cmavo");
            assert!(warning.anchor.is_cmavo(Cmavo::Xoho));
            let display = crate::syntax_warning_display("input", source, &tokens, warning)
                .expect("warning display");
            assert_eq!(display.column, 10);
            assert_eq!(display.experimental_cmavo.as_deref(), Some("xo'o"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sehau_parses_as_an_experimental_ui_attitudinal() {
        run_on_normal_stack(|| {
            // `se'au` is UI only. The dictionary also records a VUhU sense, and the
            // parser leaves that sense unused.
            let cases = [
                ("mi klama se'au", [9, 14], "kláma"),
                ("se'au mi klama", [0, 5], "LeadingIndicator"),
                ("mi se'au klama", [3, 8], "kláma"),
                ("se'aunai", [0, 5], "naĭ"),
                ("mi klama zo'o se'au", [14, 19], "zo'o"),
            ];
            for (source, span, shape) in cases {
                let parsed = parse_source(source, &ParseOptions::default());
                let warning = sehau_experimental_warning(&parsed);
                assert_eq!(warning_span(warning), span, "{source}");
                assert!(warning.anchor.is_cmavo(Cmavo::Sehau), "{source}");
                assert_eq!(
                    parsed
                        .warnings
                        .iter()
                        .filter(|warning| warning.kind == ExperimentalConstruct::ExperimentalCmavo)
                        .count(),
                    1,
                    "{source}"
                );
                let raw = format!("{:?}", parsed.parse_tree);
                assert!(raw.contains("se'aŭ"), "{source}: {raw}");
                assert!(raw.contains(shape), "{source}: {raw}");
                assert!(
                    !raw.contains("PrimitiveMeksoOperator"),
                    "{source} is not a mex operator: {raw}"
                );
            }

            let number = parse_source("li pa se'au re", &ParseOptions::default());
            let warning = sehau_experimental_warning(&number);
            assert_eq!(warning_span(warning), [6, 11]);
            assert!(warning.anchor.is_cmavo(Cmavo::Sehau));
            let raw = format!("{:?}", number.parse_tree);
            assert!(raw.contains("NumberWords"), "{raw}");
            assert!(raw.contains("se'aŭ"), "{raw}");
            assert!(
                !raw.contains("PrimitiveMeksoOperator"),
                "se'au does not join pa and re as an operator: {raw}"
            );
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn sehau_experimental_warning(parsed: &SyntaxParse) -> &SyntaxWarning {
        assert!(!has_warning_kind(
            parsed,
            ExperimentalConstruct::ExperimentalDictionaryUiIndicator
        ));
        parsed
            .warnings
            .iter()
            .find(|warning| warning.kind == ExperimentalConstruct::ExperimentalCmavo)
            .expect("experimental cmavo warning")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nohoi_is_a_relative_marker_rather_than_an_indicator() {
        run_on_normal_stack(|| {
            // `no'oi` is a NOhOI relative marker. Its warning belongs to the construct,
            // not to the bare cmavo, and the relation word does not consume it as an indicator.
            let parsed = parse_source("mi klama no'oi bajra", &ParseOptions::default());
            let warning = parsed
                .warnings
                .iter()
                .find(|warning| {
                    warning.kind == ExperimentalConstruct::ExperimentalNohoiSelbriRelativeClause
                })
                .expect("NOhOI selbri relative clause warning");

            assert_eq!(warning_span(warning), [9, 14]);
            assert!(warning.anchor.is_cmavo(Cmavo::Nohoi));
            assert!(!has_warning_kind(
                &parsed,
                ExperimentalConstruct::ExperimentalCmavo
            ));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn koha_category_terminal_warns_for_experimental_cmavo() {
        run_on_normal_stack(|| {
            let parsed = parse_source("mi'ai klama", &ParseOptions::default());
            let warning = parsed
                .warnings
                .iter()
                .find(|warning| warning.kind == ExperimentalConstruct::ExperimentalCmavo)
                .expect("experimental KOhA warning");

            assert_eq!(warning_span(warning), [0, 5]);
            assert!(warning.anchor.is_cmavo(Cmavo::Mihai));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn by_category_terminal_warns_for_experimental_cmavo() {
        run_on_normal_stack(|| {
            let parsed = parse_source("a'y cmene", &ParseOptions::default());
            let warning = parsed
                .warnings
                .iter()
                .find(|warning| warning.kind == ExperimentalConstruct::ExperimentalCmavo)
                .expect("experimental BY warning");

            assert_eq!(warning_span(warning), [0, 3]);
            assert!(warning.anchor.is_cmavo(Cmavo::Ahy));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_experimental_muhei_roi_tense_with_warning() {
        run_on_normal_stack(|| {
            let parsed = parse_source("mi so'emu'ei spuda", &ParseOptions::default());

            assert!(format!("{:?}", parsed.parse_tree).contains("Composite"));
            assert!(has_warning_kind(
                &parsed,
                ExperimentalConstruct::ExperimentalCmavo
            ));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_xoi_as_adverbial_term() {
        run_on_normal_stack(|| {
            let parsed = parse_source("xoi mi broda", &ParseOptions::default());

            assert!(format!("{:?}", parsed.parse_tree).contains("ExpSoiAdverbialTerm"));
            assert!(has_warning_kind(
                &parsed,
                ExperimentalConstruct::ExperimentalSoiAdverbial
            ));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bare_nahe_sumti_without_bo_warns() {
        run_on_normal_stack(|| {
            let parsed = parse_source("mi viska na'e lo mlatu", &ParseOptions::default());
            assert!(format!("{:?}", parsed.parse_tree).contains("ScalarNegatedSumti"));
            assert!(has_warning_kind(
                &parsed,
                ExperimentalConstruct::ExperimentalNaheArgumentWithoutBo
            ));
            // The bare form is the sumti-oriented extension, not a term wrapper.
            assert!(!has_warning_kind(
                &parsed,
                ExperimentalConstruct::ExperimentalLaheNaheTermWrapper
            ));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nahe_bo_sumti_does_not_warn() {
        run_on_normal_stack(|| {
            let parsed = parse_source("mi viska na'e bo lo mlatu", &ParseOptions::default());
            assert!(!has_warning_kind(
                &parsed,
                ExperimentalConstruct::ExperimentalNaheArgumentWithoutBo
            ));
            assert!(!has_warning_kind(
                &parsed,
                ExperimentalConstruct::ExperimentalLaheNaheTermWrapper
            ));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bare_nahe_sumti_without_bo_warning_anchors_nahe() {
        run_on_normal_stack(|| {
            let parsed = parse_source("mi viska na'e lo mlatu", &ParseOptions::default());
            let warning = parsed
                .warnings
                .iter()
                .find(|warning| {
                    warning.kind == ExperimentalConstruct::ExperimentalNaheArgumentWithoutBo
                })
                .expect("NAhE-without-BO warning");

            // Anchor covers the `na'e` token at offset 9..13 in "mi viska na'e lo mlatu".
            assert_eq!(warning_span(warning), [9, 13]);
            assert!(warning.anchor.is_selmaho(Selmaho::Nahe));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lahe_nahe_term_wrappers_warn() {
        run_on_normal_stack(|| {
            // Each of these wraps a bare term (a FA-tagged sumti or a termset) rather
            // than a sumti, which is the non-CLL term-wrapper extension. Following v0,
            // the no-`bo` NAhE term wrapper carries only the term-wrapper warning, never
            // the sumti-oriented without-`bo` warning.
            //
            // The no-`bo` case uses a termset payload (`nu'i ... nu'u`): unlike v0, v1
            // routes bare `na'e` before a FA-tagged sumti (`na'e fa do`) through the
            // flattened-tag path rather than the term wrapper, so the term wrapper is
            // reached here via a term that cannot be reinterpreted as a tag.
            for (source, anchor) in [
                ("mi tavla la'e fa do", Selmaho::Lahe),
                ("mi tavla na'e bo fa do", Selmaho::Nahe),
                ("mi tavla na'e nu'i do de nu'u", Selmaho::Nahe),
            ] {
                let parsed = parse_source(source, &ParseOptions::default());
                assert!(
                    has_warning_kind(
                        &parsed,
                        ExperimentalConstruct::ExperimentalLaheNaheTermWrapper
                    ),
                    "{source}"
                );
                assert!(
                    !has_warning_kind(
                        &parsed,
                        ExperimentalConstruct::ExperimentalNaheArgumentWithoutBo
                    ),
                    "{source}"
                );

                let warning = parsed
                    .warnings
                    .iter()
                    .find(|warning| {
                        warning.kind == ExperimentalConstruct::ExperimentalLaheNaheTermWrapper
                    })
                    .unwrap_or_else(|| panic!("term-wrapper warning for {source}"));
                assert!(warning.anchor.is_selmaho(anchor), "{source}");
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejects_the_unsourced_fihau_statement_hybrid() {
        run_on_normal_stack(|| {
            // No source admits a statement body closed by FIhAU. The proposal admits
            // a subsentence closed by an explicit FIhAU.
            let words =
                segment_words_with_modifiers("fi'oi mi broda i je do brode fi'au").expect("words");
            assert!(
                crate::parse_syntax_tree_with_options(&words, &ParseOptions::default()).is_err()
            );

            let parsed = parse_source("fi'oi mi broda fi'au", &ParseOptions::default());
            assert!(has_warning_kind(
                &parsed,
                ExperimentalConstruct::ExperimentalFihoiAdverbial
            ));
            assert!(format!("{:?}", parsed.parse_tree).contains("FihoiProposalAdverbialTerm"),);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejects_unsourced_nuhi_termset_widenings() {
        run_on_normal_stack(|| {
            // Both widenings the optional-NUhI termset node used to carry. Neither camxes parser
            // accepts either surface.
            for source in ["ge mi nu'u gi do klama", "nu'i ge mi gi do gi ti klama"] {
                let words = segment_words_with_modifiers(source).expect("valid morphology");
                assert!(
                    crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                        .is_err(),
                    "{source}"
                );
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn warns_for_flat_tag_forms() {
        run_on_normal_stack(|| {
            let words =
                segment_words_with_modifiers("mi cu na'e fa klama").expect("valid morphology");

            let parsed = crate::parse_syntax_tree_with_options(&words, &ParseOptions::default())
                .expect("valid flattened FA tag");

            assert!(
                parsed
                    .warnings
                    .iter()
                    .any(|warning| warning.kind == ExperimentalConstruct::ExperimentalFlattenedTag)
            );
            assert!(
                parsed
                    .warnings
                    .iter()
                    .any(|warning| warning.kind == ExperimentalConstruct::ExperimentalFaAsTag)
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn classifies_v0_dictionary_first_cases_by_dictionary_selmaho() {
        run_on_normal_stack(|| {
            let cases = [
                (
                    "a'oi do klama",
                    ExperimentalConstruct::ExperimentalDictionaryCoiVocative,
                ),
                (
                    "o'ai do klama",
                    ExperimentalConstruct::ExperimentalDictionaryCoiVocative,
                ),
                (
                    "xe'e lo gerku cu klama",
                    ExperimentalConstruct::ExperimentalDictionaryPaNumber,
                ),
                (
                    "su'ai lo gerku cu klama",
                    ExperimentalConstruct::ExperimentalDictionaryPaNumber,
                ),
                (
                    "xei'e lo kibro mi klama",
                    ExperimentalConstruct::ExperimentalDictionaryFahaTag,
                ),
                (
                    "li'oi mi klama",
                    ExperimentalConstruct::ExperimentalDictionaryUiIndicator,
                ),
            ];

            for (source, expected) in cases {
                assert_warning_kind(source, &ParseOptions::default(), expected);
            }

            let xoi = parse_source("mi klama xoi mutce", &ParseOptions::default());
            assert!(has_warning_kind(
                &xoi,
                ExperimentalConstruct::ExperimentalSoiAdverbial
            ));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cbm_accepts_cmevla_relation_in_descriptor_arguments() {
        run_on_normal_stack(|| {
            let source = "lo .alis. broda cu melbi";
            let baseline_words = segment_words_with_modifiers(source).expect("valid morphology");
            assert!(
                crate::parse_syntax_tree_with_options(&baseline_words, &ParseOptions::default())
                    .is_err()
            );

            let dialect = parse_dialect_definition("(+CBM)").expect("valid dialect definition");
            let options = ParseOptions::default().with_dialect_definition(&dialect);
            let cbm = parse_tree_debug(source, &options);
            assert!(cbm.contains("DescriptorWithGadriSumti"));
            assert!(cbm.contains("DescriptionTail"));
            assert!(cbm.contains("Cmevla {"));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cbm_warns_for_cmevla_relation_words() {
        run_on_normal_stack(|| {
            let dialect = parse_dialect_definition("(+CBM)").expect("valid dialect definition");
            let options = ParseOptions::default().with_dialect_definition(&dialect);

            assert_warning_kind(
                "lo .alis. broda cu melbi",
                &options,
                ExperimentalConstruct::ExperimentalCbmCmevlaSelbriWord,
            );
            assert_warning_kind(
                ".alis. broda",
                &options,
                ExperimentalConstruct::ExperimentalCbmCmevlaSelbriWord,
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_runtime_warning_category_has_an_emission_witness() {
        use std::collections::BTreeSet;

        run_on_normal_stack(|| {
            // Each witness must emit its named warning. The set comparison makes a new
            // runtime declaration require a witness, even when grammar code also emits it.
            let witnesses = [
                (
                    ExperimentalConstruct::CllProhibitedFreeModifierPlacement,
                    "coi do'u xi pa",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalCbmCmevlaSelbriWord,
                    "coi .alis.",
                    "(cbm)",
                ),
                (
                    ExperimentalConstruct::ExperimentalCbmLaNameAsDescriptor,
                    "la .lojban.",
                    "(cbm)",
                ),
                (ExperimentalConstruct::ExperimentalCmavo, "ma'oi ba", ""),
                (
                    ExperimentalConstruct::ExperimentalCuTermsSelbri,
                    "mi cu naku naku klama",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalDictionaryCoiVocative,
                    "a'oi do klama",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalDictionaryDoiVocative,
                    "da'oi",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalDictionaryFahaTag,
                    "xei'e lo kibro mi klama",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalDictionaryPaNumber,
                    "xe'e lo gerku cu klama",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalDictionaryUiIndicator,
                    "li'oi mi klama",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalExpDescriptionLeadingSumti,
                    "lo mi je do mlatu cu blabi",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalFihoiAdverbial,
                    "mi klama fi'oi broda",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalFlattenedTag,
                    "mi se fa broda",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalLohAiReplacementFree,
                    "mi klama lo'ai broda le'ai",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalMexOperatorConnective,
                    "li pa bi'e je re lo'o",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalMexQuantifier,
                    "pa su'i re",
                    "(+mex-quantifier)",
                ),
                (
                    ExperimentalConstruct::ExperimentalPreposedLinkargs,
                    "mi be ko'a be'o broda",
                    "()",
                ),
                (
                    ExperimentalConstruct::ExperimentalSoiAdverbial,
                    "mi klama xoi mutce",
                    "",
                ),
                (
                    ExperimentalConstruct::ExperimentalTermLooseConnection,
                    "ko'a ce'e ba ko'e .e ca ko'i broda",
                    "",
                ),
            ];
            let witnessed = witnesses
                .iter()
                .map(|(kind, _, _)| *kind)
                .collect::<BTreeSet<_>>();
            let declared = ExperimentalConstruct::RUNTIME_EMITTED
                .iter()
                .copied()
                .collect::<BTreeSet<_>>();
            assert_eq!(witnessed, declared);
            assert_eq!(witnesses.len(), witnessed.len());
            for (kind, source, dialect) in witnesses {
                let options = if dialect.is_empty() {
                    ParseOptions::default()
                } else {
                    let dialect = parse_dialect_definition(dialect).expect("valid witness dialect");
                    ParseOptions::default().with_dialect_definition(&dialect)
                };
                if kind == ExperimentalConstruct::ExperimentalDictionaryDoiVocative {
                    // The runtime DOI token parser owns this category. The whole-text
                    // grammar uses literal DOI, so this witness calls the token parser.
                    use super::parser_core::{Input, Parser};
                    let words = segment_words_with_modifiers(source).expect("valid morphology");
                    let words = syntax_tokens(&words);
                    let tokens = tokens::spanned_tokens(&words);
                    let eoi = SimpleSpan::from(
                        tokens.last().unwrap().span.end..tokens.last().unwrap().span.end,
                    );
                    let mut state = ParserState::new(&words, &options);
                    tokens::selmaho(Selmaho::Doi)
                        .parse_with_state(tokens.as_slice().split_spanned(eoi), &mut state)
                        .into_result()
                        .expect("valid DOI token");
                    assert!(state.warnings.iter().any(|warning| warning.kind == kind));
                } else {
                    assert_warning_kind(source, &options, kind);
                }
            }
        });
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn assert_warning_kind(source: &str, options: &ParseOptions, expected: ExperimentalConstruct) {
        let parsed = parse_source(source, options);
        assert!(has_warning_kind(&parsed, expected), "{source}");
    }

    #[requires(true)]
    #[ensures(true)]
    fn has_warning_kind(parsed: &SyntaxParse, expected: ExperimentalConstruct) -> bool {
        parsed
            .warnings
            .iter()
            .any(|warning| warning.kind == expected)
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn parse_tree_debug(source: &str, options: &ParseOptions) -> String {
        format!("{:?}", parse_source(source, options).parse_tree)
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn parse_source(source: &str, options: &ParseOptions) -> SyntaxParse {
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        crate::parse_syntax_tree_with_options(&words, options).expect("valid syntax")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indefinite_sumti_explicit_ku_precedes_relative_clause() {
        let valid = segment_words_with_modifiers("mi viska ci gerku ku poi barda")
            .expect("valid morphology");
        assert!(crate::parse_syntax_tree_with_options(&valid, &ParseOptions::default()).is_ok());

        let invalid = segment_words_with_modifiers("mi viska ci gerku poi barda ku")
            .expect("valid morphology");
        assert!(crate::parse_syntax_tree_with_options(&invalid, &ParseOptions::default()).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn voi_relative_bridi_is_syntax_restrictive() {
        let raw = parse_tree_debug("le gerku voi blabi cu klama", &ParseOptions::default());
        assert!(raw.contains("RestrictiveBridiRelativeClause"));
        assert!(!raw.contains("IncidentalBridiRelativeClause"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn relative_continuation_classifier_preserves_baseline_zihe_ownership() {
        run_on_normal_stack(|| {
            let source = "lo gerku poi ke'a barda zi'e noi ke'a melbi cu klama";
            let parsed = parse_source(source, &ParseOptions::default());
            let tree = format!("{:?}", parsed.parse_tree);
            assert!(tree.contains("JoinedRelativeClauseTail"), "{tree}");
            assert!(!tree.contains("RelativeClauseExpContinuation"), "{tree}");
            assert!(!has_warning_kind(
                &parsed,
                ExperimentalConstruct::ExperimentalRelativeClauseConnective,
            ));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn experimental_relative_continuation_accepts_exact_connective_shape() {
        run_on_normal_stack(|| {
            for source in [
                "lo gerku poi ke'a barda ja noi ke'a melbi cu klama",
                "lo gerku poi ke'a barda .e noi ke'a melbi cu klama",
                "lo gerku poi ke'a barda na ja nai noi ke'a melbi cu klama",
                "lo gerku poi ke'a barda ja voi'e lo mlatu cu klama",
                "lo gerku poi ke'a barda ja sei mi cusku noi ke'a melbi cu klama",
            ] {
                let parsed = parse_source(source, &ParseOptions::default());
                let tree = format!("{:?}", parsed.parse_tree);
                assert!(
                    tree.contains("RelativeClauseExpContinuation"),
                    "{source}: {tree}"
                );
                assert!(
                    has_warning_kind(
                        &parsed,
                        ExperimentalConstruct::ExperimentalRelativeClauseConnective,
                    ),
                    "{source}",
                );
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vuho_ownership_is_consumer_sensitive_and_warning_gated() {
        run_on_normal_stack(|| {
            let baseline = parse_source(
                "mi viska lo gerku vu'o poi ke'a barda",
                &ParseOptions::default(),
            );
            let baseline_tree = format!("{:?}", baseline.parse_tree);
            assert!(
                baseline_tree.contains("VuhoRelativeSumtiAttachmentTail"),
                "{baseline_tree}",
            );
            assert!(!has_warning_kind(
                &baseline,
                ExperimentalConstruct::ExperimentalVuhoScopedAttachment,
            ));

            let top_level = parse_source(
                "mi viska lo gerku vu'o poi ke'a barda ku'o .e lo mlatu",
                &ParseOptions::default(),
            );
            let top_level_tree = format!("{:?}", top_level.parse_tree);
            assert!(
                top_level_tree.contains("VuhoRelativeSumtiAttachmentTail"),
                "{top_level_tree}",
            );
            assert!(top_level_tree.contains("ConnectedTerm"), "{top_level_tree}");
            assert!(!has_warning_kind(
                &top_level,
                ExperimentalConstruct::ExperimentalVuhoScopedAttachment,
            ));

            let elided = parse_source(
                "mi viska la'e lo gerku vu'o poi ke'a barda ku'o .e lo mlatu",
                &ParseOptions::default(),
            );
            let elided_tree = format!("{:?}", elided.parse_tree);
            assert!(
                elided_tree.contains("VuhoRelativeSumtiAttachmentTail"),
                "{elided_tree}",
            );
            assert!(!has_warning_kind(
                &elided,
                ExperimentalConstruct::ExperimentalVuhoScopedAttachment,
            ));

            let explicit_source =
                "mi viska la'e lo gerku vu'o poi ke'a barda ku'o .e lo mlatu lu'u";
            let explicit = parse_source(explicit_source, &ParseOptions::default());
            let explicit_tree = format!("{:?}", explicit.parse_tree);
            assert!(
                explicit_tree.contains("ExperimentalVuhoScopedSumtiAttachmentTail"),
                "{explicit_tree}",
            );
            assert!(
                has_warning_kind(
                    &explicit,
                    ExperimentalConstruct::ExperimentalVuhoScopedAttachment,
                ),
                "{explicit_source}",
            );

            let bare = parse_source("mi viska lo gerku vu'o", &ParseOptions::default());
            assert!(
                format!("{:?}", bare.parse_tree)
                    .contains("ExperimentalBareVuhoSumtiAttachmentTail")
            );
            assert!(has_warning_kind(
                &bare,
                ExperimentalConstruct::ExperimentalVuhoScopedAttachment,
            ));

            let direct =
                segment_words_with_modifiers("mi viska la'e lo gerku vu'o .e lo mlatu lu'u")
                    .expect("valid morphology");
            assert!(
                crate::parse_syntax_tree_with_options(&direct, &ParseOptions::default()).is_err(),
                "camxes-exp does not source a VUhO continuation without preceding relatives",
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nahe_bo_accepts_pre_inner_relative_clauses_without_changing_grouping() {
        run_on_normal_stack(|| {
            let nahe = parse_tree_debug(
                "mi viska na'e bo poi ke'a barda ku'o lo gerku lu'u",
                &ParseOptions::default(),
            );
            let lahe = parse_tree_debug(
                "mi viska la'e poi ke'a barda ku'o lo gerku lu'u",
                &ParseOptions::default(),
            );
            assert!(nahe.contains("ScalarNegatedSumtiWithBo"), "{nahe}");
            assert!(nahe.contains("RelativeClauseListSyntax"), "{nahe}");
            assert!(lahe.contains("LaheSumti"), "{lahe}");
            assert!(lahe.contains("RelativeClauseListSyntax"), "{lahe}");
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn forethought_relative_clause_connective_remains_rejected() {
        let words =
            segment_words_with_modifiers("lo gerku ge poi ke'a barda gi poi ke'a melbi cu klama")
                .expect("valid morphology");
        assert!(crate::parse_syntax_tree_with_options(&words, &ParseOptions::default()).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chrestomathy_cu_terms_selbri_fallback_parses_alice_naku() {
        let parsed = parse_source("mi cu naku naku klama", &ParseOptions::default());
        assert!(has_warning_kind(
            &parsed,
            ExperimentalConstruct::ExperimentalCuTermsSelbri
        ));
        assert!(
            format!("{:?}", parsed.parse_tree).contains("ExpPrefixedSimpleBridiTail"),
            "the second CU group is camxes-exp's own bridi_tail_3 prefix"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chrestomathy_cu_terms_selbri_fallback_preserves_existing_cu_parses() {
        // A leading term sends the CU to `bridi_with_leading_terms`, the baseline arm
        // camxes-standard spells at camxes.peg:26, so these keep both their parse and their
        // silence.
        for source in ["mi cu pu klama", "mi cu na klama", "mi cu fa klama"] {
            let parsed = parse_source(source, &ParseOptions::default());
            let raw = format!("{:?}", parsed.parse_tree);
            assert!(
                !raw.contains("TermPrefixedBridiTail"),
                "{source} should keep its existing bridi-tail parse"
            );
            assert!(
                !has_warning_kind(&parsed, ExperimentalConstruct::ExperimentalCuTermsSelbri),
                "{source} should not use the CU TERMS fallback"
            );
        }
        // With no leading terms there is no sourced CU slot at all, so `bare_cu_bridi` is an
        // adopted-camxes-exp cell and its CU warns. The parse itself is unchanged: the
        // repeated-group prefix arm is still not reached.
        for source in ["cu klama", "cu fa klama"] {
            let parsed = parse_source(source, &ParseOptions::default());
            let raw = format!("{:?}", parsed.parse_tree);
            assert!(
                !raw.contains("TermPrefixedBridiTail"),
                "{source} should keep its existing bridi-tail parse"
            );
            assert!(
                raw.contains("BareCuBridi"),
                "{source} is the leading-termless CU bridi"
            );
            assert!(
                has_warning_kind(&parsed, ExperimentalConstruct::ExperimentalCuTermsSelbri),
                "{source} carries the adopted leading-termless CU warning"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chrestomathy_statement_i_stag_bo_accepts_free_modifier() {
        parse_source(
            "do tavla .i ca bo sei mi cusku mi klama",
            &ParseOptions::default(),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chrestomathy_repeated_cehe_termset_group_parses_forest_row() {
        run_on_normal_stack(|| {
            let parsed = parse_source(
                ".i ko klama doi cilce je ricfoi ninmu .i ko klama .i mi prami do .i .au mi skicu fi le prenu noi ke'a fi do co'u morji ce'e fe le nu do ca'o renvi gi'e ca'o melbi ce'e fe le nu le risna be do ca'o ka'e prami ce'e fe le nu do badri gi'e se betri",
                &ParseOptions::default(),
            );
            let raw = format!("{:?}", parsed.parse_tree);
            assert!(raw.matches("TermsetGroup").count() >= 3);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chrestomathy_forest_split_quote_rows_parse_when_combined() {
        run_on_fixture_worker_stack(|| {
            parse_source(
                ".i fe lu .e'o sai doi do'u .e'o .e'o doi le ricfoi ninmu do'u .e'o mi catlu do cu pikci cusku fa mi .i ba bo go'i lu pu ki ca le po'o nai nu mi zvati le ckana be fi lo'e cifnu cu skicu fi mi fe lo zabna ranmi be do fe la'e lo se sanga poi jufra do .i je mi manci gi'e audji lo ka co'a zgana do .i mi ca le nu mi verba kei so'i roi ku ca lo nicte cu senva tu'a do fe lo nu do sanga fi mi fe lo jai se manci gi'e punji fi le stedu be mi fe lo xrula noi ja'e jadni ri\n.i ca le nu mi cilce verba be pu zi ku do ca'o raktu mi lo ka senva ma kau gi'e jai se senva mi fai lo nu do fagri gi'e kavbu gi'e jgari mi le ka se xance lo milxe glare kei tai lo nu do ralci gi'e milxe satre gi'e se panci lo ricfoi xrula gi'e vindu ja'e lo nu de'a sanji .i mi pu ta'e senva lo nu mi jersi do ije le risna be mi pu ku audji tu'a do gi'e prami do .i pu ta'e ku ca lo nicte mi di'a cikna tai lo da'i nu mi tirna lo nicte se sanga be do gi'e viska lo nu do vofli ni'a lei cizra tsani .i ku'i do .i do pu zvati ma ja'e lo nu mi tu'a do na ku ka'e ku viska gi'a tirna .i ba'e nau ku mi ta'e catlu le ricfoi gi'e zgana ri fau lo nu mi pacna gi'e djica lo nu mi cliva le cladu tcadu te zu'e lo nu mi klama gi'e penmi do li'u",
                &ParseOptions::default(),
            );
            parse_source(
                "lu .ia nai .i mi ba'o xlura ke ricfoi crida .i mi'a ba'o simxu lo ka kansa fi lo ka vofli bu'u lo ricfoi .i mi'a ba'o zukte lo ka gleki jinru lo ve'i rirxe .i mi'a ba'o cilce kelci ca lo nu le lunra cu te gusni .i mi'a ca cu spofu gi'e badri .i do'o pu lebna tu'a le citno dalgidva pe loi cmana zi'e noi se prami mi'a gi'e na'e dunku gi'e zifre .i le zgike poi sance lo flani pe le dalgidva pu je ca nai se minra fo le se stuzi be lo jbini be lo'i su'o cmana .i je le sance be le nu le dalgidva cu cinmo vasxu cu pu je ca nai se bevri ni'a le klina tsani ca lo nicte .i ba'o ku le dalgidva cu klaku fi tu'a mi'a gi'a senva tu'a mi'a gi'a zenba lo ka kandi ri'a tu'a mi'a\n.i do'o ne le za'u tcadu cu gasnu le cnino nabmi e le daspo be ge mi'a gi le dalgidva .i le dalgidva cu canci gi'e canci fau le nu ri te prina fi no da kei gi'e me le na'e cando virnu noi klama fo lu'i le foldi e le cmana fu lo ka se marce lo cilce xirma zi'e noi gasnu lo banli zi'e noi ta'e ku su'o me ke'a co'a morsi gi'a jinga .i nauku so'u roi ku su'o remna cu klama fo lu'i le klaji pe le ricfoi .i ro go'i cu ruble gi'e dunku gi'e du'e va'e pensi gi'e na'e cinmo gi'e to'e ckire gi'e badri .i le'e remna mo'u cliva mi'a gi'e na'e gleki fau le nu le nei na kansa mi'a .i le banli tcadu ku voi cpana le terdi cu cpana le spofu risna be lo remna .i le nurma tcadu cu simsa lo'e muzga be lo morsi .i bu'u le do'o banli malsi ba'o ku su'o da pikci .i mi pu prami le pa citno pe le cmana .i je ku'i ba bo le se go'i co'u prami mi gi'e cliva .i mi badri gi'e spofu .i ca le'e nicte e le'e donri mi klama fo lu'i le za'u ricfoi gi'e lausku le cmene be ra .i ku'i fliba .i le lastu flani be ra no roi se sance to'o su'o da li'u",
                &ParseOptions::default(),
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn chrestomathy_kubla_split_poem_rows_parse_when_combined() {
        run_on_normal_stack(|| {
            parse_source(
                "la .alf. noi censa rirxe lei\nnoi so'i mei vau kevna fo",
                &ParseOptions::default(),
            );
            parse_source(
                ".uo li re pi'i mu se minli\nlei ferti dertu joi lei noi cinla\nvau korcu flecu joi lei purdi",
                &ParseOptions::default(),
            );
        });
    }

    #[requires(true)]
    #[ensures(ret[0] <= ret[1])]
    fn warning_span(warning: &SyntaxWarning) -> [usize; 2] {
        let mut spans = warning.anchor.source_spans();
        spans.sort_by_key(|span| span.byte_start);
        let first = spans.first().expect("warning has source spans");
        let last = spans.last().expect("warning has source spans");
        [first.byte_start, last.byte_end]
    }

    #[requires(true)]
    #[ensures(true)]
    fn run_on_normal_stack(test: impl FnOnce() + Send) {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("jbotci-syntax-test".to_owned())
                .stack_size(16 * 1024 * 1024)
                .spawn_scoped(scope, test)
                .expect("spawn normal-stack syntax test thread")
                .join()
                .expect("normal-stack syntax test thread panicked");
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_greedy_many_field_parser_retains_recovery_only_progress() {
        use std::cell::Cell;

        use super::generated_runtime::recovered_greedy_many_field_parser;
        use super::parser_core::{Input, Parser, SimpleSpan, custom};
        use super::tokens::spanned_tokens;

        let source = "su'i";
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let strict_error =
            crate::parse_syntax_tree(&words).expect_err("strict parser rejects bare su'i");
        let spanned = spanned_tokens(&tokens);
        let eoi_offset = spanned.last().map_or(0, |token| token.span.end);
        let eoi = SimpleSpan::from(eoi_offset..eoi_offset);

        let directives = [RecoveryDirective::new(
            RuleInstance::new("unrelated_rule", synthetic_location(0)),
            TokenLocation::eof(0),
            TokenLocation::eof(0),
            ResumeTarget::Field { step: 0 },
            0,
            strict_error,
        )];
        let mut session = SyntaxRecoveryMemoSession::new();
        let memo_trial = session.begin_trial(SyntaxMemoGrade::Full);
        let mut state = ParserState::new_with_recovery(
            &tokens,
            Some(&IndexedSource::borrowed(source)),
            &ParseOptions::default(),
            &directives,
            memo_trial,
            None,
            None,
        );

        let calls = Cell::new(0usize);
        let item_parser =
            custom::<_, jbotci_tree::Recovered<usize, SyntaxRecoveryItem>>(move |input| {
                let call = calls.get();
                calls.set(call + 1);
                if call == 0 {
                    input.state().record_completed_recovery_boundary(new!(
                        CompletedRecoveryBoundary {
                            start: TokenLocation::eof(0),
                            end: TokenLocation::eof(0),
                        }
                    ));
                    Ok(jbotci_tree::Recovered::valid(42))
                } else {
                    Err(new!(Failure::Report(
                        super::parse_error::SyntaxParseError::expected_found(
                            (0..0).into(),
                            vec![new!(crate::SyntaxExpectedToken::Named("item".to_owned()))],
                            new!(super::parse_error::SyntaxFound::EndOfInput),
                        )
                        .at_site(FailureSite::new(input.position(), input.position()))
                    )))
                }
            });
        let repetition = recovered_greedy_many_field_parser(
            "bridi_with_leading_terms",
            0,
            1,
            false,
            item_parser,
        );
        let output = repetition
            .then(custom(|input| {
                while input.next().is_some() {}
                Ok(())
            }))
            .map(|(items, ())| items)
            .parse_with_state(spanned.as_slice().split_spanned(eoi), &mut state)
            .into_result()
            .expect("recovery-state advance counts as progress and retains the item");
        assert_eq!(output, vec![jbotci_tree::Recovered::valid(42)]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_repetition_rejects_zero_progress_and_strict_ignores_recovery_progress() {
        use std::cell::Cell;

        use super::generated_runtime::{
            recovered_greedy_many1_parser, recovery_checkpoint_recovered_greedy_many_field_parser,
        };
        use super::parser_core::{Input, Parser, SimpleSpan, custom};
        use super::tokens::spanned_tokens;

        let source = "su'i";
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let strict_error =
            crate::parse_syntax_tree(&words).expect_err("strict parser rejects bare su'i");
        let spanned = spanned_tokens(&tokens);
        let eoi_offset = spanned.last().map_or(0, |token| token.span.end);
        let eoi = SimpleSpan::from(eoi_offset..eoi_offset);

        let directives = [RecoveryDirective::new(
            RuleInstance::new("unrelated_rule", synthetic_location(0)),
            TokenLocation::eof(0),
            TokenLocation::eof(0),
            ResumeTarget::Field { step: 0 },
            0,
            strict_error,
        )];

        // Reject success when neither the cursor nor recovery state advances.
        let mut session = SyntaxRecoveryMemoSession::new();
        let mut state = ParserState::new_with_recovery(
            &tokens,
            Some(&IndexedSource::borrowed(source)),
            &ParseOptions::default(),
            &directives,
            session.begin_trial(SyntaxMemoGrade::Full),
            None,
            None,
        );
        let no_progress = custom::<_, usize>(|_input| Ok(1));
        let min_one = recovery_checkpoint_recovered_greedy_many_field_parser(
            "bridi_with_leading_terms",
            0,
            1,
            no_progress.clone(),
        );
        assert!(
            min_one
                .parse_with_state(spanned.as_slice().split_spanned(eoi), &mut state)
                .into_result()
                .is_err(),
            "zero-progress success must fail when min_count is 1"
        );

        let min_zero = recovery_checkpoint_recovered_greedy_many_field_parser(
            "bridi_with_leading_terms",
            0,
            0,
            no_progress.clone(),
        );
        let zero_items = min_zero
            .then(custom(|input| {
                while input.next().is_some() {}
                Ok(())
            }))
            .map(|(items, ())| items)
            .parse_with_state(spanned.as_slice().split_spanned(eoi), &mut state)
            .into_result()
            .expect("min_count 0 stops cleanly on zero progress");
        assert!(zero_items.is_empty());

        let many1 = recovered_greedy_many1_parser(no_progress);
        assert!(
            many1
                .parse_with_state(spanned.as_slice().split_spanned(eoi), &mut state)
                .into_result()
                .is_err(),
            "recovered_greedy_many1_parser rejects zero-progress success"
        );

        // Strict repetition never inherits recovery progress.
        let strict_calls = Cell::new(0usize);
        let strict_no_progress = custom::<_, usize>(move |input| {
            let call = strict_calls.get();
            strict_calls.set(call + 1);
            if call == 0 {
                input
                    .state()
                    .record_completed_recovery_boundary(new!(CompletedRecoveryBoundary {
                        start: TokenLocation::eof(0),
                        end: TokenLocation::eof(0),
                    }));
                Ok(1)
            } else {
                Err(new!(Failure::Report(
                    super::parse_error::SyntaxParseError::expected_found(
                        (0..0).into(),
                        vec![new!(crate::SyntaxExpectedToken::Named("item".to_owned()))],
                        new!(super::parse_error::SyntaxFound::EndOfInput),
                    )
                    .at_site(FailureSite::new(input.position(), input.position()))
                )))
            }
        });
        let mut strict_session = SyntaxRecoveryMemoSession::new();
        let mut strict_state = ParserState::new_with_recovery(
            &tokens,
            Some(&IndexedSource::borrowed(source)),
            &ParseOptions::default(),
            &directives,
            strict_session.begin_trial(SyntaxMemoGrade::Full),
            None,
            None,
        );
        let strict_many1 = super::generated_runtime::strict_greedy_many1_parser(strict_no_progress);
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            strict_many1
                .then(custom(|input| {
                    while input.next().is_some() {}
                    Ok(())
                }))
                .map(|(items, ())| items)
                .parse_with_state(spanned.as_slice().split_spanned(eoi), &mut strict_state)
                .into_result()
        }));
        if cfg!(debug_assertions) {
            let panic = result.expect_err("strict repetition asserts on empty success");
            let message = panic
                .downcast_ref::<&str>()
                .copied()
                .or_else(|| panic.downcast_ref::<String>().map(String::as_str))
                .expect("assertion panic contains text");
            assert!(
                message.contains("generated non-empty repetition parser accepted empty input"),
                "unexpected panic: {message}"
            );
        } else {
            assert!(
                result
                    .expect("no debug assertion")
                    .expect("empty result")
                    .is_empty()
            );
        }
    }

    #[cfg(debug_assertions)]
    #[test]
    #[should_panic(expected = "generated repetition parser accepted empty input")]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_greedy_many_field_parser_asserts_on_zero_progress_in_debug() {
        use super::generated_runtime::recovered_greedy_many_field_parser;
        use super::parser_core::{Input, Parser, SimpleSpan, custom};
        use super::tokens::spanned_tokens;

        let source = "su'i";
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let strict_error =
            crate::parse_syntax_tree(&words).expect_err("strict parser rejects bare su'i");
        let spanned = spanned_tokens(&tokens);
        let eoi_offset = spanned.last().map_or(0, |token| token.span.end);
        let eoi = SimpleSpan::from(eoi_offset..eoi_offset);

        let directives = [RecoveryDirective::new(
            RuleInstance::new("unrelated_rule", synthetic_location(0)),
            TokenLocation::eof(0),
            TokenLocation::eof(0),
            ResumeTarget::Field { step: 0 },
            0,
            strict_error,
        )];
        let mut session = SyntaxRecoveryMemoSession::new();
        let mut state = ParserState::new_with_recovery(
            &tokens,
            Some(&IndexedSource::borrowed(source)),
            &ParseOptions::default(),
            &directives,
            session.begin_trial(SyntaxMemoGrade::Full),
            None,
            None,
        );
        let no_progress =
            custom::<_, jbotci_tree::Recovered<usize, SyntaxRecoveryItem>>(|_input| {
                Ok(jbotci_tree::Recovered::valid(1))
            });
        let repetition = recovered_greedy_many_field_parser(
            "bridi_with_leading_terms",
            0,
            0,
            false,
            no_progress,
        );
        let _ = repetition.parse_with_state(spanned.as_slice().split_spanned(eoi), &mut state);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vocative_warning_anchor_and_dedup_work_grows_linearly() {
        run_on_256_kib_stack(|| {
            let mut previous: Option<(usize, crate::RecoveryWork)> = None;
            for size in [1usize, 2, 4, 8, 16, 32] {
                let source = format!("{}mi ku", "a'oi do klama .i ".repeat(size));
                let words = segment_words_with_modifiers(&source).expect("valid morphology");
                let measured = with_recovery_work(|| {
                    crate::parse_syntax_entry_with_recovery_indexed(
                        crate::SyntaxParseEntry::Text,
                        &words,
                        &jbotci_source::IndexedSource::borrowed(&source),
                        &ParseOptions::default(),
                    )
                });
                let warnings = match measured.result.result.into_data() {
                    data!(SyntaxRecoveryParse::Valid { parse }) => parse.into_data().warnings,
                    data!(SyntaxRecoveryParse::Recovered { parse }) => parse.into_data().warnings,
                    other => panic!("repeated vocatives should produce a tree: {other:?}"),
                };
                assert_eq!(warnings.len(), size, "{size} vocatives");
                assert!(
                    warnings
                        .iter()
                        .enumerate()
                        .all(|(index, warning)| warning.anchor_index == 4 * index),
                    "{size} vocatives: {warnings:?}"
                );
                // Lower bounds keep each counter honest: without them, a counter that
                // stopped counting would pass the growth checks below as `0 <= 0`. The
                // parser builds its anchor map over every token and looks up the anchor of
                // each returned warning, and it tries to insert each returned warning into
                // the duplicate set at least once.
                let returned = warnings.len() as u64;
                assert!(
                    measured.work.warning_anchor_candidates >= words.len() as u64 + returned,
                    "{size} vocatives: {} anchor candidates for {} tokens and {returned} warnings",
                    measured.work.warning_anchor_candidates,
                    words.len()
                );
                assert!(
                    measured.work.warning_duplicate_probes >= returned,
                    "{size} vocatives: {} duplicate probes for {returned} warnings",
                    measured.work.warning_duplicate_probes
                );
                if let Some((previous_size, previous_work)) = previous
                    && size >= 4
                {
                    for (name, before, after) in [
                        (
                            "anchor candidates",
                            previous_work.warning_anchor_candidates,
                            measured.work.warning_anchor_candidates,
                        ),
                        (
                            "duplicate probes",
                            previous_work.warning_duplicate_probes,
                            measured.work.warning_duplicate_probes,
                        ),
                    ] {
                        assert!(
                            after * 100 <= before * 225,
                            "{name} grew superlinearly from {previous_size} to {size} vocatives: {before} -> {after}"
                        );
                    }
                }
                previous = Some((size, measured.work));
            }
        });
    }

    /// `mi` followed by `depth` nested preposed linkargs. Each level wraps the previous
    /// unit as `be lo … ku be'o broda`, so each outer link holds the next unit inside it.
    #[requires(depth > 0)]
    #[ensures(ret.len() == 20 * depth + 1)]
    fn nested_preposed_linkargs_source(depth: usize) -> String {
        let mut unit = String::from("be ko'a be'o broda");
        for _ in 1..depth {
            unit = format!("be lo {unit} ku be'o broda");
        }
        format!("mi {unit}")
    }

    /// `depth` nested free modifiers in a placement that CLL prohibits. Each level is
    /// `coi do'u to … toi`, so each outer `to` text holds the next level inside it.
    #[requires(depth > 0)]
    #[ensures(ret.len() == 16 * depth + 8)]
    fn nested_prohibited_free_modifier_source(depth: usize) -> String {
        let mut text = String::from("mi klama");
        for _ in 0..depth {
            text = format!("coi do'u to {text} toi");
        }
        text
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn measure_valid_warning_work(
        source: &str,
        options: &ParseOptions,
    ) -> (Vec<SyntaxWarning>, crate::RecoveryWork) {
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let measured = with_recovery_work(|| {
            crate::parse_syntax_entry_with_recovery_indexed(
                crate::SyntaxParseEntry::Text,
                &words,
                &jbotci_source::IndexedSource::borrowed(source),
                options,
            )
        });
        let data!(SyntaxRecoveryParse::Valid { parse }) = measured.result.result.into_data() else {
            panic!("{source:?} should parse as a valid tree");
        };
        (parse.into_data().warnings, measured.work)
    }

    /// A first-token search for a warning anchor must stop at its first token. Each
    /// preposed linkargs search would otherwise walk the whole nested unit inside its
    /// link, and the visits would grow with the square of the depth (#1349).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_preposed_linkargs_first_token_searches_stop_at_first_token() {
        run_on_fixture_worker_stack(|| {
            let dialect = parse_dialect_definition("()").expect("valid dialect definition");
            let options = ParseOptions::default().with_dialect_definition(&dialect);
            let mut previous: Option<(usize, crate::RecoveryWork)> = None;
            for depth in [1usize, 2, 4, 8, 16, 32] {
                let source = nested_preposed_linkargs_source(depth);
                let (warnings, work) = measure_valid_warning_work(&source, &options);
                let anchors = warnings
                    .iter()
                    .map(|warning| (warning.kind, warning.anchor_index))
                    .collect::<Vec<_>>();
                let expected = (0..depth)
                    .map(|level| {
                        (
                            ExperimentalConstruct::ExperimentalPreposedLinkargs,
                            2 * level + 1,
                        )
                    })
                    .collect::<Vec<_>>();
                assert_eq!(anchors, expected, "depth {depth}");
                assert_eq!(
                    work.warning_first_token_atom_visits, depth as u64,
                    "depth {depth}: each search must stop at its first token"
                );
                // The generated warning path looks up the anchor of each warning and tries
                // to insert each warning into the duplicate set.
                assert!(
                    work.warning_anchor_candidates >= depth as u64,
                    "depth {depth}: {work:?}"
                );
                assert!(
                    work.warning_duplicate_probes >= depth as u64,
                    "depth {depth}: {work:?}"
                );
                if let Some((previous_depth, previous_work)) = previous
                    && depth >= 4
                {
                    for (name, before, after) in [
                        (
                            "anchor candidates",
                            previous_work.warning_anchor_candidates,
                            work.warning_anchor_candidates,
                        ),
                        (
                            "duplicate probes",
                            previous_work.warning_duplicate_probes,
                            work.warning_duplicate_probes,
                        ),
                    ] {
                        assert!(
                            after * 100 <= before * 225,
                            "{name} grew superlinearly from depth {previous_depth} to {depth}: {before} -> {after}"
                        );
                    }
                }
                previous = Some((depth, work));
            }
        });
    }

    /// The CBM tail probe reads only the first tail token, and the warning stays on the
    /// descriptor.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cbm_la_name_probe_reads_the_name_once() {
        run_on_normal_stack(|| {
            let dialect = parse_dialect_definition("(cbm)").expect("valid dialect definition");
            let options = ParseOptions::default().with_dialect_definition(&dialect);
            let (warnings, work) = measure_valid_warning_work("la .lojban.", &options);
            let anchors = warnings
                .iter()
                .map(|warning| (warning.kind, warning.anchor_index))
                .collect::<Vec<_>>();
            assert_eq!(
                anchors,
                [
                    (ExperimentalConstruct::ExperimentalCbmLaNameAsDescriptor, 0),
                    (ExperimentalConstruct::ExperimentalCbmCmevlaSelbriWord, 1),
                ]
            );
            assert!(warnings[0].anchor.is_cmavo(Cmavo::La), "{warnings:?}");
            assert_eq!(work.warning_first_token_atom_visits, 1, "{work:?}");
        });
    }

    /// The anchor of a prohibited free-modifier placement is the first token of the
    /// free modifier. A `to … toi` free modifier can hold further free modifiers, so this
    /// search must also stop at its first token.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_prohibited_free_modifier_first_token_searches_stop_at_first_token() {
        run_on_fixture_worker_stack(|| {
            for depth in [1usize, 2, 4, 8, 16, 32] {
                let source = nested_prohibited_free_modifier_source(depth);
                let (warnings, work) =
                    measure_valid_warning_work(&source, &ParseOptions::default());
                let anchors = warnings
                    .iter()
                    .map(|warning| (warning.kind, warning.anchor_index))
                    .collect::<Vec<_>>();
                let expected = (0..depth)
                    .map(|level| {
                        (
                            ExperimentalConstruct::CllProhibitedFreeModifierPlacement,
                            3 * level + 2,
                        )
                    })
                    .collect::<Vec<_>>();
                assert_eq!(anchors, expected, "depth {depth}");
                assert_eq!(
                    work.warning_first_token_atom_visits, depth as u64,
                    "depth {depth}: each search must stop at its first token"
                );
            }
        });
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
}

#[cfg(test)]
mod recovery_history_tests;

#[cfg(test)]
mod trace_selection_tests;

#[cfg(test)]
mod dialect_recovery_tests;

#[cfg(test)]
mod raw_order_tests;

#[cfg(test)]
mod recovery_lifetime_tests {
    use super::*;

    #[invariant(true)]
    #[derive(Default)]
    struct SkippedTokens {
        tokens: Vec<Token>,
    }

    impl<'tree> generated::generated_model::recovered::TreeWalker<'tree> for SkippedTokens {
        #[requires(true)]
        #[ensures(true)]
        fn walk_recovered_error(&mut self, item: &'tree SyntaxRecoveryItem) {
            if let Some(tokens) = item.skipped_tokens() {
                self.tokens.extend_from_slice(tokens);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn memo_grade_state<'tokens>(
        session: &mut SyntaxRecoveryMemoSession<'tokens>,
        grade: SyntaxMemoGrade,
    ) -> ParserState<'tokens> {
        let source = "mi zo'u do .i mi klama";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let directive = RecoveryDirective::new(
            RuleInstance::new("owner", TokenLocation::eof(0)),
            TokenLocation::eof(0),
            TokenLocation::eof(2),
            ResumeTarget::Field { step: 0 },
            0,
            SyntaxError::NotImplemented,
        )
        .into_boundary_resync(TokenLocation::eof(1));
        ParserState::new_with_recovery(
            &tokens,
            Some(&IndexedSource::borrowed(source)),
            &ParseOptions::default(),
            &[directive],
            session.begin_trial(grade),
            None,
            None,
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn store_memo_grade_success(state: &mut ParserState<'_>) {
        let location = TokenLocation::eof(0);
        state.begin_syntax_memo_rule_frame();
        state.observe_syntax_rule(RuleInstance::new("shared", location));
        let context = state.syntax_memo_context();
        assert!(state.store_syntax_memo_success(
            "shared",
            location,
            context,
            location,
            SyntaxMemoValue::from_shared(Rc::new(())),
            Vec::new(),
        ));
        state.finish_syntax_memo_rule_frame();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fresh_full_trial_replays_earlier_checkpoint_without_local_record() {
        let mut session = SyntaxRecoveryMemoSession::new();
        let location = TokenLocation::eof(0);
        let instance = RuleInstance::new("observed", location);
        let mut first = memo_grade_state(&mut session, SyntaxMemoGrade::Full);
        first.begin_syntax_memo_rule_frame();
        first.observe_syntax_rule(RuleInstance::new("shared", location));
        let context = first.syntax_memo_context();
        first.record_recovery_checkpoint(instance, location, 2, RecoveryCheckpointKind::FieldStart);
        assert!(first.store_syntax_memo_success(
            "shared",
            location,
            context,
            location,
            SyntaxMemoValue::from_shared(Rc::new(())),
            Vec::new(),
        ));
        first.finish_syntax_memo_rule_frame();
        drop(first);
        session.finish_trial(1);

        let mut second = memo_grade_state(&mut session, SyntaxMemoGrade::Full);
        second.begin_syntax_memo_rule_frame();
        let context = second.syntax_memo_context();
        let hit = second
            .syntax_memo_success("shared", location, context)
            .expect("the fresh trial can hit the earlier Full memo");
        let replay = second.apply_syntax_memo_success(hit);
        second.replay_syntax_memo_side_effects(&replay.side_effects);
        second.finish_syntax_memo_rule_frame();
        let finish = second.finish();
        let index = RecoveryCheckpointIndex::from_checkpoints(
            finish.recovery_checkpoints_for_positions(location, location),
        );
        assert!(index.contains_local_exact_site(
            instance,
            location,
            ResumeTarget::Field { step: 2 }
        ));
        assert!(!index.contains_local_exact_site(
            instance,
            location,
            ResumeTarget::Field { step: 1 }
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn memo_grade_filters_recognition_and_full_hits() {
        let mut session = SyntaxRecoveryMemoSession::new();
        let mut recognition = memo_grade_state(&mut session, SyntaxMemoGrade::Recognition);
        store_memo_grade_success(&mut recognition);
        drop(recognition);
        session.finish_trial(1);

        let mut full = memo_grade_state(&mut session, SyntaxMemoGrade::Full);
        full.begin_syntax_memo_rule_frame();
        let context = full.syntax_memo_context();
        assert!(
            full.syntax_memo_success("shared", TokenLocation::eof(0), context)
                .is_none()
        );
        drop(full);
        session.finish_trial(2);

        let mut full = memo_grade_state(&mut session, SyntaxMemoGrade::Full);
        store_memo_grade_success(&mut full);
        drop(full);
        session.finish_trial(3);

        let mut recognition = memo_grade_state(&mut session, SyntaxMemoGrade::Recognition);
        recognition.begin_syntax_memo_rule_frame();
        let context = recognition.syntax_memo_context();
        assert!(
            recognition
                .syntax_memo_success("shared", TokenLocation::eof(0), context)
                .is_some()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn full_memo_entry_replaces_recognition_entry() {
        let mut session = SyntaxRecoveryMemoSession::new();
        let mut recognition = memo_grade_state(&mut session, SyntaxMemoGrade::Recognition);
        store_memo_grade_success(&mut recognition);
        drop(recognition);
        session.finish_trial(1);

        let mut full = memo_grade_state(&mut session, SyntaxMemoGrade::Full);
        store_memo_grade_success(&mut full);
        drop(full);
        session.finish_trial(2);

        let key = RuleInstance::new("shared", TokenLocation::eof(0));
        assert!(session.full.insensitive_successes.contains_key(&key));
        assert!(!session.recognition.insensitive_successes.contains_key(&key));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejected_trial_store_is_unreachable_after_finish() {
        let directive = RecoveryDirective::new(
            RuleInstance::new("owner", TokenLocation::eof(0)),
            TokenLocation::eof(0),
            TokenLocation::eof(0),
            ResumeTarget::Field { step: 0 },
            0,
            SyntaxError::NotImplemented,
        );
        let mut session = SyntaxRecoveryMemoSession::new();
        let first = ParserState::new_with_recovery(
            &[],
            None,
            &ParseOptions::default(),
            std::slice::from_ref(&directive),
            session.begin_trial(SyntaxMemoGrade::Full),
            None,
            None,
        );
        let first_store = Rc::downgrade(&first.recovery_trial.as_ref().unwrap().memo_trial.store);
        drop(first);
        session.finish_trial(1);
        assert!(first_store.upgrade().is_none());
        let base = Rc::clone(&session.full);

        let second = ParserState::new_with_recovery(
            &[],
            None,
            &ParseOptions::default(),
            std::slice::from_ref(&directive),
            session.begin_trial(SyntaxMemoGrade::Full),
            None,
            None,
        );
        let second_store = Rc::downgrade(&second.recovery_trial.as_ref().unwrap().memo_trial.store);
        drop(second);
        session.finish_trial(2);

        assert!(second_store.upgrade().is_none());
        assert!(Rc::ptr_eq(&base, &session.full));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_success_hit_preserves_the_observed_failure_bound() {
        let source = "mi zo'u do .i mi klama";
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let start = TokenLocation::at_index(1, tokens.len());
        let end = TokenLocation::at_index(3, tokens.len());
        let observed = TokenLocation::eof(tokens.len());
        let directive = RecoveryDirective::new(
            RuleInstance::new("owner", TokenLocation::at_index(0, tokens.len())),
            TokenLocation::at_index(3, tokens.len()),
            TokenLocation::at_index(3, tokens.len()),
            ResumeTarget::Field { step: 2 },
            0,
            SyntaxError::NotImplemented,
        )
        .into_boundary_resync(TokenLocation::eof(0));
        let directives = [directive];
        let options = ParseOptions::default();
        let mut session = SyntaxRecoveryMemoSession::new();
        let mut first = ParserState::new_with_recovery(
            &tokens,
            Some(&IndexedSource::borrowed(source)),
            &options,
            &directives,
            session.begin_trial(SyntaxMemoGrade::Full),
            None,
            None,
        );
        first.begin_syntax_memo_rule_frame();
        first.observe_syntax_rule(RuleInstance::new("shared", start));
        first.note_observed_failure_location(observed);
        let context = first.syntax_memo_context();
        assert!(first.store_syntax_memo_success(
            "shared",
            start,
            context,
            end,
            SyntaxMemoValue::from_shared(Rc::new(())),
            Vec::new(),
        ));
        first.finish_syntax_memo_rule_frame();
        drop(first);
        session.finish_trial(1);

        let mut second = ParserState::new_with_recovery(
            &tokens,
            Some(&IndexedSource::borrowed(source)),
            &options,
            &directives,
            session.begin_trial(SyntaxMemoGrade::Full),
            None,
            None,
        );
        second.begin_syntax_memo_rule_frame();
        let context = second.syntax_memo_context();
        let hit = second
            .syntax_memo_success("shared", start, context)
            .expect("the second trial shares the insensitive success");
        second.apply_syntax_memo_success(hit);
        assert!(second.observed_failure_upper_bound() >= observed);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_retry_does_not_copy_checkpoint_snapshots_for_l() {
        for size in [48usize, 96] {
            let source = "lo ".repeat(size);
            let words =
                jbotci_morphology::segment_words_with_modifiers(&source).expect("valid morphology");
            let tokens = syntax_tokens(&words);
            let measured = with_recovery_work(|| {
                crate::parse_syntax_tokens_with_recovery_indexed(
                    &tokens,
                    &jbotci_source::IndexedSource::borrowed(&source),
                    &ParseOptions::default(),
                )
            });
            let data!(SyntaxRecoveryParse::Recovered { parse }) =
                measured.result.result.into_data()
            else {
                panic!("L({size}) should return a recovered parse");
            };
            assert_eq!(parse.errors.len(), 1, "L({size})");
            assert!(matches!(
                &parse.errors[0],
                SyntaxError::Parse {
                    kind: crate::SyntaxErrorKind::IncompleteSumti,
                    byte_start,
                    byte_end,
                    ..
                } if *byte_start == size * 3 - 1 && *byte_end == size * 3 - 1
            ));
            let mut skipped = SkippedTokens::default();
            generated::generated_model::recovered::TreeWalkable::walk_with(
                parse.parse_tree.as_ref(),
                &mut skipped,
            );
            assert_eq!(skipped.tokens, tokens, "L({size}) skipped token order");
            assert_eq!(measured.work.detail_passes, 0, "L({size})");
            assert!(measured.work.strict_checkpoint_records > 0, "L({size})");
            assert!(measured.work.strict_checkpoint_sites > 0, "L({size})");
            assert!(
                measured.work.strict_checkpoint_sites <= measured.work.strict_checkpoint_records
            );
            assert_eq!(measured.work.checkpoint_elements_copied, 0, "L({size})");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_retry_does_not_copy_checkpoint_snapshots_for_w71_late_error() {
        // The complete w71 narrative from jbocirvei, with " .i mi ku"
        // appended as in the real-input recovery comparison.
        let source = include_str!("testdata/w71-late.txt");
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let measured = with_recovery_work(|| {
            crate::parse_syntax_tokens_with_recovery_indexed(
                &tokens,
                &jbotci_source::IndexedSource::borrowed(source),
                &ParseOptions::default(),
            )
        });
        let data!(SyntaxRecoveryParse::Recovered { parse }) = measured.result.result.into_data()
        else {
            panic!("the late error should produce a recovered parse");
        };
        assert_eq!(parse.errors.len(), 1);
        assert!(matches!(
            &parse.errors[0],
            SyntaxError::Parse {
                kind: crate::SyntaxErrorKind::UnexpectedCmavo,
                ..
            }
        ));
        let mut skipped = SkippedTokens::default();
        generated::generated_model::recovered::TreeWalkable::walk_with(
            parse.parse_tree.as_ref(),
            &mut skipped,
        );
        assert_eq!(skipped.tokens.len(), 1);
        assert_eq!(skipped.tokens[0].cmavo(), Some(Cmavo::Ku));
        assert_eq!(measured.work.trials, 1);
        assert_eq!(measured.work.detail_passes, 0);
        assert!(measured.work.strict_checkpoint_records > 0);
        assert!(measured.work.strict_checkpoint_sites > 0);
        assert!(measured.work.strict_checkpoint_sites <= measured.work.strict_checkpoint_records);
        assert_eq!(measured.work.checkpoint_elements_copied, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn trial_measurement_counters_do_not_leak_into_strict_parse() {
        let source = "lo broda ".repeat(64);
        let words =
            jbotci_morphology::segment_words_with_modifiers(&source).expect("valid morphology");
        let tokens = syntax_tokens(&words);
        let measured = with_recovery_work(|| {
            crate::parse_syntax_tokens_with_recovery_indexed(
                &tokens,
                &jbotci_source::IndexedSource::borrowed(&source),
                &ParseOptions::default(),
            )
        });
        assert!(matches!(
            measured.result.result.as_data(),
            SyntaxRecoveryParseData::Valid { .. }
        ));
        assert_eq!(measured.work.trials, 0);
        assert_eq!(measured.work.trial_context_frames_compared, 0);
        assert_eq!(measured.work.trial_payload_group_elements_cloned, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn candidate_checkpoint_restores_through_undo_without_replacing_generations() {
        let expected = |token: &str| {
            SyntaxParseError::expected(
                (0..0).into(),
                vec![new!(crate::SyntaxExpectedToken::Named(token.to_owned()))],
            )
            .at_site(FailureSite::new(
                TokenLocation::eof(0),
                TokenLocation::eof(0),
            ))
        };
        let mut candidates = DiagnosticCandidateCollection::default();
        candidates.merge(expected("lo"));
        let original = candidates.generation.candidates[0].clone();
        let original_hash = original.parser_candidate_hash_for_dedup();
        let mark = candidates.mark();
        candidates.merge(expected("broda"));

        assert_eq!(candidates.len(), 2);
        let suffix = candidates.undo[mark..].to_vec();
        assert_eq!(suffix.len(), 1);
        assert!(matches!(suffix[0], DiagnosticCandidateUndo::Push { .. }));
        candidates.restore(mark);

        assert_eq!(candidates.len(), 1);
        assert!(candidates.generation.candidates[0].same_report_content(&original));
        assert_eq!(
            candidates
                .generation
                .hash_buckets
                .get(&original_hash.expect("the original candidate has a hash"))
                .map(Vec::as_slice),
            Some(&[0][..])
        );
        assert_eq!(
            candidates
                .generation
                .hash_buckets
                .values()
                .map(Vec::len)
                .sum::<usize>(),
            1
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn untraced_memo_advances_do_not_step_through_tokens() {
        let mut previous: Option<(crate::RecoveryWork, u64)> = None;
        for size in [32usize, 64, 128] {
            let source = format!("mi klama {}", "lo nu mi klama ".repeat(size));
            let words = jbotci_morphology::segment_words_with_modifiers(&source).unwrap();
            let tokens = syntax_tokens(&words);
            let counted = with_parser_work_budget(
                crate::ParserWorkBudget {
                    trials: None,
                    recovery_memo_stores: None,
                    syntax_memo_stores: None,
                },
                || {
                    with_recovery_work(|| {
                        crate::parse_syntax_tokens_with_recovery_indexed(
                            &tokens,
                            &jbotci_source::IndexedSource::borrowed(&source),
                            &ParseOptions::default(),
                        )
                    })
                },
            );
            let run = counted.result;
            assert!(counted.work.syntax_memo_stores > 0);
            assert_eq!(counted.work.recovery_memo_stores, 0);
            let data!(SyntaxRecoveryParse::Valid { parse }) = run.result.result.into_data() else {
                panic!("W({size}) should parse without recovery");
            };
            assert!(parse.warnings.is_empty());
            assert_eq!(run.work.trials, 0);
            assert_eq!(run.work.context_comparison_requests, 0);
            assert_eq!(
                run.work.memo_advance_scalar_steps, 0,
                "W({size}): {:?}",
                run.work
            );
            assert!(run.work.memo_advance_requests > 0 && run.work.memo_advance_distance > 0);
            if let Some((before, stores)) = previous {
                for (a, b) in [
                    (stores, counted.work.syntax_memo_stores),
                    (before.token_reads, run.work.token_reads),
                    (before.distinct_grammar_keys, run.work.distinct_grammar_keys),
                    (before.memo_advance_requests, run.work.memo_advance_requests),
                ] {
                    assert!(
                        u128::from(b) * 100 <= u128::from(a) * 225,
                        "W({size}): {a} -> {b}"
                    );
                }
            }
            previous = Some((run.work, counted.work.syntax_memo_stores));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_w_context_work_stops_at_shared_tails() {
        let mut previous: Option<crate::RecoveryWork> = None;
        for size in [32usize, 64, 128] {
            let source = format!("mi klama {}", "lo nu mi klama ".repeat(size));
            let words = jbotci_morphology::segment_words_with_modifiers(&source).unwrap();
            let run = with_recovery_work(|| {
                crate::parse_syntax_tree_with_source_and_options(
                    &words,
                    &source,
                    &ParseOptions::default(),
                )
            });
            assert!(run.result.is_ok(), "W({size}) must parse strictly");
            assert!(run.work.context_comparison_requests > 0);
            assert!(run.work.context_shared_tail_stops > 0);
            if let Some(before) = previous {
                for (a, b) in [
                    (
                        before.context_comparison_requests,
                        run.work.context_comparison_requests,
                    ),
                    (
                        before.context_value_comparisons,
                        run.work.context_value_comparisons,
                    ),
                ] {
                    assert!(
                        u128::from(b) * 100 <= u128::from(a) * 225,
                        "W({size}): {a} -> {b}"
                    );
                }
            }
            previous = Some(run.work);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_growth_families_reject_eof_without_full_reports() {
        let mut previous: Option<(&'static str, crate::RecoveryWork)> = None;
        for family in ["L", "U", "K"] {
            for size in [16usize, 32, 64] {
                let source = match family {
                    "L" => "lo ".repeat(size),
                    "U" => "lo nu ".repeat(size),
                    "K" => format!("mi klama {}mi ku", "lo nu ".repeat(size)),
                    _ => unreachable!(),
                };
                let words = jbotci_morphology::segment_words_with_modifiers(&source)
                    .expect("valid morphology");
                let tokens = syntax_tokens(&words);
                let measured = with_recovery_work(|| {
                    crate::parse_syntax_tokens_with_recovery_indexed(
                        &tokens,
                        &jbotci_source::IndexedSource::borrowed(&source),
                        &ParseOptions::default(),
                    )
                });
                let data!(SyntaxRecoveryParse::Recovered { parse }) =
                    measured.result.result.into_data()
                else {
                    panic!("{family}({size}) should return its recovered diagnostic");
                };
                assert_eq!(parse.errors.len(), 1);
                let work = measured.work;
                assert_eq!(work.prepared_token_calls, 1);
                assert_eq!(work.source_calls, 0);
                assert_eq!(work.full_failure_reports, 0, "{family}({size}): {work:?}");
                assert!(work.trial_context_frames_compared > 0, "{family}({size})");
                assert!(
                    work.trial_payload_group_elements_cloned > 0,
                    "{family}({size})"
                );
                assert_eq!(work.checkpoint_elements_copied, 0, "{family}({size})");
                assert_eq!(work.rank_short_labels, 0, "{family}({size})");
                if let Some((_, previous_work)) =
                    previous.as_ref().filter(|(name, _)| *name == family)
                {
                    assert!(
                        work.token_reads * 100 <= previous_work.token_reads * 225,
                        "{family}({size}) token reads grew superlinearly: {} -> {}",
                        previous_work.token_reads,
                        work.token_reads,
                    );
                    assert!(
                        work.distinct_grammar_keys * 100
                            <= previous_work.distinct_grammar_keys * 225,
                        "{family}({size}) grammar keys grew superlinearly: {} -> {}",
                        previous_work.distinct_grammar_keys,
                        work.distinct_grammar_keys,
                    );
                    if size > 32 {
                        for (name, before, after) in [
                            ("rank labels", previous_work.rank_labels, work.rank_labels),
                            (
                                "rank path steps",
                                previous_work.rank_path_steps,
                                work.rank_path_steps,
                            ),
                            (
                                "rank nodes painted",
                                previous_work.rank_nodes_painted,
                                work.rank_nodes_painted,
                            ),
                            (
                                "rank jump steps",
                                previous_work.rank_jump_steps,
                                work.rank_jump_steps,
                            ),
                        ] {
                            assert!(
                                after * 100 <= before * 225,
                                "{family}({size}) {name} grew superlinearly: {before} -> {after}"
                            );
                        }
                    }
                }
                previous = Some((family, work));
            }
            previous = None;
        }
    }
}
