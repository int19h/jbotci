#![cfg_attr(feature = "expensive_contracts", allow(dead_code))]

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

use super::diagnostic_payload::ExpectedTokenGroup;
use super::*;
use crate::{SyntaxConstructContext, SyntaxError, SyntaxWarning};
use rustc_hash::FxHasher;
use std::hash::{Hash, Hasher};
use std::sync::atomic::{AtomicUsize, Ordering};

const HISTORY_INPUT: &str = "mi se mi .e .i nai";
const REFERENCE_FULL_ATTEMPTS: usize = 15;

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum HistoryOutcome {
    Success,
    Failure,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct HistoryWriter {
    attempt: usize,
    rule: &'static str,
    start: TokenLocation,
    outcome: HistoryOutcome,
    occurrence: usize,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ErrorSnapshot {
    position: TokenLocation,
    extent: Option<FailureSite>,
    span: Span,
    refusal: bool,
    found: Option<SyntaxFound>,
    custom_kind: Option<SyntaxParseCustomKind>,
    groups: Vec<ExpectedTokenGroup>,
    paths: Vec<Vec<SyntaxConstructContext>>,
    hint: Option<SyntaxConstructContext>,
    active_contexts: Vec<SyntaxContextFrame>,
    active_rules: Vec<SyntaxRuleFrame>,
    branches: Vec<usize>,
}

impl ErrorSnapshot {
    #[requires(true)]
    #[ensures(true)]
    fn new(error: &SyntaxParseError<'_>) -> Self {
        Self {
            position: error.failure_location(),
            extent: error.site(),
            span: error.span,
            refusal: error.refusal,
            found: error.found.clone(),
            custom_kind: error.custom_kind,
            groups: error.expected_groups.to_vec(),
            paths: error.context_paths.to_vec(),
            hint: error.preferred_context_hint.clone(),
            active_contexts: error.active_contexts.inner_to_outer().cloned().collect(),
            active_rules: error.active_rule_frames_inner_to_outer().cloned().collect(),
            branches: error
                .same_position_branches
                .iter()
                .map(|branch| record_error_snapshot(branch))
                .collect(),
        }
    }
}

#[invariant(::Candidate(_) => true)]
#[invariant(::Nested { .. } => true)]
#[invariant(::Restricted { .. } => true)]
#[invariant(::Preserved(_) => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum ObservationSnapshot {
    Candidate(usize),
    Nested {
        id: SyntaxDiagnosticObservationId,
        invoked_at: Vec<SyntaxRuleFrame>,
    },
    Restricted {
        start: TokenLocation,
        observations: Vec<ObservationSnapshot>,
        restored_at: Vec<SyntaxRuleFrame>,
    },
    Preserved(usize),
}

impl ObservationSnapshot {
    #[requires(true)]
    #[ensures(true)]
    fn new(observation: &SyntaxDiagnosticObservation<'_>) -> Self {
        match observation.as_data() {
            data!(SyntaxDiagnosticObservation::Candidate(error)) => {
                Self::Candidate(record_error_snapshot(error))
            }
            data!(SyntaxDiagnosticObservation::Nested(replay)) => Self::Nested {
                id: replay.observations.id,
                invoked_at: replay.invoked_at.inner_to_outer().cloned().collect(),
            },
            data!(SyntaxDiagnosticObservation::Restricted {
                start,
                observations,
                restored_at,
            }) => Self::Restricted {
                start: *start,
                observations: observations.iter().map(Self::new).collect(),
                restored_at: restored_at.inner_to_outer().cloned().collect(),
            },
            data!(SyntaxDiagnosticObservation::Preserved(error)) => {
                Self::Preserved(record_error_snapshot(error))
            }
        }
    }
}

#[invariant(::Push { .. } => true)]
#[invariant(::Extent { .. } => true)]
#[invariant(::ReplaceGeneration { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum UndoSnapshot {
    Push {
        previous_furthest: Option<TokenLocation>,
    },
    Extent {
        index: usize,
        previous: usize,
    },
    ReplaceGeneration {
        furthest: Option<TokenLocation>,
        candidates: Vec<usize>,
        buckets: Vec<Vec<usize>>,
    },
}

impl UndoSnapshot {
    #[requires(true)]
    #[ensures(true)]
    fn new(undo: &DiagnosticCandidateUndo<'_>) -> Self {
        match undo {
            DiagnosticCandidateUndo::Push {
                previous_furthest, ..
            } => Self::Push {
                previous_furthest: *previous_furthest,
            },
            DiagnosticCandidateUndo::Extent { index, previous } => Self::Extent {
                index: *index,
                previous: record_error_snapshot(previous),
            },
            DiagnosticCandidateUndo::ReplaceGeneration(previous) => Self::ReplaceGeneration {
                furthest: previous.furthest,
                candidates: previous
                    .candidates
                    .iter()
                    .map(record_error_snapshot)
                    .collect(),
                buckets: sorted_buckets(&previous.hash_buckets),
            },
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn sorted_buckets(buckets: &HashMap<u64, Vec<usize>>) -> Vec<Vec<usize>> {
    let mut buckets = buckets.values().cloned().collect::<Vec<_>>();
    buckets.sort();
    buckets
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct FrameSnapshot {
    id: SyntaxDiagnosticObservationId,
    caller_rules: Vec<SyntaxRuleFrame>,
    observations: Vec<ObservationSnapshot>,
    finalized: Option<(SyntaxDiagnosticObservationId, Vec<SyntaxRuleFrame>)>,
}

impl FrameSnapshot {
    #[requires(true)]
    #[ensures(true)]
    fn new(frame: &SyntaxMemoRuleFrame<'_>) -> Self {
        Self {
            id: frame.diagnostic_observation_id,
            caller_rules: frame.caller_rules.inner_to_outer().cloned().collect(),
            observations: frame
                .diagnostic_observations
                .iter()
                .map(ObservationSnapshot::new)
                .collect(),
            finalized: frame
                .finalized_diagnostic_observations
                .as_ref()
                .map(|replay| {
                    (
                        replay.observations.id,
                        replay.invoked_at.inner_to_outer().cloned().collect(),
                    )
                }),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct DiagnosticStateSnapshot {
    furthest: Option<TokenLocation>,
    candidates: Vec<usize>,
    undo: Vec<UndoSnapshot>,
    buckets: Vec<Vec<usize>>,
    applied: Vec<SyntaxDiagnosticObservationId>,
    replayed: Vec<SyntaxDiagnosticObservationId>,
    roots: Vec<ObservationSnapshot>,
    frames: Vec<FrameSnapshot>,
    active_contexts: Vec<SyntaxContextFrame>,
    active_rules: Vec<SyntaxRuleFrame>,
}

impl DiagnosticStateSnapshot {
    #[requires(true)]
    #[ensures(true)]
    fn new(state: &ParserState<'_>) -> Self {
        Self {
            furthest: state.diagnostic_candidates.furthest(),
            candidates: state
                .diagnostic_candidates
                .iter()
                .map(record_error_snapshot)
                .collect(),
            undo: state
                .diagnostic_candidates
                .undo
                .iter()
                .map(UndoSnapshot::new)
                .collect(),
            buckets: sorted_buckets(&state.diagnostic_candidates.generation.hash_buckets),
            applied: state.applied_syntax_diagnostic_log.clone(),
            replayed: state
                .replayed_syntax_diagnostic_observations
                .iter()
                .copied()
                .collect(),
            roots: state
                .root_diagnostic_observations
                .iter()
                .map(ObservationSnapshot::new)
                .collect(),
            frames: state
                .syntax_memo_rule_frames
                .iter()
                .map(FrameSnapshot::new)
                .collect(),
            active_contexts: state.active_syntax_contexts.clone(),
            active_rules: state.active_syntax_rules.clone(),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct HistoryEnd {
    attempt: usize,
    succeeded: bool,
    state: DiagnosticStateSnapshot,
}

#[invariant(::Attempt { .. } => true)]
#[invariant(::Store { .. } => true)]
#[invariant(::Hit { .. } => true)]
#[invariant(::Error { .. } => true)]
#[invariant(::State { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum HistoryEvent {
    Attempt {
        id: usize,
        directives: Vec<RecoveryDirective>,
    },
    Store {
        attempt: usize,
        writer: HistoryWriter,
        sensitive: bool,
        recovery_index: Option<usize>,
    },
    Hit {
        attempt: usize,
        outcome: HistoryOutcome,
        rule: &'static str,
        start: TokenLocation,
        writer: HistoryWriter,
        sensitive: bool,
        recovery_index: Option<usize>,
    },
    Error {
        attempt: usize,
        kind: &'static str,
        error: usize,
    },
    State {
        attempt: usize,
        kind: &'static str,
        state: DiagnosticStateSnapshot,
    },
}

#[invariant(::Success { .. } => true)]
#[invariant(::Progress { .. } => true)]
#[invariant(::Rejected => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum HistoryClassification {
    Success {
        effective_fail_token_indices: Vec<TokenLocation>,
        fired_left_of_declared_failure: bool,
    },
    Progress {
        effective_fail_token_indices: Vec<TokenLocation>,
    },
    Rejected,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct HistoryProposal {
    id: usize,
    reporting: FailureReporting,
    directives: Vec<RecoveryDirective>,
    classification: Option<HistoryClassification>,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct HistoryDrain {
    trigger: usize,
    drained: Vec<usize>,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq)]
struct FinalResultSnapshot {
    tree: Box<generated::generated_model::recovered::TextSyntax>,
    errors: Vec<SyntaxError>,
    warnings: Vec<SyntaxWarning>,
}

impl FinalResultSnapshot {
    #[requires(true)]
    #[ensures(true)]
    fn new(attempt: &SyntaxRecoveryParseAttempt) -> Self {
        let data!(SyntaxRecoveryParse::Recovered { parse }) = attempt.result.as_data() else {
            panic!("the history input has a recovered result");
        };
        Self {
            tree: parse.parse_tree.clone(),
            errors: parse.errors.clone(),
            warnings: parse.warnings.clone(),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Default, PartialEq)]
struct HistorySchedule {
    proposals: Vec<HistoryProposal>,
    drains: Vec<HistoryDrain>,
    saved_success: Option<usize>,
    chosen_success: Option<usize>,
    final_result: Option<FinalResultSnapshot>,
}

#[invariant(true)]
#[derive(Debug, Clone, Default, PartialEq)]
struct HistoryStream {
    full_events: Vec<HistoryEvent>,
    full_ends: Vec<HistoryEnd>,
    rendering_trailer: Vec<String>,
    errors: Vec<ErrorSnapshot>,
    memo_finishes: Vec<usize>,
    schedule: HistorySchedule,
}

impl HistoryStream {
    #[requires(self.rendering_trailer.is_empty() && expected.rendering_trailer.is_empty())]
    #[ensures(true)]
    fn compare(&self, expected: &Self) -> Result<(), String> {
        for (index, (actual, expected)) in self
            .full_events
            .iter()
            .zip(&expected.full_events)
            .enumerate()
        {
            if actual != expected {
                return Err(format!(
                    "full event {index} differs: expected {expected:?}, got {actual:?}"
                ));
            }
        }
        if self.full_events.len() != expected.full_events.len() {
            return Err(format!(
                "full event lengths differ: expected {}, got {}",
                expected.full_events.len(),
                self.full_events.len()
            ));
        }
        if self.full_ends != expected.full_ends {
            return Err(format!(
                "full parser ends differ: expected {:?}, got {:?}",
                expected.full_ends, self.full_ends
            ));
        }
        if self.errors != expected.errors {
            for (index, (actual, expected)) in self.errors.iter().zip(&expected.errors).enumerate()
            {
                if actual != expected {
                    return Err(format!(
                        "error snapshot {index} differs: expected {expected:?}, got {actual:?}"
                    ));
                }
            }
            return Err(format!(
                "error snapshot arena lengths differ: expected {}, got {}",
                expected.errors.len(),
                self.errors.len()
            ));
        }
        if self.memo_finishes != expected.memo_finishes {
            return Err(format!(
                "memo finishes differ: expected {:?}, got {:?}",
                expected.memo_finishes, self.memo_finishes
            ));
        }
        self.validate_blocks()?;
        expected.validate_blocks()?;
        self.validate_writers()?;
        expected.validate_writers()?;
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn full_attempts(&self) -> Vec<usize> {
        self.full_events
            .iter()
            .filter_map(|event| match event {
                HistoryEvent::Attempt { id, .. } => Some(*id),
                _ => None,
            })
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn validate_blocks(&self) -> Result<(), String> {
        let attempts = self.full_attempts();
        let ends = self
            .full_ends
            .iter()
            .map(|end| end.attempt)
            .collect::<Vec<_>>();
        if ends != attempts {
            return Err(format!(
                "full parser ends do not match blocks: {ends:?} versus {attempts:?}"
            ));
        }
        if self.memo_finishes != attempts {
            return Err(format!(
                "memo finishes do not match full blocks: {:?} versus {:?}",
                self.memo_finishes, attempts
            ));
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn validate_writers(&self) -> Result<(), String> {
        type InsensitiveKey = (HistoryOutcome, &'static str, TokenLocation);
        type SensitiveKey = (InsensitiveKey, usize, usize);
        let mut insensitive: HashMap<InsensitiveKey, HistoryWriter> = HashMap::default();
        let mut sensitive: HashMap<SensitiveKey, HistoryWriter> = HashMap::default();
        for event in &self.full_events {
            match event {
                HistoryEvent::Attempt { .. } => sensitive.clear(),
                HistoryEvent::Store {
                    attempt,
                    writer,
                    sensitive: is_sensitive,
                    recovery_index,
                } => {
                    if *attempt != writer.attempt {
                        return Err(format!(
                            "store attempt does not match its writer: {event:?}"
                        ));
                    }
                    let key = (writer.outcome, writer.rule, writer.start);
                    if *is_sensitive {
                        let recovery_index = recovery_index.ok_or_else(|| {
                            format!("sensitive store has no recovery index: {event:?}")
                        })?;
                        sensitive.insert((key, *attempt, recovery_index), writer.clone());
                    } else {
                        if recovery_index.is_some() {
                            return Err(format!(
                                "insensitive store has a recovery index: {event:?}"
                            ));
                        }
                        insensitive.insert(key, writer.clone());
                    }
                }
                HistoryEvent::Hit {
                    attempt,
                    outcome,
                    rule,
                    start,
                    writer,
                    sensitive: is_sensitive,
                    recovery_index,
                } => {
                    let key = (*outcome, *rule, *start);
                    if (*outcome, *rule, *start) != (writer.outcome, writer.rule, writer.start) {
                        return Err(format!("hit key does not match its writer: {event:?}"));
                    }
                    let origin = if *is_sensitive {
                        let recovery_index = recovery_index.ok_or_else(|| {
                            format!("sensitive hit has no recovery index: {event:?}")
                        })?;
                        sensitive.get(&(key, *attempt, recovery_index))
                    } else {
                        if recovery_index.is_some() {
                            return Err(format!("insensitive hit has a recovery index: {event:?}"));
                        }
                        insensitive.get(&key)
                    };
                    if origin != Some(writer) {
                        return Err(format!(
                            "hit writer differs from the latest store: expected {origin:?}, got {event:?}"
                        ));
                    }
                }
                HistoryEvent::Error { .. } | HistoryEvent::State { .. } => {}
            }
        }
        Ok(())
    }
}

#[invariant(true)]
#[derive(Debug, Default)]
struct HistoryState {
    next_attempt: usize,
    current_attempt: usize,
    reporting: Option<FailureReporting>,
    full_attempt_limit: Option<usize>,
    stream: HistoryStream,
    writers: HashMap<usize, HistoryWriter>,
    occurrences: HashMap<(usize, &'static str, TokenLocation, HistoryOutcome), usize>,
    trial_aliases: HashMap<usize, usize>,
    error_ids: HashMap<u64, Vec<usize>>,
    force_full: bool,
}

thread_local! {
    static HISTORY: RefCell<Option<HistoryState>> = const { RefCell::new(None) };
}

#[invariant(true)]
struct HistoryRunScope {
    completed: bool,
}

impl HistoryRunScope {
    #[requires(HISTORY.with_borrow(|state| state.is_none()))]
    #[ensures(true)]
    fn new(force_full: bool, full_attempt_limit: Option<usize>) -> Self {
        HISTORY.with_borrow_mut(|state| {
            *state = Some(HistoryState {
                force_full,
                full_attempt_limit,
                ..HistoryState::default()
            });
        });
        Self { completed: false }
    }

    #[requires(!self.completed)]
    #[ensures(true)]
    fn finish(mut self) -> HistoryStream {
        self.completed = true;
        HISTORY.with_borrow_mut(|state| state.take().expect("the history scope is active").stream)
    }
}

impl Drop for HistoryRunScope {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        if !self.completed {
            HISTORY.with_borrow_mut(|state| {
                *state = None;
            });
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn force_full_history() -> bool {
    HISTORY.with_borrow(|state| state.as_ref().is_some_and(|state| state.force_full))
}

#[requires(true)]
#[ensures(true)]
fn history_enabled() -> bool {
    HISTORY.with_borrow(|state| {
        state
            .as_ref()
            .is_some_and(|state| state.reporting == Some(FailureReporting::Full))
    })
}

#[requires(true)]
#[ensures(true)]
fn record_event(event: HistoryEvent) {
    HISTORY.with_borrow_mut(|state| {
        let Some(state) = state.as_mut().filter(|state| {
            state.current_attempt > 0 && state.reporting == Some(FailureReporting::Full)
        }) else {
            return;
        };
        state.stream.full_events.push(event);
    });
}

#[requires(!directives.is_empty())]
#[ensures(true)]
pub(super) fn record_attempt(reporting: FailureReporting, directives: &[RecoveryDirective]) {
    let id = HISTORY.with_borrow_mut(|state| {
        let Some(state) = state.as_mut() else {
            return 0;
        };
        state.next_attempt += 1;
        let id = state.next_attempt;
        state.stream.schedule.proposals.push(HistoryProposal {
            id,
            reporting,
            directives: directives.to_vec(),
            classification: None,
        });
        id
    });
    if id > 0 {
        record_attempt_at(id, reporting, directives);
    }
}

#[requires(!directives.is_empty())]
#[ensures(true)]
pub(super) fn record_attempt_at(
    id: usize,
    reporting: FailureReporting,
    directives: &[RecoveryDirective],
) {
    if id == 0 {
        return;
    }
    HISTORY.with_borrow_mut(|state| {
        let Some(state) = state.as_mut() else {
            return;
        };
        state.current_attempt = id;
        state.reporting = state
            .full_attempt_limit
            .is_none_or(|limit| id <= limit)
            .then_some(reporting);
    });
    record_event(HistoryEvent::Attempt {
        id,
        directives: directives.to_vec(),
    });
}

#[requires(!directives.is_empty())]
#[ensures(true)]
pub(super) fn record_catch_up_attempt(trigger: usize, id: usize, directives: &[RecoveryDirective]) {
    if trigger == 0 {
        assert_eq!(id, 0);
        return;
    }
    assert!(id > 0);
    HISTORY.with_borrow_mut(|state| {
        let Some(state) = state.as_mut() else {
            return;
        };
        let drains = &mut state.stream.schedule.drains;
        if drains.last().is_none_or(|drain| drain.trigger != trigger) {
            drains.push(HistoryDrain {
                trigger,
                drained: Vec::new(),
            });
        }
        drains
            .last_mut()
            .expect("the drain batch exists")
            .drained
            .push(id);
    });
    record_attempt_at(id, FailureReporting::Full, directives);
}

#[requires(trial_id > 0)]
#[ensures(true)]
pub(super) fn record_memo_trial(trial_id: usize, grade: SyntaxMemoGrade) {
    HISTORY.with_borrow_mut(|state| {
        let Some(state) = state.as_mut() else {
            return;
        };
        let Some(reporting) = state.reporting else {
            return;
        };
        assert_eq!(SyntaxMemoGrade::from_reporting(reporting), grade);
        if reporting != FailureReporting::Full {
            return;
        }
        assert!(state.current_attempt > 0);
        assert!(
            state
                .trial_aliases
                .insert(trial_id, state.current_attempt)
                .is_none(),
            "a physical trial ID has one full-history origin"
        );
    });
}

#[requires(trial_id > 0)]
#[ensures(true)]
pub(super) fn record_memo_finish(trial_id: usize) {
    HISTORY.with_borrow_mut(|state| {
        let Some(state) = state.as_mut() else {
            return;
        };
        if let Some(attempt) = state.trial_aliases.get(&trial_id) {
            state.stream.memo_finishes.push(*attempt);
        }
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn current_history_attempt() -> usize {
    HISTORY.with_borrow(|state| state.as_ref().map_or(0, |state| state.current_attempt))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn fresh_history_serial() -> usize {
    static NEXT_SERIAL: AtomicUsize = AtomicUsize::new(1);
    HISTORY.with_borrow(|state| {
        if state.is_some() {
            NEXT_SERIAL.fetch_add(1, Ordering::Relaxed)
        } else {
            0
        }
    })
}

#[requires(true)]
#[ensures(true)]
fn store_identity(
    serial: usize,
    rule: &'static str,
    start: TokenLocation,
    outcome: HistoryOutcome,
    sensitive: bool,
    recovery_index: usize,
) {
    if !history_enabled() {
        return;
    }
    let writer = HISTORY.with_borrow_mut(|state| {
        let state = state.as_mut().expect("a full history run is active");
        assert!(serial > 0);
        assert!(
            !state.writers.contains_key(&serial),
            "every memo insertion has a fresh serial"
        );
        let key = (state.current_attempt, rule, start, outcome);
        let occurrence = state.occurrences.get(&key).copied().unwrap_or(0) + 1;
        state.occurrences.insert(key, occurrence);
        let writer = HistoryWriter {
            attempt: state.current_attempt,
            rule,
            start,
            outcome,
            occurrence,
        };
        state.writers.insert(serial, writer.clone());
        writer
    });
    record_event(HistoryEvent::Store {
        attempt: writer.attempt,
        writer,
        sensitive,
        recovery_index: sensitive.then_some(recovery_index),
    });
}

#[requires(!rule_name.is_empty())]
#[ensures(true)]
pub(super) fn record_success_store(
    rule_name: &'static str,
    success: &SyntaxMemoSuccess<'_>,
    sensitive: bool,
    recovery_index: usize,
) {
    store_identity(
        success.history_serial,
        rule_name,
        success.start_location,
        HistoryOutcome::Success,
        sensitive,
        recovery_index,
    );
}

#[requires(!rule_name.is_empty())]
#[ensures(true)]
pub(super) fn record_failure_store(
    rule_name: &'static str,
    failure: &SyntaxMemoFailure<'_>,
    sensitive: bool,
    recovery_index: usize,
) {
    store_identity(
        failure.history_serial,
        rule_name,
        failure.start_location,
        HistoryOutcome::Failure,
        sensitive,
        recovery_index,
    );
}

#[requires(true)]
#[ensures(true)]
fn record_hit(
    serial: usize,
    rule: &'static str,
    start: TokenLocation,
    outcome: HistoryOutcome,
    sensitive: bool,
    recovery_index: usize,
) {
    if !history_enabled() {
        return;
    }
    let (attempt, writer) = HISTORY.with_borrow(|state| {
        let state = state.as_ref().expect("a full history run is active");
        let writer = state
            .writers
            .get(&serial)
            .expect("every full memo hit has a recorded insertion")
            .clone();
        (state.current_attempt, writer)
    });
    assert_eq!(
        (rule, start, outcome),
        (writer.rule, writer.start, writer.outcome)
    );
    record_event(HistoryEvent::Hit {
        attempt,
        outcome,
        rule,
        start,
        writer,
        sensitive,
        recovery_index: sensitive.then_some(recovery_index),
    });
}

#[requires(!rule_name.is_empty())]
#[ensures(true)]
pub(super) fn record_success_hit(
    rule_name: &'static str,
    start: TokenLocation,
    memo: &SyntaxMemoSuccess<'_>,
    sensitive: bool,
    recovery_index: usize,
) {
    record_hit(
        memo.history_serial,
        rule_name,
        start,
        HistoryOutcome::Success,
        sensitive,
        recovery_index,
    );
}

#[requires(!rule_name.is_empty())]
#[ensures(true)]
pub(super) fn record_failure_hit(
    rule_name: &'static str,
    start: TokenLocation,
    failure: &SyntaxMemoFailure<'_>,
    sensitive: bool,
    recovery_index: usize,
) {
    record_hit(
        failure.history_serial,
        rule_name,
        start,
        HistoryOutcome::Failure,
        sensitive,
        recovery_index,
    );
}

#[requires(true)]
#[ensures(true)]
fn record_error_snapshot(error: &SyntaxParseError<'_>) -> usize {
    let snapshot = ErrorSnapshot::new(error);
    HISTORY.with_borrow_mut(|state| {
        let state = state
            .as_mut()
            .expect("a history snapshot requires an active run");
        let mut hasher = FxHasher::default();
        snapshot.position.hash(&mut hasher);
        snapshot.span.hash(&mut hasher);
        snapshot.groups.len().hash(&mut hasher);
        snapshot.branches.len().hash(&mut hasher);
        let candidates = state.error_ids.entry(hasher.finish()).or_default();
        if let Some(id) = candidates
            .iter()
            .find(|id| state.stream.errors[**id] == snapshot)
        {
            return *id;
        }
        let id = state.stream.errors.len();
        state.stream.errors.push(snapshot);
        candidates.push(id);
        id
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn record_error(kind: &'static str, error: &SyntaxParseError<'_>) {
    if !history_enabled() {
        return;
    }
    let error = record_error_snapshot(error);
    record_event(HistoryEvent::Error {
        attempt: current_history_attempt(),
        kind,
        error,
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn record_state(kind: &'static str, state: &ParserState<'_>) {
    if !history_enabled() {
        return;
    }
    let state = DiagnosticStateSnapshot::new(state);
    record_event(HistoryEvent::State {
        attempt: current_history_attempt(),
        kind,
        state,
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn record_end(state: &ParserState<'_>, succeeded: bool) {
    let snapshot = history_enabled().then(|| DiagnosticStateSnapshot::new(state));
    HISTORY.with_borrow_mut(|history| {
        let Some(history) = history.as_mut() else {
            return;
        };
        if let Some(state) = snapshot {
            history.stream.full_ends.push(HistoryEnd {
                attempt: history.current_attempt,
                succeeded,
                state,
            });
        }
        history.reporting = None;
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn record_classification(classification: &RecoveryTrialClassification) {
    let classification = match classification {
        RecoveryTrialClassification::AcceptedSuccess {
            trial,
            fired_left_of_declared_failure,
        } => HistoryClassification::Success {
            effective_fail_token_indices: trial.effective_fail_token_indices.clone(),
            fired_left_of_declared_failure: *fired_left_of_declared_failure,
        },
        RecoveryTrialClassification::AcceptedProgress { trial } => {
            HistoryClassification::Progress {
                effective_fail_token_indices: trial.effective_fail_token_indices.clone(),
            }
        }
        RecoveryTrialClassification::Rejected { .. } => HistoryClassification::Rejected,
    };
    HISTORY.with_borrow_mut(|state| {
        let Some(state) = state.as_mut() else {
            return;
        };
        let proposal = state
            .stream
            .schedule
            .proposals
            .iter_mut()
            .find(|proposal| proposal.id == state.current_attempt)
            .expect("the current trial has a proposal");
        assert!(proposal.classification.replace(classification).is_none());
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn record_saved_success() {
    HISTORY.with_borrow_mut(|state| {
        let Some(state) = state.as_mut() else {
            return;
        };
        if state.stream.schedule.saved_success.is_none() {
            state.stream.schedule.saved_success = Some(state.current_attempt);
        }
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn record_chosen_current_success() {
    HISTORY.with_borrow_mut(|state| {
        let Some(state) = state.as_mut() else {
            return;
        };
        state.stream.schedule.chosen_success = Some(state.current_attempt);
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn record_chosen_saved_success() {
    HISTORY.with_borrow_mut(|state| {
        let Some(state) = state.as_mut() else {
            return;
        };
        state.stream.schedule.chosen_success = Some(
            state
                .stream
                .schedule
                .saved_success
                .expect("a saved success was recorded"),
        );
    });
}

#[requires(true)]
#[ensures(true)]
fn normalize_observation_ids(stream: &mut HistoryStream, aliases: &HashMap<usize, usize>) {
    #[requires(true)]
    #[ensures(true)]
    fn normalize(id: &mut SyntaxDiagnosticObservationId, aliases: &HashMap<usize, usize>) {
        if let SyntaxDiagnosticObservationId::Recovered { trial_id, .. } = id {
            let attempt = aliases
                .get(&trial_id.get())
                .expect("every recovered observation has a full-trial origin");
            *trial_id = NonZeroUsize::new(*attempt).expect("a history attempt is positive");
        }
    }
    #[requires(true)]
    #[ensures(true)]
    fn normalize_observation(
        observation: &mut ObservationSnapshot,
        aliases: &HashMap<usize, usize>,
    ) {
        match observation {
            ObservationSnapshot::Candidate(_) | ObservationSnapshot::Preserved(_) => {}
            ObservationSnapshot::Nested { id, .. } => normalize(id, aliases),
            ObservationSnapshot::Restricted { observations, .. } => {
                for observation in observations {
                    normalize_observation(observation, aliases);
                }
            }
        }
    }
    #[requires(true)]
    #[ensures(true)]
    fn normalize_state(state: &mut DiagnosticStateSnapshot, aliases: &HashMap<usize, usize>) {
        for id in &mut state.applied {
            normalize(id, aliases);
        }
        for id in &mut state.replayed {
            normalize(id, aliases);
        }
        state.replayed.sort_by_key(|id| match id {
            SyntaxDiagnosticObservationId::Strict { frame_id } => (0, 0, frame_id.get()),
            SyntaxDiagnosticObservationId::Recovered { trial_id, frame_id } => {
                (1, trial_id.get(), frame_id.get())
            }
        });
        for root in &mut state.roots {
            normalize_observation(root, aliases);
        }
        for frame in &mut state.frames {
            normalize(&mut frame.id, aliases);
            for observation in &mut frame.observations {
                normalize_observation(observation, aliases);
            }
            if let Some((id, _)) = &mut frame.finalized {
                normalize(id, aliases);
            }
        }
    }
    for event in &mut stream.full_events {
        match event {
            HistoryEvent::State { state, .. } => normalize_state(state, aliases),
            HistoryEvent::Attempt { .. }
            | HistoryEvent::Store { .. }
            | HistoryEvent::Hit { .. }
            | HistoryEvent::Error { .. } => {}
        }
    }
    for end in &mut stream.full_ends {
        normalize_state(&mut end.state, aliases);
    }
}

#[requires(true)]
#[ensures(true)]
fn record_recovery(
    source: &str,
    force_full: bool,
    full_attempt_limit: Option<usize>,
) -> HistoryStream {
    let scope = HistoryRunScope::new(force_full, full_attempt_limit);
    let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
    let attempt = crate::parse_syntax_entry_with_recovery_indexed(
        crate::SyntaxParseEntry::Text,
        &words,
        &jbotci_source::IndexedSource::borrowed(source),
        &ParseOptions::default().with_error_context_depth(8),
    );
    HISTORY.with_borrow_mut(|state| {
        state
            .as_mut()
            .expect("the history scope is active")
            .stream
            .schedule
            .final_result = Some(FinalResultSnapshot::new(&attempt));
    });
    drop(attempt);
    let aliases = HISTORY.with_borrow(|state| {
        state
            .as_ref()
            .expect("the history scope is active")
            .trial_aliases
            .clone()
    });
    let mut stream = scope.finish();
    normalize_observation_ids(&mut stream, &aliases);
    stream
}

#[requires(true)]
#[ensures(true)]
fn assert_history_hit(
    stream: &HistoryStream,
    attempt: usize,
    outcome: HistoryOutcome,
    rule: &'static str,
    start: usize,
    writer_attempt: usize,
) {
    let start = TokenLocation::eof(start);
    assert!(stream.full_events.iter().any(|event| matches!(
        event,
        HistoryEvent::Hit {
            attempt: actual_attempt,
            outcome: actual_outcome,
            rule: actual_rule,
            start: actual_start,
            writer: HistoryWriter {
                attempt: actual_writer,
                occurrence: 1,
                ..
            },
            ..
        } if *actual_attempt == attempt
            && *actual_outcome == outcome
            && *actual_rule == rule
            && *actual_start == start
            && *actual_writer == writer_attempt
    )));
}

#[requires(true)]
#[ensures(true)]
fn assert_writer_mutation_fails(
    actual: &HistoryStream,
    expected: &HistoryStream,
    attempt: usize,
    outcome: HistoryOutcome,
    rule: &'static str,
    start: usize,
) {
    let start = TokenLocation::eof(start);
    let mut mutated = actual.clone();
    let hit = mutated
        .full_events
        .iter_mut()
        .find(|event| {
            matches!(
                event,
                HistoryEvent::Hit {
                    attempt: actual_attempt,
                    outcome: actual_outcome,
                    rule: actual_rule,
                    start: actual_start,
                    ..
                } if *actual_attempt == attempt
                    && *actual_outcome == outcome
                    && *actual_rule == rule
                    && *actual_start == start
            )
        })
        .expect("the selected memo hit exists");
    let HistoryEvent::Hit { writer, .. } = hit else {
        unreachable!()
    };
    writer.attempt += 1;
    assert!(mutated.compare(expected).is_err());
}

#[cfg(not(feature = "expensive_contracts"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn full_history_matches_the_forced_full_reference_schedule() {
    let expected = record_recovery(HISTORY_INPUT, true, Some(REFERENCE_FULL_ATTEMPTS));
    let actual = record_recovery(HISTORY_INPUT, false, None);

    assert_eq!(expected.schedule.proposals.len(), 20);
    assert_eq!(actual.schedule.proposals.len(), 20);
    for (actual, expected) in actual
        .schedule
        .proposals
        .iter()
        .zip(&expected.schedule.proposals)
    {
        assert_eq!(actual.id, expected.id);
        assert_eq!(actual.directives, expected.directives);
        assert_eq!(actual.directives.len(), 1);
        assert_eq!(actual.classification, expected.classification);
        assert!(actual.classification.is_some());
        assert_eq!(expected.reporting, FailureReporting::Full);
    }
    assert_eq!(
        actual.schedule.drains,
        [
            HistoryDrain {
                trigger: 6,
                drained: vec![1, 2, 3, 4, 5],
            },
            HistoryDrain {
                trigger: 14,
                drained: vec![9, 10, 11, 12, 13],
            },
        ]
    );
    assert!(expected.schedule.drains.is_empty());
    assert_eq!(actual.full_attempts(), (1..=15).collect::<Vec<_>>());
    assert_eq!(expected.full_attempts(), (1..=15).collect::<Vec<_>>());
    assert_eq!(actual.schedule.saved_success, Some(17));
    assert_eq!(actual.schedule.chosen_success, Some(17));
    assert_eq!(expected.schedule.saved_success, Some(17));
    assert_eq!(expected.schedule.chosen_success, Some(17));
    assert_eq!(
        actual.schedule.proposals[12].directives[0].kind,
        RecoveryDirectiveKind::BoundaryResync
    );
    assert_eq!(
        actual.schedule.proposals[16].directives[0].instance.rule,
        "modal_tense"
    );
    assert_eq!(actual.schedule.proposals[16].directives[0].resume_field, 3);
    let drained = actual
        .schedule
        .drains
        .iter()
        .flat_map(|drain| drain.drained.iter().copied())
        .collect::<HashSet<_>>();
    let full = actual.full_attempts().into_iter().collect::<HashSet<_>>();
    let discarded = actual
        .schedule
        .proposals
        .iter()
        .filter(|proposal| {
            proposal.reporting == FailureReporting::Recognition
                && !drained.contains(&proposal.id)
                && !full.contains(&proposal.id)
        })
        .map(|proposal| proposal.id)
        .collect::<Vec<_>>();
    assert_eq!(discarded, (16..=20).collect::<Vec<_>>());
    assert_eq!(actual.schedule.final_result, expected.schedule.final_result);
    assert!(actual.rendering_trailer.is_empty());
    assert!(expected.rendering_trailer.is_empty());
    actual.compare(&expected).expect("the full histories match");
    assert_eq!(actual.full_events.len(), 14_852);
    assert_eq!(actual.errors.len(), 3_857);

    assert_history_hit(&actual, 6, HistoryOutcome::Failure, "free_modifier", 4, 1);
    assert_history_hit(&actual, 2, HistoryOutcome::Success, "term_guard", 0, 1);
    assert_history_hit(
        &actual,
        14,
        HistoryOutcome::Success,
        "fragment_statement",
        0,
        9,
    );

    assert_writer_mutation_fails(
        &actual,
        &expected,
        6,
        HistoryOutcome::Failure,
        "free_modifier",
        4,
    );
    assert_writer_mutation_fails(
        &actual,
        &expected,
        2,
        HistoryOutcome::Success,
        "term_guard",
        0,
    );
    assert_writer_mutation_fails(
        &actual,
        &expected,
        14,
        HistoryOutcome::Success,
        "fragment_statement",
        0,
    );

    let mut dropped = actual.clone();
    dropped.full_events.pop();
    assert_eq!(
        dropped.compare(&expected).unwrap_err(),
        "full event lengths differ: expected 14852, got 14851"
    );

    let mut changed_directive = actual.clone();
    let wrong = actual.schedule.proposals[5].directives[0].clone();
    let Some(HistoryEvent::Attempt { directives, .. }) = changed_directive.full_events.first_mut()
    else {
        panic!("the first full event opens a parser block");
    };
    assert_eq!(directives[0].instance.rule, "ek_connective");
    assert_eq!(wrong.instance.rule, "sumti_afterthought");
    directives[0] = wrong;
    let error = changed_directive.compare(&expected).unwrap_err();
    assert!(error.contains("sumti_afterthought"));
    assert!(error.contains("ek_connective"));
}
