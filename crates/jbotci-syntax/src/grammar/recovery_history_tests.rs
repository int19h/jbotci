#![cfg_attr(feature = "expensive_contracts", allow(dead_code))]

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

use super::diagnostic_payload::ExpectedTokenGroup;
use super::parser_core::{LabelError, MaybeRef, RichPattern, RichReason};
use super::*;
use crate::{SyntaxConstructContext, SyntaxError, SyntaxWarning};
use rustc_hash::FxHasher;
use std::borrow::Cow;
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
    reason: RichReason<'static, Token, String>,
    groups: Vec<ExpectedTokenGroup>,
    paths: Vec<Vec<SyntaxConstructContext>>,
    hint: Option<SyntaxConstructContext>,
    active_contexts: Vec<SyntaxContextFrame>,
    active_rules: Vec<SyntaxRuleFrame>,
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
            reason: match &error.reason {
                RichReason::ExpectedFound { expected, found } => RichReason::ExpectedFound {
                    expected: expected
                        .iter()
                        .map(|pattern| match pattern {
                            RichPattern::Label(label) => {
                                RichPattern::Label(Cow::Owned(label.to_string()))
                            }
                            RichPattern::EndOfInput => RichPattern::EndOfInput,
                        })
                        .collect(),
                    found: found.as_ref().map(|token| MaybeRef::Val((**token).clone())),
                },
                RichReason::Custom(message) => RichReason::Custom(message.to_string()),
            },
            groups: error.expected_groups.to_vec(),
            paths: error.context_paths.to_vec(),
            hint: error.preferred_context_hint.clone(),
            active_contexts: error.active_contexts.inner_to_outer().cloned().collect(),
            active_rules: error.active_rule_frames_inner_to_outer().cloned().collect(),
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

#[invariant(::Applied => true)]
#[invariant(::AlreadyApplied => true)]
#[invariant(::RestrictedSkipped => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum HistoryReplayOutcome {
    Applied,
    AlreadyApplied,
    RestrictedSkipped,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct HistoryRestrictedRegion {
    index: usize,
    start: TokenLocation,
}

#[invariant(::Attempt { .. } => true)]
#[invariant(::Replay { .. } => true)]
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
    Replay {
        attempt: usize,
        source: SyntaxDiagnosticObservationId,
        outcome: HistoryReplayOutcome,
        region: Option<HistoryRestrictedRegion>,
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
    errors: Vec<ErrorSnapshot>,
    memo_finishes: Vec<usize>,
    schedule: HistorySchedule,
}

impl HistoryStream {
    #[requires(true)]
    #[ensures(true)]
    fn discarded_attempts(&self) -> Vec<usize> {
        let drained = self
            .schedule
            .drains
            .iter()
            .flat_map(|drain| drain.drained.iter().copied())
            .collect::<HashSet<_>>();
        let full = self.full_attempts().into_iter().collect::<HashSet<_>>();
        self.schedule
            .proposals
            .iter()
            .filter(|proposal| {
                proposal.reporting == FailureReporting::Recognition
                    && !drained.contains(&proposal.id)
                    && !full.contains(&proposal.id)
            })
            .map(|proposal| proposal.id)
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn validate_schedule(&self, reference: bool) -> Result<(), String> {
        let role = if reference { "reference" } else { "normal" };
        if !reference {
            let discarded = self.discarded_attempts();
            if discarded != (16..=20).collect::<Vec<_>>() {
                return Err(format!(
                    "normal discarded tail differs: expected 16 through 20, got {discarded:?}"
                ));
            }
        }
        if self.schedule.proposals.len() != 20 {
            return Err(format!(
                "{role} schedule has {} proposals instead of 20",
                self.schedule.proposals.len()
            ));
        }
        for (index, proposal) in self.schedule.proposals.iter().enumerate() {
            let id = index + 1;
            if proposal.id != id {
                return Err(format!(
                    "{role} proposal at index {index} has ordinal {} instead of {id}",
                    proposal.id
                ));
            }
            let expected_reporting = if reference {
                FailureReporting::Full
            } else {
                FailureReporting::Recognition
            };
            if proposal.reporting != expected_reporting {
                return Err(format!(
                    "{role} proposal {id} has grade {:?} instead of {expected_reporting:?}",
                    proposal.reporting
                ));
            }
            if proposal.directives.len() != 1 {
                return Err(format!(
                    "{role} proposal {id} has {} directives instead of 1",
                    proposal.directives.len()
                ));
            }
            let Some(classification) = &proposal.classification else {
                return Err(format!("{role} proposal {id} has no classification"));
            };
            let classification_matches = match id {
                6..=8 | 14..=15 => matches!(classification, HistoryClassification::Progress { .. }),
                17 => matches!(classification, HistoryClassification::Success { .. }),
                _ => matches!(classification, HistoryClassification::Rejected),
            };
            if !classification_matches {
                return Err(format!(
                    "{role} proposal {id} has wrong classification {classification:?}"
                ));
            }
        }
        if self.schedule.proposals[12].directives[0].kind != RecoveryDirectiveKind::BoundaryResync {
            return Err(format!("{role} proposal 13 is not a boundary repair"));
        }
        let seventeenth = &self.schedule.proposals[16].directives[0];
        if seventeenth.instance.rule != "modal_tense"
            || seventeenth.resume_target != (ResumeTarget::Field { step: 3 })
        {
            return Err(format!(
                "{role} proposal 17 is not modal_tense field 3: {seventeenth:?}"
            ));
        }
        let expected_drains = if reference {
            Vec::new()
        } else {
            vec![
                HistoryDrain {
                    trigger: 6,
                    drained: vec![1, 2, 3, 4, 5],
                },
                HistoryDrain {
                    trigger: 14,
                    drained: vec![9, 10, 11, 12, 13],
                },
            ]
        };
        if self.schedule.drains != expected_drains {
            return Err(format!(
                "{role} drains differ: expected {expected_drains:?}, got {:?}",
                self.schedule.drains
            ));
        }
        let full_attempts = self.full_attempts();
        if full_attempts != (1..=15).collect::<Vec<_>>() {
            return Err(format!(
                "{role} full attempts differ: expected 1 through 15, got {full_attempts:?}"
            ));
        }
        if self.schedule.saved_success != Some(17) || self.schedule.chosen_success != Some(17) {
            return Err(format!(
                "{role} saved or chosen success differs: saved {:?}, chosen {:?}",
                self.schedule.saved_success, self.schedule.chosen_success
            ));
        }
        if self.schedule.final_result.is_none() {
            return Err(format!("{role} schedule has no typed final result"));
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(true)]
    fn compare(&self, expected: &Self) -> Result<(), String> {
        self.validate_schedule(false)?;
        expected.validate_schedule(true)?;
        for (actual, expected) in self
            .schedule
            .proposals
            .iter()
            .zip(&expected.schedule.proposals)
        {
            if actual.directives != expected.directives {
                return Err(format!("proposal {} directive chains differ", actual.id));
            }
            if actual.classification != expected.classification {
                return Err(format!(
                    "proposal {} classification or firing positions differ",
                    actual.id
                ));
            }
        }
        if self.schedule.final_result != expected.schedule.final_result {
            return Err("typed final results differ".to_owned());
        }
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
        let mut occurrences: HashMap<(usize, &'static str, TokenLocation, HistoryOutcome), usize> =
            HashMap::default();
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
                    let occurrence_key =
                        (writer.attempt, writer.rule, writer.start, writer.outcome);
                    let occurrence = occurrences.get(&occurrence_key).copied().unwrap_or(0) + 1;
                    if writer.occurrence != occurrence {
                        return Err(format!(
                            "store occurrence differs: expected {occurrence}, got {event:?}"
                        ));
                    }
                    occurrences.insert(occurrence_key, occurrence);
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
                HistoryEvent::Replay { .. }
                | HistoryEvent::Error { .. }
                | HistoryEvent::State { .. } => {}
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
        assert_eq!(
            SyntaxMemoGrade::from_reporting(reporting),
            grade,
            "memo grade does not match history scope"
        );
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
pub(super) fn record_replay_decision(source: SyntaxDiagnosticObservationId, applied: bool) {
    if !history_enabled() {
        return;
    }
    record_event(HistoryEvent::Replay {
        attempt: current_history_attempt(),
        source,
        outcome: if applied {
            HistoryReplayOutcome::Applied
        } else {
            HistoryReplayOutcome::AlreadyApplied
        },
        region: None,
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn record_restricted_skip(
    source: SyntaxDiagnosticObservationId,
    index: usize,
    start: TokenLocation,
) {
    if !history_enabled() {
        return;
    }
    record_event(HistoryEvent::Replay {
        attempt: current_history_attempt(),
        source,
        outcome: HistoryReplayOutcome::RestrictedSkipped,
        region: Some(HistoryRestrictedRegion { index, start }),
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
            HistoryEvent::Replay { source, .. } => normalize(source, aliases),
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
    record_recovery_with_options(
        source,
        &ParseOptions::default().with_error_context_depth(8),
        force_full,
        full_attempt_limit,
    )
}

#[requires(true)]
#[ensures(true)]
fn record_recovery_with_options(
    source: &str,
    options: &ParseOptions,
    force_full: bool,
    full_attempt_limit: Option<usize>,
) -> HistoryStream {
    let scope = HistoryRunScope::new(force_full, full_attempt_limit);
    let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
    let attempt = crate::parse_syntax_entry_with_recovery_indexed(
        crate::SyntaxParseEntry::Text,
        &words,
        &jbotci_source::IndexedSource::borrowed(source),
        options,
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

#[requires(true)]
#[ensures(true)]
fn expect_compare_failure(
    actual: &HistoryStream,
    expected: &HistoryStream,
    control: &str,
) -> String {
    actual.compare(expected).expect_err(control)
}

#[requires(true)]
#[ensures(true)]
fn duplicate_replay_fails(
    actual: &HistoryStream,
    expected: &HistoryStream,
    outcome: HistoryReplayOutcome,
) -> String {
    let mut mutated = actual.clone();
    let index = mutated
        .full_events
        .iter()
        .position(|event| {
            matches!(event, HistoryEvent::Replay { outcome: actual, .. } if *actual == outcome)
        })
        .expect("the replay decision exists");
    let event = mutated.full_events[index].clone();
    mutated.full_events.insert(index + 1, event);
    expect_compare_failure(&mutated, expected, "an extra replay decision must fail")
}

#[requires(true)]
#[ensures(true)]
fn remove_error_event_fails(
    actual: &HistoryStream,
    expected: &HistoryStream,
    kind: &'static str,
) -> String {
    let mut mutated = actual.clone();
    let index = mutated
        .full_events
        .iter()
        .position(
            |event| matches!(event, HistoryEvent::Error { kind: actual, .. } if *actual == kind),
        )
        .unwrap_or_else(|| panic!("error event {kind} exists"));
    mutated.full_events.remove(index);
    expect_compare_failure(&mutated, expected, "a missing error event must fail")
}

#[requires(true)]
#[ensures(true)]
fn first_recovered_id_mut(stream: &mut HistoryStream) -> Option<&mut NonZeroUsize> {
    for event in &mut stream.full_events {
        let HistoryEvent::State { state, .. } = event else {
            continue;
        };
        for frame in &mut state.frames {
            if let SyntaxDiagnosticObservationId::Recovered { trial_id, .. } = &mut frame.id {
                return Some(trial_id);
            }
        }
    }
    None
}

#[test]
#[requires(true)]
#[ensures(true)]
fn error_snapshot_keeps_typed_reason_and_ordered_contents() {
    let mut sumti = SyntaxParseError::expected(
        Span::from(0..2),
        vec![new!(crate::SyntaxExpectedToken::Named("lo".to_owned()))],
    )
    .at_site(FailureSite::new(
        TokenLocation::eof(0),
        TokenLocation::eof(0),
    ));
    <SyntaxParseError<'static> as LabelError<'static, &'static str>>::label_with(
        &mut sumti, "sumti",
    );
    let mut selbri = sumti.clone();
    <SyntaxParseError<'static> as LabelError<'static, &'static str>>::label_with(
        &mut selbri,
        "selbri",
    );
    assert_eq!(sumti.expected_groups, selbri.expected_groups);
    assert_ne!(sumti.reason, selbri.reason);
    assert_ne!(ErrorSnapshot::new(&sumti), ErrorSnapshot::new(&selbri));
}

#[test]
#[should_panic(expected = "every recovered observation has a full-trial origin")]
#[requires(true)]
#[ensures(true)]
fn normalization_rejects_an_unknown_trial_origin() {
    let mut stream = record_recovery(HISTORY_INPUT, false, None);
    let trial_id = first_recovered_id_mut(&mut stream).expect("a recovered frame ID exists");
    *trial_id = NonZeroUsize::new(usize::MAX).expect("the ID is positive");
    normalize_observation_ids(&mut stream, &HashMap::new());
}

#[test]
#[should_panic(expected = "memo grade does not match history scope")]
#[requires(true)]
#[ensures(true)]
fn memo_trial_rejects_a_wrong_grade() {
    let stream = record_recovery(HISTORY_INPUT, false, None);
    let directives = stream.schedule.proposals[0].directives.clone();
    let _scope = HistoryRunScope::new(false, None);
    record_attempt(FailureReporting::Recognition, &directives);
    record_memo_trial(1, SyntaxMemoGrade::Full);
}

#[test]
#[should_panic(expected = "every memo insertion has a fresh serial")]
#[requires(true)]
#[ensures(true)]
fn memo_store_rejects_a_reused_serial() {
    let stream = record_recovery(HISTORY_INPUT, false, None);
    let directives = stream.schedule.proposals[0].directives.clone();
    let _scope = HistoryRunScope::new(false, None);
    record_attempt(FailureReporting::Full, &directives);
    store_identity(
        1,
        "serial_control",
        TokenLocation::eof(0),
        HistoryOutcome::Success,
        false,
        0,
    );
    store_identity(
        1,
        "serial_control",
        TokenLocation::eof(0),
        HistoryOutcome::Success,
        false,
        0,
    );
}

#[cfg(not(feature = "expensive_contracts"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn full_history_matches_the_forced_full_reference_schedule() {
    let expected = record_recovery(HISTORY_INPUT, true, Some(REFERENCE_FULL_ATTEMPTS));
    let actual = record_recovery(HISTORY_INPUT, false, None);

    actual.compare(&expected).expect("the full histories match");
    // da'o, fu'e, and fu'o are leading indicator terminals, so this input records six more events.
    // Leading CMEVLA attempts add fourteen terminal events across the recovery schedule.
    assert_eq!(actual.full_events.len(), 19_938);
    assert!(!actual.errors.is_empty());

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
        "full event lengths differ: expected 19938, got 19937"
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

#[invariant(::Candidates => true)]
#[invariant(::Undo => true)]
#[invariant(::Buckets => true)]
#[invariant(::Roots => true)]
#[invariant(::Frames => true)]
#[invariant(::Applied => true)]
#[invariant(::Replayed => true)]
#[derive(Debug, Clone, Copy)]
enum StateListControl {
    Candidates,
    Undo,
    Buckets,
    Roots,
    Frames,
    Applied,
    Replayed,
}

#[requires(true)]
#[ensures(true)]
fn remove_state_event_fails(
    actual: &HistoryStream,
    expected: &HistoryStream,
    kind: &'static str,
) -> String {
    let mut mutated = actual.clone();
    let index = mutated
        .full_events
        .iter()
        .position(
            |event| matches!(event, HistoryEvent::State { kind: actual, .. } if *actual == kind),
        )
        .unwrap_or_else(|| panic!("state event {kind} exists"));
    mutated.full_events.remove(index);
    expect_compare_failure(&mutated, expected, "a missing state event must fail")
}

#[requires(true)]
#[ensures(true)]
fn remove_from_state_list(state: &mut DiagnosticStateSnapshot, control: StateListControl) -> bool {
    match control {
        StateListControl::Candidates => state.candidates.pop().is_some(),
        StateListControl::Undo => state.undo.pop().is_some(),
        StateListControl::Buckets => state.buckets.pop().is_some(),
        StateListControl::Roots => state.roots.pop().is_some(),
        StateListControl::Frames => state.frames.pop().is_some(),
        StateListControl::Applied => state.applied.pop().is_some(),
        StateListControl::Replayed => state.replayed.pop().is_some(),
    }
}

#[requires(true)]
#[ensures(true)]
fn mutate_state_list_fails(
    actual: &HistoryStream,
    expected: &HistoryStream,
    kind: &'static str,
    control: StateListControl,
) -> String {
    let mut mutated = actual.clone();
    let mut found = false;
    for event in &mut mutated.full_events {
        let HistoryEvent::State {
            kind: actual,
            state,
            ..
        } = event
        else {
            continue;
        };
        if *actual == kind && remove_from_state_list(state, control) {
            found = true;
            break;
        }
    }
    if !found {
        for event in &mut mutated.full_events {
            let HistoryEvent::State { state, .. } = event else {
                continue;
            };
            if remove_from_state_list(state, control) {
                found = true;
                break;
            }
        }
    }
    if !found && matches!(control, StateListControl::Roots) {
        for event in &mut mutated.full_events {
            let HistoryEvent::State { state, .. } = event else {
                continue;
            };
            let observation = state
                .frames
                .iter()
                .flat_map(|frame| frame.observations.iter())
                .cloned()
                .next();
            if let Some(observation) = observation {
                state.roots.push(observation);
                found = true;
                break;
            }
        }
    }
    assert!(found, "a state has a nonempty {control:?} list");
    expect_compare_failure(&mutated, expected, "a changed state list must fail")
}

#[requires(true)]
#[ensures(true)]
fn change_candidate_to_preserved(observations: &mut [ObservationSnapshot]) -> bool {
    for observation in observations {
        match observation {
            ObservationSnapshot::Candidate(error) => {
                *observation = ObservationSnapshot::Preserved(*error);
                return true;
            }
            ObservationSnapshot::Restricted { observations, .. } => {
                if change_candidate_to_preserved(observations) {
                    return true;
                }
            }
            ObservationSnapshot::Nested { .. } | ObservationSnapshot::Preserved(_) => {}
        }
    }
    false
}

#[requires(true)]
#[ensures(true)]
fn mutate_observation_kind_fails(actual: &HistoryStream, expected: &HistoryStream) -> String {
    let mut mutated = actual.clone();
    let mut found = false;
    for event in &mut mutated.full_events {
        let HistoryEvent::State { state, .. } = event else {
            continue;
        };
        if change_candidate_to_preserved(&mut state.roots) {
            found = true;
            break;
        }
        for frame in &mut state.frames {
            if change_candidate_to_preserved(&mut frame.observations) {
                found = true;
                break;
            }
        }
        if found {
            break;
        }
    }
    assert!(found, "a Candidate observation exists");
    expect_compare_failure(&mutated, expected, "a changed observation kind must fail")
}

#[cfg(not(feature = "expensive_contracts"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn every_design_rule_has_a_failing_control() {
    let expected = record_recovery(HISTORY_INPUT, true, Some(REFERENCE_FULL_ATTEMPTS));
    let actual = record_recovery(HISTORY_INPUT, false, None);
    actual.compare(&expected).expect("the streams match");

    for outcome in [
        HistoryReplayOutcome::AlreadyApplied,
        HistoryReplayOutcome::RestrictedSkipped,
    ] {
        let error = duplicate_replay_fails(&actual, &expected, outcome);
        assert!(error.contains("full event"), "{error}");
    }

    let mut wrong_grade = actual.clone();
    wrong_grade.schedule.proposals[6].reporting = FailureReporting::Full;
    assert_eq!(
        wrong_grade.compare(&expected).unwrap_err(),
        "normal proposal 7 has grade Full instead of Recognition"
    );

    let mut wrong_reference = expected.clone();
    wrong_reference.schedule.proposals[6].reporting = FailureReporting::Recognition;
    assert_eq!(
        actual.compare(&wrong_reference).unwrap_err(),
        "reference proposal 7 has grade Recognition instead of Full"
    );

    let mut missing_directive = actual.clone();
    missing_directive.schedule.proposals[0].directives.clear();
    assert_eq!(
        missing_directive.compare(&expected).unwrap_err(),
        "normal proposal 1 has 0 directives instead of 1"
    );

    let mut wrong_reference_drains = expected.clone();
    wrong_reference_drains.schedule.drains = actual.schedule.drains.clone();
    assert!(
        actual
            .compare(&wrong_reference_drains)
            .unwrap_err()
            .contains("reference drains differ")
    );

    let mut wrong_tail = actual.clone();
    wrong_tail.schedule.proposals[19].reporting = FailureReporting::Full;
    assert!(
        wrong_tail
            .compare(&expected)
            .unwrap_err()
            .contains("normal discarded tail differs")
    );

    let mut wrong_actual = actual.clone();
    let mut wrong_expected = expected.clone();
    for stream in [&mut wrong_actual, &mut wrong_expected] {
        stream.schedule.proposals.swap(0, 6);
    }
    assert!(
        wrong_actual
            .compare(&wrong_expected)
            .unwrap_err()
            .contains("proposal at index 0 has ordinal 7 instead of 1")
    );

    let mut wrong_actual = actual.clone();
    let mut wrong_expected = expected.clone();
    for stream in [&mut wrong_actual, &mut wrong_expected] {
        stream.schedule.proposals[0].classification =
            stream.schedule.proposals[6].classification.clone();
    }
    assert!(
        wrong_actual
            .compare(&wrong_expected)
            .unwrap_err()
            .contains("normal proposal 1 has wrong classification")
    );

    let mut wrong_drains = actual.clone();
    wrong_drains.schedule.drains[0].drained.swap(0, 1);
    assert!(
        wrong_drains
            .compare(&expected)
            .unwrap_err()
            .contains("normal drains differ")
    );

    let mut wrong_success = actual.clone();
    wrong_success.schedule.saved_success = Some(16);
    wrong_success.schedule.chosen_success = Some(16);
    assert!(
        wrong_success
            .compare(&expected)
            .unwrap_err()
            .contains("saved or chosen success differs")
    );

    let mut wrong_boundary = actual.clone();
    wrong_boundary.schedule.proposals[12].directives[0] =
        wrong_boundary.schedule.proposals[0].directives[0].clone();
    assert_eq!(
        wrong_boundary.compare(&expected).unwrap_err(),
        "normal proposal 13 is not a boundary repair"
    );

    let mut wrong_field = actual.clone();
    let directive = &mut wrong_field.schedule.proposals[16].directives[0];
    *directive = directive
        .clone()
        .with_data(data! { resume_target: ResumeTarget::Field { step: 4 } });
    assert!(
        wrong_field
            .compare(&expected)
            .unwrap_err()
            .contains("normal proposal 17 is not modal_tense field 3")
    );

    let mut wrong_directives = actual.clone();
    let directive = &mut wrong_directives.schedule.proposals[1].directives[0];
    let natural_stop_enabled = !directive.natural_stop_enabled;
    *directive = directive.clone().with_data(data! {
        natural_stop_enabled: natural_stop_enabled
    });
    assert!(
        wrong_directives
            .compare(&expected)
            .unwrap_err()
            .contains("proposal 2 directive chains differ")
    );

    let mut wrong_firing = actual.clone();
    let Some(HistoryClassification::Progress {
        effective_fail_token_indices,
    }) = &mut wrong_firing.schedule.proposals[5].classification
    else {
        panic!("proposal 6 makes progress");
    };
    effective_fail_token_indices[0] = TokenLocation::eof(99);
    assert!(
        wrong_firing
            .compare(&expected)
            .unwrap_err()
            .contains("proposal 6 classification or firing positions differ")
    );

    let mut wrong_result = actual.clone();
    wrong_result
        .schedule
        .final_result
        .as_mut()
        .expect("the result exists")
        .errors
        .pop();
    assert_eq!(
        wrong_result.compare(&expected).unwrap_err(),
        "typed final results differ"
    );

    let mut extra_full = expected.clone();
    extra_full.full_events.push(HistoryEvent::Attempt {
        id: 16,
        directives: expected.schedule.proposals[15].directives.clone(),
    });
    assert!(
        actual
            .compare(&extra_full)
            .unwrap_err()
            .contains("reference full attempts differ")
    );

    let mut dropped_end = actual.clone();
    dropped_end.full_ends.pop();
    assert!(
        dropped_end
            .compare(&expected)
            .unwrap_err()
            .contains("full parser ends differ")
    );

    let mut wrong_end_status = actual.clone();
    wrong_end_status.full_ends[0].succeeded = !wrong_end_status.full_ends[0].succeeded;
    assert!(
        wrong_end_status
            .compare(&expected)
            .unwrap_err()
            .contains("full parser ends differ")
    );

    let mut dropped_finish = actual.clone();
    dropped_finish.memo_finishes.pop();
    assert!(
        dropped_finish
            .compare(&expected)
            .unwrap_err()
            .contains("memo finishes differ")
    );

    let mut wrong_occurrence_actual = actual.clone();
    let mut wrong_occurrence_expected = expected.clone();
    for stream in [&mut wrong_occurrence_actual, &mut wrong_occurrence_expected] {
        let store = stream
            .full_events
            .iter_mut()
            .find(|event| matches!(event, HistoryEvent::Store { .. }))
            .expect("a Store event exists");
        let HistoryEvent::Store { writer, .. } = store else {
            unreachable!()
        };
        writer.occurrence += 1;
    }
    assert!(
        wrong_occurrence_actual
            .compare(&wrong_occurrence_expected)
            .unwrap_err()
            .contains("store occurrence differs")
    );

    let mut wrong_sensitive_actual = actual.clone();
    let mut wrong_sensitive_expected = expected.clone();
    for stream in [&mut wrong_sensitive_actual, &mut wrong_sensitive_expected] {
        let hit = stream
            .full_events
            .iter_mut()
            .find(|event| {
                matches!(
                    event,
                    HistoryEvent::Hit {
                        sensitive: true,
                        ..
                    }
                )
            })
            .expect("a sensitive Hit event exists");
        let HistoryEvent::Hit { recovery_index, .. } = hit else {
            unreachable!()
        };
        *recovery_index = recovery_index.map(|index| index + 1);
    }
    assert!(
        wrong_sensitive_actual
            .compare(&wrong_sensitive_expected)
            .unwrap_err()
            .contains("hit writer differs from the latest store")
    );

    let mut wrong_stack = actual.clone();
    let error_id = wrong_stack
        .full_events
        .iter()
        .find_map(|event| match event {
            HistoryEvent::Error {
                kind: "capture_rule_stack",
                error,
                ..
            } => Some(*error),
            _ => None,
        })
        .expect("a rule-stack capture exists");
    assert!(!wrong_stack.errors[error_id].active_rules.is_empty());
    wrong_stack.errors[error_id].active_rules.pop();
    assert!(
        wrong_stack
            .compare(&expected)
            .unwrap_err()
            .contains("error snapshot")
    );

    for kind in [
        "label_with",
        "in_context",
        "with_active_contexts",
        "with_rule_stack_moved",
        "select_parser_error",
        "record_candidate",
    ] {
        let error = remove_error_event_fails(&actual, &expected, kind);
        assert!(error.contains("full event"), "{kind}: {error}");
    }

    for kind in [
        "diagnostic_checkpoint",
        "restore_diagnostics",
        "restore_diagnostics_preserving_location",
        "replay_already_applied",
        "replay_diagnostic_observations",
    ] {
        let error = remove_state_event_fails(&actual, &expected, kind);
        assert!(error.contains("full event"), "{kind}: {error}");
    }

    for (kind, control) in [
        ("record_candidate", StateListControl::Candidates),
        ("restore_diagnostics", StateListControl::Undo),
        ("restore_diagnostics", StateListControl::Buckets),
        ("replay_diagnostic_observations", StateListControl::Roots),
        ("replay_diagnostic_observations", StateListControl::Frames),
        ("replay_diagnostic_observations", StateListControl::Applied),
        ("replay_diagnostic_observations", StateListControl::Replayed),
    ] {
        let error = mutate_state_list_fails(&actual, &expected, kind, control);
        assert!(error.contains("full event"), "{control:?}: {error}");
    }

    assert!(mutate_observation_kind_fails(&actual, &expected).contains("full event"));

    let mut wrong_hint = actual.clone();
    wrong_hint.errors[0].hint = Some(SyntaxConstructContext::new(
        "wrong hint".to_owned(),
        usize::MAX - 1,
        usize::MAX,
    ));
    assert!(
        wrong_hint
            .compare(&expected)
            .unwrap_err()
            .contains("error snapshot")
    );

    let mut wrong_span = actual.clone();
    wrong_span.errors[0].span = Span::from(usize::MAX - 1..usize::MAX);
    assert!(
        wrong_span
            .compare(&expected)
            .unwrap_err()
            .contains("error snapshot")
    );
}

/// The directive chains that recovery tried for the error with this number, counted from one. The
/// order is fixed, for comparison of two schedules.
#[requires(error_number > 0)]
#[ensures(ret.is_sorted())]
fn sorted_chains(stream: &HistoryStream, error_number: usize) -> Vec<String> {
    let mut chains = stream
        .schedule
        .proposals
        .iter()
        .filter(|proposal| proposal.directives.len() == error_number)
        .map(|proposal| {
            let sites = proposal
                .directives
                .iter()
                .map(|directive| (directive.site(), directive.natural_stop_enabled))
                .collect::<Vec<_>>();
            format!("{sites:?}")
        })
        .collect::<Vec<_>>();
    chains.sort();
    chains
}

#[requires(true)]
#[ensures(true)]
fn assert_each_chain_runs_once(source: &str, stream: &HistoryStream) {
    let result = stream.schedule.final_result.as_ref();
    let errors = result.expect("a recovered result").errors.len();
    for error_number in 1..=errors {
        for pair in sorted_chains(stream, error_number).windows(2) {
            assert_ne!(pair[0], pair[1], "{source:?} runs a chain twice");
        }
    }
}

// Each of these texts has two errors or more, and recovery tries every final candidate for the
// last one. Before #928, the last pass ran some rejected exact trials again. Builds with expensive
// contracts also run the trials that the reachability filter leaves out.
#[cfg(not(feature = "expensive_contracts"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn a_rejected_exact_trial_runs_once() {
    // No attempt has the ordinal zero, so the history holds the schedule without parser events.
    const SCHEDULE_ONLY: Option<usize> = Some(0);
    let default = || ParseOptions::default().with_error_context_depth(8);
    for source in [
        "a game",
        "so go figure",
        "kansa djica is nice",
        "te'o te'a vei ka'o pi'i pai",
    ] {
        let stream = record_recovery_with_options(source, &default(), false, SCHEDULE_ONLY);
        assert_each_chain_runs_once(source, &stream);
        let result = stream.schedule.final_result.as_ref();
        let errors = result.expect("a recovered result").errors.len();
        assert!(errors > 1, "{source:?}");

        // A complete diagnostic history for each trial gives the same schedule and the same result.
        let full = record_recovery_with_options(source, &default(), true, SCHEDULE_ONLY);
        for error_number in 1..=errors {
            assert_eq!(
                sorted_chains(&full, error_number),
                sorted_chains(&stream, error_number),
                "{source:?}"
            );
        }
        assert_eq!(full.schedule.final_result.as_ref(), result, "{source:?}");

        // A trace turns the reachability filter off. The sites that the filter leaves out for the
        // last error run in the last pass, so both schedules hold the same chains for that error.
        let traced = default().with_trace_options(crate::TraceOptions::enabled(
            crate::TraceLevel::Top,
            None,
            TracePhase::Syntax,
            100_000,
        ));
        let traced = record_recovery_with_options(source, &traced, false, SCHEDULE_ONLY);
        assert_each_chain_runs_once(source, &traced);
        assert_eq!(
            sorted_chains(&traced, errors),
            sorted_chains(&stream, errors),
            "{source:?}"
        );
        let traced = traced.schedule.final_result.expect("a recovered result");
        assert!(
            result.is_some_and(|result| result.tree == traced.tree),
            "{source:?}"
        );

        for policy in [
            crate::SyntaxRecoveryErrorPolicy::default().with_per_statement_limit(1),
            crate::SyntaxRecoveryErrorPolicy::default().with_per_statement_limit(2),
            crate::SyntaxRecoveryErrorPolicy::default().with_global_hard_cap(2),
        ] {
            let capped = ParseOptions {
                recovery_error_policy: policy,
                ..default()
            };
            let capped = record_recovery_with_options(source, &capped, false, SCHEDULE_ONLY);
            assert_each_chain_runs_once(source, &capped);
        }
    }
}

// This text has one error, and no trial makes progress. The last pass needs a repaired error, so
// it does not start, and the text still collapses (CAMXES fixture 3409).
#[test]
#[requires(true)]
#[ensures(true)]
fn a_text_without_a_repaired_error_has_no_last_pass() {
    let source = "ganai la linuks cu pilno la xybylyty poi cfila gi la linuks cu fliba";
    let stream = record_recovery(source, false, None);

    assert_each_chain_runs_once(source, &stream);
    let proposals = &stream.schedule.proposals;
    assert!(!proposals.is_empty());
    // A longer chain needs a repaired error.
    assert!(
        proposals
            .iter()
            .all(|proposal| proposal.directives.len() == 1)
    );
    // Builds with expensive contracts also run the trials that the reachability filter leaves
    // out. These trials only verify the filter, so the history holds no classification for them.
    assert!(proposals.iter().all(|proposal| {
        match &proposal.classification {
            Some(classification) => *classification == HistoryClassification::Rejected,
            None => cfg!(feature = "expensive_contracts"),
        }
    }));
    let result = stream.schedule.final_result.expect("a recovered result");
    assert_eq!(result.errors.len(), 1);
}

// The first candidates of `broda nai` contain a trial that succeeds only at the declared position.
// Recovery holds this success while the other trials run. It must not ask the final selector for
// more candidates, because one of them also succeeds and keeps less of the text. The first phase
// also has trials that fail, so the list is not empty (review of #927).
#[cfg(not(feature = "expensive_contracts"))]
#[test]
#[requires(true)]
#[ensures(true)]
fn a_held_success_wins_before_the_final_candidates() {
    let stream = record_recovery("broda nai", false, None);
    let schedule = &stream.schedule;

    let held = schedule.saved_success.expect("a held success");
    assert_eq!(schedule.chosen_success, Some(held));
    assert!(
        schedule.proposals[..held - 1]
            .iter()
            .any(|proposal| proposal.classification == Some(HistoryClassification::Rejected))
    );
    assert!(schedule.proposals[held - 1].directives[0].natural_stop_enabled);
    let last = schedule.proposals.last().expect("a trial");
    assert!(
        last.directives[0].natural_stop_enabled,
        "the exact trials of the final candidates did not start"
    );
}

/// The directives of the repair that recovery chose for `source`.
#[requires(!source.is_empty())]
#[ensures(!ret.is_empty())]
fn chosen_directives(source: &str) -> Vec<RecoveryDirective> {
    let schedule = record_recovery(source, false, None).schedule;
    let chosen = schedule.chosen_success.expect("recovery chose a repair");
    schedule.proposals[chosen - 1].directives.clone()
}

// Recovery repairs `le nu ma ku` with a return from the rule that misses its predicate. Here, the
// return is the repair of the first error, and the second `ku` is a later error. An active
// directive blocks all later ones, so the return must be complete when its rule ends.
#[test]
#[requires(true)]
#[ensures(true)]
fn a_later_error_can_follow_a_return() {
    let source = "le nu ma ku ku";
    let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
    let tokens = crate::syntax_tokens(&words).expect("prepared tokens");
    let parser_tokens = tokens::spanned_tokens(&tokens);

    let [first] = &chosen_directives("le nu ma ku")[..] else {
        panic!("the text has one error");
    };
    assert_eq!(first.resume_target, ResumeTarget::Return);
    let first = first.clone().with_data(data! {
        resume_token_index: TokenLocation::at_index(3, tokens.len()),
    });
    let [second] = &chosen_directives("le nu broda ku ku")[..] else {
        panic!("the text has one error");
    };
    assert_eq!(second.fail_token_index, TokenLocation::at_index(4, 5));
    let second = second.clone().with_data(data! { error_index: 1 });

    let mut session =
        generated::generated_model::GeneratedRecoveryParseSession::new_with_continuation_time_limit(
            crate::SyntaxParseEntry::Text,
            None,
        );
    let attempt = generated::generated_model::parse_recovered_text_attempt_with_session(
        &tokens,
        &parser_tokens,
        Some(&jbotci_source::IndexedSource::borrowed(source)),
        &ParseOptions::default(),
        &[first, second],
        &mut session,
    )
    .into_data();
    assert_eq!(attempt.unconsumed_directives, 0);
    assert!(attempt.result.is_ok());
}
