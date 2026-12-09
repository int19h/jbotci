//! A scoped stage observer for cancellation tests.
//!
//! The observer records which stage a checkpoint belongs to, which flag
//! it polled, and whether it saw cancellation. It can cancel a real
//! [`CancellationSource`] at the first productive work event of a
//! selected stage, or immediately after that stage's first clear
//! checkpoint. It never returns [`Interrupted`](crate::Interrupted),
//! never adds a poll, and lives on a thread-local stack while its
//! handle is alive.

#[cfg(feature = "cancellation_test_hook")]
use std::cell::RefCell;
#[cfg(feature = "cancellation_test_hook")]
use std::rc::Rc;
#[cfg(feature = "cancellation_test_hook")]
use std::sync::Arc;
#[cfg(feature = "cancellation_test_hook")]
use std::sync::atomic::{AtomicBool, Ordering};

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};

#[cfg(feature = "cancellation_test_hook")]
use crate::CancellationSource;
use crate::CancellationToken;

/// A named semantic stage, such as one builder or rendering pass.
#[invariant(!name.is_empty(), "a stage name is never empty")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CancellationStage {
    pub name: &'static str,
}

impl CancellationStage {
    #[requires(!name.is_empty())]
    #[ensures(ret.name == name)]
    pub fn new(name: &'static str) -> Self {
        Self::from_data(data!(CancellationStage { name: name }))
    }
}

/// Why a checkpoint was recorded.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CheckpointPurpose {
    Entry,
    Work,
    Exit,
}

/// One recorded checkpoint: its innermost stage, the full stage stack
/// at the time, purpose, the flag it polled (identified by the flag
/// allocation), and whether it saw cancellation. Work checkpoints
/// always poll a real flag in their innermost stage; entry and exit
/// checkpoints never report a cancellation sighting.
#[invariant(*purpose != CheckpointPurpose::Work || (*flag != 0 && stack.last().is_some_and(|top| *top == *stage)), "a work checkpoint polls a flag in its innermost stage")]
#[invariant(*purpose == CheckpointPurpose::Work || !*saw_cancelled, "entry and exit checkpoints never report a sighting")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StageEvent {
    pub stage: CancellationStage,
    pub stack: Vec<CancellationStage>,
    pub purpose: CheckpointPurpose,
    pub flag: usize,
    pub saw_cancelled: bool,
}

#[cfg(feature = "cancellation_test_hook")]
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TriggerKind {
    AtFirstWork,
    AfterFirstClear,
}

#[cfg(feature = "cancellation_test_hook")]
#[invariant(*id > 0, "stage entries carry positive unique ids within their observer")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct StageEntry {
    id: u64,
    stage: CancellationStage,
}

#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(ret.len() == stages.len())]
fn stage_stack(stages: &[StageEntry]) -> Vec<CancellationStage> {
    stages.iter().map(|entry| entry.stage).collect()
}

#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(true)]
fn contains_stage(stages: &[StageEntry], stage: CancellationStage) -> bool {
    stages.iter().any(|entry| entry.stage == stage)
}

#[cfg(feature = "cancellation_test_hook")]
#[invariant(trigger_flag.is_some() == trigger_stage.is_some() && trigger_stage.is_some() == trigger_kind.is_some(), "the trigger flag, stage, and kind are armed together")]
#[invariant(!fired || trigger_kind.is_some(), "a fired trigger stays armed")]
#[invariant(
    *next_stage_id > 0
        && stages.windows(2).all(|pair| pair[0].id < pair[1].id)
        && stages.last().is_none_or(|top| top.id < *next_stage_id),
    "live stage entries stay strictly ordered by unique creation id below next_stage_id"
)]
#[derive(Debug, Clone)]
struct ObserverState {
    stages: Vec<StageEntry>,
    next_stage_id: u64,
    events: Vec<StageEvent>,
    trigger_flag: Option<Arc<AtomicBool>>,
    trigger_stage: Option<CancellationStage>,
    trigger_kind: Option<TriggerKind>,
    fired: bool,
}

#[cfg(feature = "cancellation_test_hook")]
thread_local! {
    static OBSERVERS: RefCell<Vec<Rc<RefCell<ObserverState>>>> =
        const { RefCell::new(Vec::new()) };
}

#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(true)]
fn active_observer() -> Option<Rc<RefCell<ObserverState>>> {
    OBSERVERS.with(|stack| stack.borrow().last().cloned())
}

#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(true)]
fn mutate_state(state: &Rc<RefCell<ObserverState>>, change: impl FnOnce(&mut ObserverStateData)) {
    // Move the data out instead of cloning it: checkpoints arrive per
    // flag load, and cloning the event list on every load makes
    // recording quadratic in the number of checkpoints.
    let mut data = {
        let mut guard = state.borrow_mut();
        let placeholder = ObserverState::from_data(ObserverStateData {
            stages: Vec::new(),
            next_stage_id: 1,
            events: Vec::new(),
            trigger_flag: None,
            trigger_stage: None,
            trigger_kind: None,
            fired: false,
        });
        std::mem::replace(&mut *guard, placeholder).into_data()
    };
    change(&mut data);
    *state.borrow_mut() = ObserverState::from_data(data);
}

#[cfg(feature = "cancellation_test_hook")]
#[invariant(true)]
#[derive(Debug)]
struct ObserverGuard {
    state: Rc<RefCell<ObserverState>>,
}

#[cfg(feature = "cancellation_test_hook")]
impl Drop for ObserverGuard {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let _ = OBSERVERS.try_with(|stack| {
            if let Ok(mut stack) = stack.try_borrow_mut()
                && let Some(index) = stack
                    .iter()
                    .rposition(|entry| Rc::ptr_eq(entry, &self.state))
            {
                stack.remove(index);
            }
        });
    }
}

/// A running stage observer for one test. Dropping it restores the
/// observer that was installed before it, if any, including when the
/// scope exits by error or panic unwind.
#[cfg(feature = "cancellation_test_hook")]
#[invariant(
    Rc::ptr_eq(state, &guard.state),
    "an observer owns the cleanup guard for its own state"
)]
#[derive(Debug)]
pub struct StageObserver {
    state: Rc<RefCell<ObserverState>>,
    guard: ObserverGuard,
}

#[cfg(feature = "cancellation_test_hook")]
impl StageObserver {
    #[requires(true)]
    #[ensures(!ret.trigger_fired() && ret.events().is_empty())]
    pub fn begin() -> Self {
        let state = Rc::new(RefCell::new(new!(ObserverState {
            stages: Vec::new(),
            next_stage_id: 1,
            events: Vec::new(),
            trigger_flag: None,
            trigger_stage: None,
            trigger_kind: None,
            fired: false,
        })));
        OBSERVERS.with(|stack| {
            stack.borrow_mut().push(Rc::clone(&state));
        });
        let guard = ObserverGuard {
            state: Rc::clone(&state),
        };
        new!(StageObserver {
            state: state,
            guard: guard,
        })
    }

    /// Cancel `source` at the first work checkpoint of `source`'s flag
    /// inside `stage`'s productive scope. Re-arming resets the fired state.
    #[requires(true)]
    #[ensures(!self.trigger_fired())]
    pub fn arm_at_first_work(&self, source: &CancellationSource, stage: CancellationStage) {
        mutate_state(&self.state, |data| {
            data.trigger_flag = Some(Arc::clone(&source.flag));
            data.trigger_stage = Some(stage);
            data.trigger_kind = Some(TriggerKind::AtFirstWork);
            data.fired = false;
        });
    }

    /// Cancel `source` immediately after the first clear work checkpoint
    /// of `source`'s flag inside `stage`'s productive scope. Re-arming
    /// resets the fired state.
    #[requires(true)]
    #[ensures(!self.trigger_fired())]
    pub fn arm_after_first_clear(&self, source: &CancellationSource, stage: CancellationStage) {
        mutate_state(&self.state, |data| {
            data.trigger_flag = Some(Arc::clone(&source.flag));
            data.trigger_stage = Some(stage);
            data.trigger_kind = Some(TriggerKind::AfterFirstClear);
            data.fired = false;
        });
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn trigger_fired(&self) -> bool {
        self.state.borrow().fired
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn events(&self) -> Vec<StageEvent> {
        self.state.borrow().events.clone()
    }

    /// Some work checkpoint ran while `stage` was innermost.
    #[requires(true)]
    #[ensures(true)]
    pub fn stage_reached(&self, stage: CancellationStage) -> bool {
        self.state
            .borrow()
            .events
            .iter()
            .any(|event| event.stage == stage && event.purpose == CheckpointPurpose::Work)
    }

    /// A work checkpoint inside `stage`'s productive scope polled
    /// `token`'s flag and saw it set. The scope may delegate to a
    /// nested stage, so the checkpoint's innermost stage may differ;
    /// a sequential guard is dropped before the next stage starts,
    /// so a downstream stage's checkpoint is never in this scope.
    #[requires(true)]
    #[ensures(true)]
    pub fn work_saw(&self, stage: CancellationStage, token: &CancellationToken) -> bool {
        let flag = Arc::as_ptr(&token.flag) as usize;
        self.state.borrow().events.iter().any(|event| {
            event.stack.contains(&stage)
                && event.purpose == CheckpointPurpose::Work
                && event.flag == flag
                && event.saw_cancelled
        })
    }
}

#[cfg(feature = "cancellation_test_hook")]
impl StageObserver {
    /// End this observer early and restore the one it replaced, if any.
    /// Dropping the observer performs the same cleanup automatically,
    /// including during panic unwind.
    #[requires(true)]
    #[ensures(true)]
    pub fn end(self) {}
}

#[cfg(feature = "cancellation_test_hook")]
#[invariant(*entry_id > 0, "each entered stage registration has a positive entry id")]
#[derive(Debug)]
struct StageRegistration {
    state: Rc<RefCell<ObserverState>>,
    entry_id: u64,
    stage: CancellationStage,
}

/// Guard for one entered stage registration.
///
/// Dropping the guard removes that exact `(observer, entry_id, stage)`
/// registration from its position in the observer that entered it — even
/// when guards drop out of order or while a different observer is active —
/// and records the `Exit` event on that origin observer.
// Reason for removing from position instead of rejecting out-of-order drops:
// callers may bind, move, or drop `StageGuard` values in non-lexical order,
// and `Drop` also executes during panic unwind where panicking on order
// mismatch would double-panic (aborting the process) or force unwind drops to
// diverge from normal drops. Removing by `(state, entry_id)` matches
// `ObserverGuard`, keeps `ObserverState::stages` equal to the live stage
// guards in creation order (`stages.contains` and `stages.last()` remain
// exact), and never panics on any exit path.
#[invariant(true)]
#[derive(Debug)]
pub struct StageGuard {
    #[cfg(feature = "cancellation_test_hook")]
    registration: Option<StageRegistration>,
}

/// Enter `stage` until the returned guard drops.
#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(ret.registration.as_ref().is_none_or(|reg| {
    reg.stage == stage
        && reg.state.borrow().stages.last().is_some_and(|top| {
            top.id == reg.entry_id && top.stage == stage
        })
}))]
pub fn enter_stage(stage: CancellationStage) -> StageGuard {
    let registration = active_observer().map(|state| {
        let mut assigned_id = 0;
        mutate_state(&state, |data| {
            let entry_id = data.next_stage_id;
            data.next_stage_id = data
                .next_stage_id
                .checked_add(1)
                .expect("stage entry id counter overflow");
            assigned_id = entry_id;
            data.stages.push(new!(StageEntry {
                id: entry_id,
                stage: stage,
            }));
            data.events.push(new!(StageEvent {
                stage: stage,
                stack: stage_stack(&data.stages),
                purpose: CheckpointPurpose::Entry,
                flag: 0,
                saw_cancelled: false,
            }));
        });
        new!(StageRegistration {
            state: state,
            entry_id: assigned_id,
            stage: stage,
        })
    });
    StageGuard { registration }
}

/// Enter `stage` until the returned guard drops. Without the test
/// feature this is a no-op and records nothing.
#[cfg(not(feature = "cancellation_test_hook"))]
#[requires(true)]
#[ensures(true)]
pub fn enter_stage(stage: CancellationStage) -> StageGuard {
    let _ = stage;
    StageGuard {}
}

#[cfg(feature = "cancellation_test_hook")]
impl Drop for StageGuard {
    #[requires(self.registration.as_ref().is_none_or(|reg| {
        reg.state
            .borrow()
            .stages
            .iter()
            .any(|live| live.id == reg.entry_id && live.stage == reg.stage)
    }))]
    #[ensures(
        old(self
            .registration
            .as_ref()
            .map(|reg| reg.state.borrow().stages.len()))
            == self
                .registration
                .as_ref()
                .map(|reg| reg.state.borrow().stages.len() + 1)
    )]
    #[ensures(self.registration.as_ref().is_none_or(|reg| {
        let state = reg.state.borrow();
        !state.stages.iter().any(|live| live.id == reg.entry_id)
            && state.events.last().is_some_and(|event| {
                event.purpose == CheckpointPurpose::Exit
                    && event.stage == reg.stage
                    && event.stack.len() == state.stages.len()
            })
    }))]
    fn drop(&mut self) {
        if let Some(reg) = &self.registration {
            mutate_state(&reg.state, |data| {
                if let Some(index) = data.stages.iter().rposition(|live| live.id == reg.entry_id) {
                    let removed = data.stages.remove(index);
                    debug_assert_eq!(removed.stage, reg.stage);
                    data.events.push(new!(StageEvent {
                        stage: removed.stage,
                        stack: stage_stack(&data.stages),
                        purpose: CheckpointPurpose::Exit,
                        flag: 0,
                        saw_cancelled: false,
                    }));
                }
            });
        }
    }
}

#[cfg(not(feature = "cancellation_test_hook"))]
impl Drop for StageGuard {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {}
}

/// Record an entry or exit checkpoint for `token` in the current
/// stage. Work checkpoints are recorded by the flag load itself, so
/// this function refuses the `Work` purpose and never loads the flag.
#[cfg(feature = "cancellation_test_hook")]
#[requires(purpose != CheckpointPurpose::Work)]
#[ensures(true)]
pub fn note_checkpoint(purpose: CheckpointPurpose, token: &CancellationToken) {
    if let Some(state) = active_observer() {
        mutate_state(&state, |data| {
            if let Some(entry) = data.stages.last().copied() {
                data.events.push(new!(StageEvent {
                    stage: entry.stage,
                    stack: stage_stack(&data.stages),
                    purpose: purpose,
                    flag: Arc::as_ptr(&token.flag) as usize,
                    saw_cancelled: false,
                }));
            }
        });
    }
}

/// Record an entry or exit checkpoint. Without the test feature this
/// is a no-op and records nothing.
#[cfg(not(feature = "cancellation_test_hook"))]
#[requires(purpose != CheckpointPurpose::Work)]
#[ensures(true)]
pub fn note_checkpoint(purpose: CheckpointPurpose, token: &CancellationToken) {
    let _ = (purpose, token);
}

/// Record an entry or exit boundary poll. Boundary loads never fire a
/// work trigger and never record work.
#[cfg(feature = "cancellation_test_hook")]
#[requires(purpose == CheckpointPurpose::Entry || purpose == CheckpointPurpose::Exit)]
#[ensures(true)]
pub(crate) fn record_boundary(purpose: CheckpointPurpose, token: &CancellationToken) {
    if let Some(state) = active_observer() {
        mutate_state(&state, |data| {
            if let Some(entry) = data.stages.last().copied() {
                data.events.push(new!(StageEvent {
                    stage: entry.stage,
                    stack: stage_stack(&data.stages),
                    purpose: purpose,
                    flag: Arc::as_ptr(&token.flag) as usize,
                    saw_cancelled: false,
                }));
            }
        });
    }
}

/// Fire the at-first-work trigger when the armed stage's productive
/// scope surrounds the poll and the poll loads the armed flag. A
/// stage's productive work may delegate to a nested stage (the
/// decomposition behind `jvozba.plan` segments through morphology),
/// so the armed stage need not be innermost; product code drops a
/// sequential guard before the next stage starts, so a downstream
/// stage's poll is never inside an earlier stage's scope. Called by
/// the flag load before it reads the flag, so a triggered
/// cancellation is seen by that same load when it polls the same
/// flag. A poll of any other flag (an internal `never()` sub-check,
/// say) is not the armed stage's productive checkpoint and never
/// fires the trigger.
#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(true)]
pub(crate) fn on_work(token: &CancellationToken) {
    if let Some(state) = active_observer() {
        let armed = {
            let state = state.borrow();
            state.trigger_kind == Some(TriggerKind::AtFirstWork)
                && !state.fired
                && state
                    .trigger_stage
                    .is_some_and(|stage| contains_stage(&state.stages, stage))
                && state
                    .trigger_flag
                    .as_ref()
                    .is_some_and(|flag| Arc::as_ptr(flag) == Arc::as_ptr(&token.flag))
        };
        if armed {
            mutate_state(&state, |data| {
                data.fired = true;
                if let Some(flag) = &data.trigger_flag {
                    flag.store(true, Ordering::Release);
                }
            });
        }
    }
}

/// Record one work checkpoint for `token` and fire the
/// after-first-clear trigger when this load was clear, inside the armed
/// stage's productive scope (`stages.contains`), and loaded the armed
/// flag.
#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(true)]
pub(crate) fn record_work(token: &CancellationToken, saw_cancelled: bool) {
    if let Some(state) = active_observer() {
        let mut fire = false;
        mutate_state(&state, |data| {
            if let Some(entry) = data.stages.last().copied() {
                data.events.push(new!(StageEvent {
                    stage: entry.stage,
                    stack: stage_stack(&data.stages),
                    purpose: CheckpointPurpose::Work,
                    flag: Arc::as_ptr(&token.flag) as usize,
                    saw_cancelled: saw_cancelled,
                }));
                fire = data.trigger_kind == Some(TriggerKind::AfterFirstClear)
                    && !data.fired
                    && data
                        .trigger_stage
                        .is_some_and(|armed| contains_stage(&data.stages, armed))
                    && data
                        .trigger_flag
                        .as_ref()
                        .is_some_and(|flag| Arc::as_ptr(flag) == Arc::as_ptr(&token.flag))
                    && !saw_cancelled;
                if fire {
                    data.fired = true;
                }
            }
        });
        if fire {
            let flag = state.borrow().trigger_flag.clone();
            if let Some(flag) = flag {
                flag.store(true, Ordering::Release);
            }
        }
    }
}

#[cfg(all(test, feature = "cancellation_test_hook"))]
mod tests {
    use super::*;
    use crate::{CancellationSource, CancellationToken, Interrupted};

    #[requires(true)]
    #[ensures(true)]
    fn work_until_cancelled(token: &CancellationToken, polls: usize) -> Result<usize, Interrupted> {
        let mut done = 0;
        while done < polls {
            token.check()?;
            done += 1;
        }
        Ok(done)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_scopes_restore_the_outer_stage() {
        let observer = StageObserver::begin();
        let source = CancellationSource::new();
        let token = source.token();
        {
            let _outer = enter_stage(CancellationStage::new("outer"));
            let _ = token.is_cancelled();
            {
                let _inner = enter_stage(CancellationStage::new("inner"));
                let _ = token.is_cancelled();
            }
            let _ = token.is_cancelled();
        }
        let stages: Vec<CancellationStage> = observer
            .events()
            .into_iter()
            .filter(|event| event.purpose == CheckpointPurpose::Work)
            .map(|event| event.stage)
            .collect();
        assert_eq!(
            stages,
            vec![
                CancellationStage::new("outer"),
                CancellationStage::new("inner"),
                CancellationStage::new("outer"),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn scope_restores_on_panic_and_error() {
        let observer = StageObserver::begin();
        let source = CancellationSource::new();
        let token = source.token();
        let _outer = enter_stage(CancellationStage::new("outer"));
        let panicked = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _inner = enter_stage(CancellationStage::new("inner"));
            panic!("scope exit by panic");
        }));
        assert!(panicked.is_err());
        source.cancel();
        let stopped: Result<usize, Interrupted> = (|| {
            let _inner = enter_stage(CancellationStage::new("inner"));
            work_until_cancelled(&token, 3)
        })();
        assert!(matches!(stopped, Err(Interrupted)));
        let _ = token.is_cancelled();
        let stages: Vec<CancellationStage> = observer
            .events()
            .into_iter()
            .filter(|event| event.purpose == CheckpointPurpose::Work)
            .map(|event| event.stage)
            .collect();
        assert_eq!(stages.last(), Some(&CancellationStage::new("outer")));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn boundary_loads_never_fire_a_work_trigger() {
        let observer = StageObserver::begin();
        let source = CancellationSource::new();
        let token = source.token();
        observer.arm_at_first_work(&source, CancellationStage::new("work"));
        {
            let _stage = enter_stage(CancellationStage::new("work"));
            assert!(!token.is_cancelled_entry());
            let stopped = work_until_cancelled(&token, 4);
            assert!(matches!(stopped, Err(Interrupted)));
        }
        assert!(observer.trigger_fired());
        assert!(observer.work_saw(CancellationStage::new("work"), &token));
        let events = observer.events();
        let boundary: Vec<&StageEvent> = events
            .iter()
            .filter(|event| event.purpose != CheckpointPurpose::Work)
            .collect();
        assert!(
            boundary
                .iter()
                .all(|event| event.purpose != CheckpointPurpose::Work && !event.saw_cancelled)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_never_token_that_replaces_the_real_one_is_detected() {
        let observer = StageObserver::begin();
        let source = CancellationSource::new();
        let root = source.token();
        observer.arm_at_first_work(&source, CancellationStage::new("work"));
        let done = {
            let _stage = enter_stage(CancellationStage::new("work"));
            work_until_cancelled(&CancellationToken::never(), 4)
                .expect("the substituted token never stops the work")
        };
        assert_eq!(done, 4);
        assert!(
            !observer.trigger_fired(),
            "a poll of a different flag is not the armed stage's checkpoint, so it cannot fire the trigger"
        );
        assert!(!source.is_cancelled());
        assert!(
            !observer.work_saw(CancellationStage::new("work"), &root),
            "no work checkpoint saw the root flag, so a product test on this evidence must fail"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_swallowed_interrupted_is_visible_in_the_trace() {
        let observer = StageObserver::begin();
        let source = CancellationSource::new();
        let root = source.token();
        observer.arm_after_first_clear(&source, CancellationStage::new("work"));
        let finished = {
            let _stage = enter_stage(CancellationStage::new("work"));
            // The first attempt stops; the worker swallows it and retries
            // with a token that can never be cancelled.
            let first = work_until_cancelled(&root, 8);
            assert!(matches!(first, Err(Interrupted)));
            work_until_cancelled(&CancellationToken::never(), 2)
                .expect("the retry with a fresh token finishes")
        };
        assert_eq!(
            finished, 2,
            "the operation reported success after swallowing"
        );
        assert!(observer.trigger_fired());
        assert!(
            observer.work_saw(CancellationStage::new("work"), &root),
            "the trace still shows the root flag stopping the first attempt"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn installed_observer_count() -> usize {
        OBSERVERS.with(|stack| stack.borrow().len())
    }

    #[requires(true)]
    #[ensures(true)]
    fn work_event_count(observer: &StageObserver) -> usize {
        observer
            .events()
            .into_iter()
            .filter(|event| event.purpose == CheckpointPurpose::Work)
            .count()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn observers_are_isolated_between_scopes() {
        let first = StageObserver::begin();
        let source = CancellationSource::new();
        let token = source.token();
        {
            let _stage = enter_stage(CancellationStage::new("work"));
            let _ = token.is_cancelled();
        }
        assert_eq!(work_event_count(&first), 1);
        {
            let second = StageObserver::begin();
            assert!(second.events().is_empty(), "a new observer starts empty");
            assert!(!second.trigger_fired());
        }
        {
            let _stage = enter_stage(CancellationStage::new("work"));
            let _ = token.is_cancelled();
        }
        assert_eq!(
            work_event_count(&first),
            2,
            "dropping the inner observer restores the outer one"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn normal_drop_of_nested_and_outer_observers_restores_the_stack() {
        assert_eq!(installed_observer_count(), 0);
        let source = CancellationSource::new();
        let token = source.token();
        let outer_state = {
            let outer = StageObserver::begin();
            assert_eq!(installed_observer_count(), 1);
            let outer_state = Rc::clone(&outer.as_data().state);
            {
                let _stage = enter_stage(CancellationStage::new("outer"));
                let _ = token.is_cancelled();
            }
            let inner_state = {
                let inner = StageObserver::begin();
                assert_eq!(installed_observer_count(), 2);
                let inner_state = Rc::clone(&inner.as_data().state);
                {
                    let _stage = enter_stage(CancellationStage::new("inner"));
                    let _ = token.is_cancelled();
                }
                assert_eq!(work_event_count(&inner), 1);
                inner_state
            };
            assert_eq!(
                installed_observer_count(),
                1,
                "dropping the nested observer must leave the outer observer installed"
            );
            {
                let _stage = enter_stage(CancellationStage::new("outer"));
                let _ = token.is_cancelled();
            }
            assert_eq!(work_event_count(&outer), 2);
            assert_eq!(
                inner_state
                    .borrow()
                    .events
                    .iter()
                    .filter(|event| event.purpose == CheckpointPurpose::Work)
                    .count(),
                1,
                "a dropped nested observer must receive no later events"
            );
            outer_state
        };
        assert_eq!(
            installed_observer_count(),
            0,
            "dropping the outer observer must clear the thread-local stack"
        );
        {
            let _stage = enter_stage(CancellationStage::new("after"));
            let _ = token.is_cancelled();
        }
        assert_eq!(
            outer_state
                .borrow()
                .events
                .iter()
                .filter(|event| event.purpose == CheckpointPurpose::Work)
                .count(),
            2,
            "a dropped outer observer must receive no later events"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn panic_unwind_of_nested_and_outer_observers_restores_the_stack() {
        assert_eq!(installed_observer_count(), 0);
        let source = CancellationSource::new();
        let token = source.token();
        {
            let outer = StageObserver::begin();
            assert_eq!(installed_observer_count(), 1);
            {
                let _stage = enter_stage(CancellationStage::new("outer"));
                let _ = token.is_cancelled();
            }
            let mut inner_state = None;
            let nested_panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let inner = StageObserver::begin();
                assert_eq!(installed_observer_count(), 2);
                inner_state = Some(Rc::clone(&inner.as_data().state));
                let _stage = enter_stage(CancellationStage::new("inner"));
                let _ = token.is_cancelled();
                panic!("nested observer panic");
            }));
            assert!(nested_panic.is_err());
            assert_eq!(
                installed_observer_count(),
                1,
                "panicking out of a nested observer must restore the outer observer"
            );
            {
                let _stage = enter_stage(CancellationStage::new("outer"));
                let _ = token.is_cancelled();
            }
            assert_eq!(work_event_count(&outer), 2);
            assert_eq!(
                inner_state
                    .expect("inner state captured")
                    .borrow()
                    .events
                    .iter()
                    .filter(|event| event.purpose == CheckpointPurpose::Work)
                    .count(),
                1,
                "unwound nested observer must receive no later events"
            );
        }
        assert_eq!(installed_observer_count(), 0);

        let mut outer_state = None;
        let outer_panic = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let outer = StageObserver::begin();
            assert_eq!(installed_observer_count(), 1);
            outer_state = Some(Rc::clone(&outer.as_data().state));
            let _stage = enter_stage(CancellationStage::new("outer"));
            let _ = token.is_cancelled();
            panic!("outer observer panic");
        }));
        assert!(outer_panic.is_err());
        assert_eq!(
            installed_observer_count(),
            0,
            "panicking out of the outer observer must clear the thread-local stack"
        );
        {
            let _stage = enter_stage(CancellationStage::new("after"));
            let _ = token.is_cancelled();
        }
        assert_eq!(
            outer_state
                .expect("outer state captured")
                .borrow()
                .events
                .iter()
                .filter(|event| event.purpose == CheckpointPurpose::Work)
                .count(),
            1,
            "unwound outer observer must receive no later events"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn postconditions_and_boundary_checks_record_no_work_checkpoints() {
        let observer = StageObserver::begin();
        let _stage = enter_stage(CancellationStage::new("work"));
        let _ = CancellationToken::default();
        let _ = CancellationToken::never();
        let _ = CancellationToken::counting();
        let _ = CancellationToken::trip_after_checks(1);
        let _ = CancellationToken::trip_after_checks(2);
        let source = CancellationSource::new();
        let token = source.token();
        assert!(token.check_entry().is_ok());
        assert!(token.check_exit().is_ok());
        assert_eq!(
            work_event_count(&observer),
            0,
            "token constructors, postconditions, and boundary checks must not record Work"
        );
        assert!(token.check().is_ok());
        assert_eq!(
            work_event_count(&observer),
            1,
            "check() must record only its one productive load, not its postcondition"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rearming_resets_the_fired_state() {
        let observer = StageObserver::begin();
        let source = CancellationSource::new();
        let token = source.token();
        observer.arm_at_first_work(&source, CancellationStage::new("work"));
        {
            let _stage = enter_stage(CancellationStage::new("work"));
            let _ = token.is_cancelled();
        }
        assert!(observer.trigger_fired());
        observer.arm_after_first_clear(&source, CancellationStage::new("work"));
        assert!(
            !observer.trigger_fired(),
            "re-arming must reset the fired state"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_trigger_cancels_the_real_source_at_first_work() {
        let observer = StageObserver::begin();
        let source = CancellationSource::new();
        let root = source.token();
        observer.arm_at_first_work(&source, CancellationStage::new("work"));
        let stopped = {
            let _stage = enter_stage(CancellationStage::new("work"));
            work_until_cancelled(&root, 8)
        };
        assert!(matches!(stopped, Err(Interrupted)));
        assert!(observer.trigger_fired());
        assert!(observer.work_saw(CancellationStage::new("work"), &root));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn out_of_order_stage_guard_drop_removes_its_own_entry() {
        let observer = StageObserver::begin();
        let source = CancellationSource::new();
        let token = source.token();
        let a_stage = CancellationStage::new("a-stage");
        let b_stage = CancellationStage::new("b-stage");

        let guard_a = enter_stage(a_stage);
        let guard_b = enter_stage(b_stage);
        drop(guard_a);
        let _ = token.is_cancelled();
        drop(guard_b);
        let _ = token.is_cancelled();

        let events = observer.events();
        assert_eq!(events.len(), 5);
        assert_eq!(events[0].purpose, CheckpointPurpose::Entry);
        assert_eq!(events[0].stage, a_stage);
        assert_eq!(events[1].purpose, CheckpointPurpose::Entry);
        assert_eq!(events[1].stage, b_stage);
        assert_eq!(
            events[2].purpose,
            CheckpointPurpose::Exit,
            "dropping guard_a must record an exit event"
        );
        assert_eq!(
            events[2].stage, a_stage,
            "dropping guard_a first must exit a-stage, not b-stage"
        );
        assert_eq!(
            events[2].stack,
            vec![b_stage],
            "b-stage must remain on the active stack after guard_a drops"
        );
        assert_eq!(events[3].purpose, CheckpointPurpose::Work);
        assert_eq!(
            events[3].stage, b_stage,
            "a poll after guard_a drops must attribute work to b-stage"
        );
        assert_eq!(events[3].stack, vec![b_stage]);
        assert_eq!(events[4].purpose, CheckpointPurpose::Exit);
        assert_eq!(events[4].stage, b_stage);
        assert!(events[4].stack.is_empty());

        // Re-entrant guards with the same stage name also carry distinct
        // identities, so dropping the outer duplicate leaves the inner one live.
        let dup = CancellationStage::new("dup-stage");
        let first_dup = enter_stage(dup);
        let second_dup = enter_stage(dup);
        drop(first_dup);
        let _ = token.is_cancelled();
        drop(second_dup);
        let tail = &observer.events()[5..];
        assert_eq!(tail.len(), 5);
        assert_eq!(tail[2].purpose, CheckpointPurpose::Exit);
        assert_eq!(tail[2].stage, dup);
        assert_eq!(tail[2].stack, vec![dup]);
        assert_eq!(tail[3].purpose, CheckpointPurpose::Work);
        assert_eq!(tail[3].stage, dup);
        assert_eq!(tail[4].purpose, CheckpointPurpose::Exit);
        assert!(tail[4].stack.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cross_observer_stage_guard_drop_exits_the_origin_observer() {
        let outer = StageObserver::begin();
        let source = CancellationSource::new();
        let token = source.token();
        let stage_x = CancellationStage::new("x");

        let guard_x = enter_stage(stage_x);
        {
            let inner = StageObserver::begin();
            drop(guard_x);
            let _ = token.is_cancelled();
            assert!(
                inner.events().is_empty(),
                "dropping an outer guard while inner is active must record nothing on inner"
            );
            let outer_events = outer.events();
            assert_eq!(
                outer_events.len(),
                2,
                "dropping guard_x must immediately record Exit on outer"
            );
            assert_eq!(outer_events[0].purpose, CheckpointPurpose::Entry);
            assert_eq!(outer_events[0].stage, stage_x);
            assert_eq!(outer_events[1].purpose, CheckpointPurpose::Exit);
            assert_eq!(outer_events[1].stage, stage_x);
            assert!(outer_events[1].stack.is_empty());
        }

        let _ = token.is_cancelled();
        assert_eq!(
            work_event_count(&outer),
            0,
            "x already exited on outer, so a poll after inner ends must record no work in x"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stage_guard_drop_during_panic_unwind_removes_only_its_own_entry() {
        let outer = StageObserver::begin();
        let source = CancellationSource::new();
        let token = source.token();
        let first_stage = CancellationStage::new("first");
        let second_stage = CancellationStage::new("second");
        let outer_held_stage = CancellationStage::new("outer-held");

        // 1. Out-of-order guard drop during panic unwind: `first` unwinds
        // inside `catch_unwind` while `second` stays live outside it.
        let first = enter_stage(first_stage);
        let second = enter_stage(second_stage);
        let out_of_order_unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _unwound_first = first;
            panic!("unwind drops outer stage guard while inner stage guard stays live");
        }));
        assert!(out_of_order_unwind.is_err());
        let _ = token.is_cancelled();
        drop(second);

        let events = outer.events();
        assert_eq!(events.len(), 5);
        assert_eq!(events[2].purpose, CheckpointPurpose::Exit);
        assert_eq!(
            events[2].stage, first_stage,
            "unwinding `first` must exit `first`, leaving `second` active"
        );
        assert_eq!(events[2].stack, vec![second_stage]);
        assert_eq!(events[3].purpose, CheckpointPurpose::Work);
        assert_eq!(events[3].stage, second_stage);
        assert_eq!(events[4].purpose, CheckpointPurpose::Exit);
        assert_eq!(events[4].stage, second_stage);
        assert!(events[4].stack.is_empty());

        // 2. Cross-observer guard drop during panic unwind: `inner` is bound
        // before `_unwound_outer_guard`, so Rust unwinds `_unwound_outer_guard`
        // first while `inner` is still the active observer.
        let outer_held = enter_stage(outer_held_stage);
        let mut inner_state = None;
        let cross_observer_unwind = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let inner = StageObserver::begin();
            inner_state = Some(Rc::clone(&inner.as_data().state));
            let _unwound_outer_guard = outer_held;
            panic!("unwind drops outer stage guard while nested observer is active");
        }));
        assert!(cross_observer_unwind.is_err());
        assert!(
            inner_state
                .expect("inner state captured")
                .borrow()
                .events
                .is_empty(),
            "nested observer must record no events when an outer stage guard unwinds"
        );
        let _ = token.is_cancelled();
        let tail = &outer.events()[5..];
        assert_eq!(
            tail.len(),
            2,
            "outer-held must have exited during unwind and recorded no post-unwind work"
        );
        assert_eq!(tail[0].purpose, CheckpointPurpose::Entry);
        assert_eq!(tail[0].stage, outer_held_stage);
        assert_eq!(tail[1].purpose, CheckpointPurpose::Exit);
        assert_eq!(tail[1].stage, outer_held_stage);
        assert!(tail[1].stack.is_empty());
    }
}
