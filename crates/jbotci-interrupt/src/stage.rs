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
#[invariant(trigger_flag.is_some() == trigger_stage.is_some() && trigger_stage.is_some() == trigger_kind.is_some(), "the trigger flag, stage, and kind are armed together")]
#[invariant(!fired || trigger_kind.is_some(), "a fired trigger stays armed")]
#[derive(Debug, Clone)]
struct ObserverState {
    stages: Vec<CancellationStage>,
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
    Rc::ptr_eq(state, &guard.state)
        && previous.as_ref().is_none_or(|previous| !Rc::ptr_eq(state, previous)),
    "an observer owns its cleanup guard and never replaces itself"
)]
#[derive(Debug)]
pub struct StageObserver {
    state: Rc<RefCell<ObserverState>>,
    previous: Option<Rc<RefCell<ObserverState>>>,
    guard: ObserverGuard,
}

#[cfg(feature = "cancellation_test_hook")]
impl StageObserver {
    #[requires(true)]
    #[ensures(!ret.trigger_fired() && ret.events().is_empty())]
    pub fn begin() -> Self {
        let state = Rc::new(RefCell::new(new!(ObserverState {
            stages: Vec::new(),
            events: Vec::new(),
            trigger_flag: None,
            trigger_stage: None,
            trigger_kind: None,
            fired: false,
        })));
        let previous = OBSERVERS.with(|stack| {
            let mut stack = stack.borrow_mut();
            let previous = stack.last().cloned();
            stack.push(Rc::clone(&state));
            previous
        });
        let guard = ObserverGuard {
            state: Rc::clone(&state),
        };
        new!(StageObserver {
            state: state,
            previous: previous,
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

/// Guard for one entered stage. Dropping it restores the stage that
/// surrounded it, including on error or panic paths.
#[invariant(true)]
#[derive(Debug)]
pub struct StageGuard {}

/// Enter `stage` until the returned guard drops.
#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(true)]
pub fn enter_stage(stage: CancellationStage) -> StageGuard {
    if let Some(state) = active_observer() {
        mutate_state(&state, |data| {
            data.stages.push(stage);
            data.events.push(new!(StageEvent {
                stage: stage,
                stack: data.stages.clone(),
                purpose: CheckpointPurpose::Entry,
                flag: 0,
                saw_cancelled: false,
            }));
        });
    }
    StageGuard {}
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
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        if let Some(state) = active_observer() {
            mutate_state(&state, |data| {
                if let Some(stage) = data.stages.pop() {
                    data.events.push(new!(StageEvent {
                        stage: stage,
                        stack: data.stages.clone(),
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
            if let Some(stage) = data.stages.last().copied() {
                data.events.push(new!(StageEvent {
                    stage: stage,
                    stack: data.stages.clone(),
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
            if let Some(stage) = data.stages.last().copied() {
                data.events.push(new!(StageEvent {
                    stage: stage,
                    stack: data.stages.clone(),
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
                    .is_some_and(|stage| state.stages.contains(&stage))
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
            if let Some(stage) = data.stages.last().copied() {
                data.events.push(new!(StageEvent {
                    stage: stage,
                    stack: data.stages.clone(),
                    purpose: CheckpointPurpose::Work,
                    flag: Arc::as_ptr(&token.flag) as usize,
                    saw_cancelled: saw_cancelled,
                }));
                fire = data.trigger_kind == Some(TriggerKind::AfterFirstClear)
                    && !data.fired
                    && data
                        .trigger_stage
                        .is_some_and(|armed| data.stages.contains(&armed))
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
}
