//! A scoped stage observer for cancellation tests.
//!
//! The observer records which stage a checkpoint belongs to, which flag
//! it polled, and whether it saw cancellation. It can cancel a real
//! [`CancellationSource`] at the first productive work event of a
//! selected stage, or immediately after that stage's first clear
//! checkpoint. It never returns [`Interrupted`](crate::Interrupted),
//! never adds a poll, and lives in a thread-local slot for one test.

#[cfg(feature = "cancellation_test_hook")]
use std::cell::RefCell;
#[cfg(feature = "cancellation_test_hook")]
use std::rc::Rc;
#[cfg(feature = "cancellation_test_hook")]
use std::sync::Arc;
#[cfg(feature = "cancellation_test_hook")]
use std::sync::atomic::{AtomicBool, Ordering};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

use crate::{CancellationSource, CancellationToken};

/// A named semantic stage, such as one builder or rendering pass.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CancellationStage(pub &'static str);

impl CancellationStage {
    #[requires(true)]
    #[ensures(ret.0 == name)]
    pub fn new(name: &'static str) -> Self {
        Self(name)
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
/// allocation), and whether it saw cancellation.
#[invariant(true)]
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
#[invariant(true)]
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
    static OBSERVER: RefCell<Option<Rc<RefCell<ObserverState>>>> =
        const { RefCell::new(None) };
}

/// A running stage observer for one test. Dropping it restores the
/// observer that was installed before it, if any.
#[cfg(feature = "cancellation_test_hook")]
#[invariant(true)]
pub struct StageObserver {
    state: Rc<RefCell<ObserverState>>,
    previous: Option<Rc<RefCell<ObserverState>>>,
}

#[cfg(feature = "cancellation_test_hook")]
impl StageObserver {
    #[requires(true)]
    #[ensures(true)]
    pub fn begin() -> Self {
        let state = Rc::new(RefCell::new(ObserverState {
            stages: Vec::new(),
            events: Vec::new(),
            trigger_flag: None,
            trigger_stage: None,
            trigger_kind: None,
            fired: false,
        }));
        let previous = OBSERVER.with(|slot| slot.replace(Some(Rc::clone(&state))));
        Self { state, previous }
    }

    /// Cancel `source` at the first work checkpoint of `stage`.
    #[requires(true)]
    #[ensures(true)]
    pub fn arm_at_first_work(&self, source: &CancellationSource, stage: CancellationStage) {
        let mut state = self.state.borrow_mut();
        state.trigger_flag = Some(Arc::clone(&source.flag));
        state.trigger_stage = Some(stage);
        state.trigger_kind = Some(TriggerKind::AtFirstWork);
    }

    /// Cancel `source` immediately after the first clear work
    /// checkpoint of `stage`.
    #[requires(true)]
    #[ensures(true)]
    pub fn arm_after_first_clear(&self, source: &CancellationSource, stage: CancellationStage) {
        let mut state = self.state.borrow_mut();
        state.trigger_flag = Some(Arc::clone(&source.flag));
        state.trigger_stage = Some(stage);
        state.trigger_kind = Some(TriggerKind::AfterFirstClear);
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

    /// Some work checkpoint in `stage` ran.
    #[requires(true)]
    #[ensures(true)]
    pub fn stage_reached(&self, stage: CancellationStage) -> bool {
        self.state
            .borrow()
            .events
            .iter()
            .any(|event| event.stage == stage && event.purpose == CheckpointPurpose::Work)
    }

    /// A work checkpoint polled `token`'s flag and saw it set while
    /// `stage` was on the stage stack (as the innermost stage or an
    /// enclosing one).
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
impl Drop for StageObserver {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let previous = self.previous.take();
        OBSERVER.with(|slot| *slot.borrow_mut() = previous);
    }
}

/// Guard for one entered stage. Dropping it restores the stage that
/// surrounded it, including on error or panic paths.
#[invariant(true)]
pub struct StageGuard {
    #[cfg(feature = "cancellation_test_hook")]
    previous: Option<CancellationStage>,
}

/// Enter `stage` until the returned guard drops.
#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(true)]
pub fn enter_stage(stage: CancellationStage) -> StageGuard {
    let previous = OBSERVER.with(|slot| {
        let slot = slot.borrow();
        if let Some(state) = &*slot {
            let mut state = state.borrow_mut();
            let previous = state.stages.last().copied();
            state.stages.push(stage);
            let stack = state.stages.clone();
            state.events.push(StageEvent {
                stage,
                stack,
                purpose: CheckpointPurpose::Entry,
                flag: 0,
                saw_cancelled: false,
            });
            previous
        } else {
            None
        }
    });
    StageGuard { previous }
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
        OBSERVER.with(|slot| {
            let slot = slot.borrow();
            if let Some(state) = &*slot {
                let mut state = state.borrow_mut();
                if let Some(stage) = state.stages.pop() {
                    let stack = state.stages.clone();
                    state.events.push(StageEvent {
                        stage,
                        stack,
                        purpose: CheckpointPurpose::Exit,
                        flag: 0,
                        saw_cancelled: false,
                    });
                }
            }
        });
    }
}

/// Record an entry or exit checkpoint for `token` in the current stage.
/// Work checkpoints are recorded by the flag load itself, so this
/// function refuses the `Work` purpose and never loads the flag.
#[cfg(feature = "cancellation_test_hook")]
#[requires(purpose != CheckpointPurpose::Work)]
#[ensures(true)]
pub fn note_checkpoint(purpose: CheckpointPurpose, token: &CancellationToken) {
    OBSERVER.with(|slot| {
        let slot = slot.borrow();
        if let Some(state) = &*slot {
            let mut state = state.borrow_mut();
            if let Some(stage) = state.stages.last().copied() {
                let stack = state.stages.clone();
                state.events.push(StageEvent {
                    stage,
                    stack,
                    purpose,
                    flag: Arc::as_ptr(&token.flag) as usize,
                    saw_cancelled: false,
                });
            }
        }
    });
}

/// Record an entry or exit checkpoint. Without the test feature this
/// is a no-op and records nothing.
#[cfg(not(feature = "cancellation_test_hook"))]
#[requires(purpose != CheckpointPurpose::Work)]
#[ensures(true)]
pub fn note_checkpoint(purpose: CheckpointPurpose, token: &CancellationToken) {
    let _ = (purpose, token);
}

/// Fire the at-first-work trigger for `token`'s stage, if armed.
/// Called by the flag load before it reads the flag, so a triggered
/// cancellation is seen by that same load when it polls the same flag.
#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(true)]
pub(crate) fn on_work(token: &CancellationToken) {
    let _ = token;
    OBSERVER.with(|slot| {
        let slot = slot.borrow();
        if let Some(state) = &*slot {
            let mut state = state.borrow_mut();
            let armed = state.trigger_kind == Some(TriggerKind::AtFirstWork)
                && !state.fired
                && state
                    .trigger_stage
                    .is_some_and(|stage| state.stages.contains(&stage));
            if armed {
                state.fired = true;
                if let Some(flag) = &state.trigger_flag {
                    flag.store(true, Ordering::Release);
                }
            }
        }
    });
}

/// Record one work checkpoint for `token` and fire the
/// after-first-clear trigger when this load was clear.
#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(true)]
pub(crate) fn record_work(token: &CancellationToken, saw_cancelled: bool) {
    OBSERVER.with(|slot| {
        let slot = slot.borrow();
        if let Some(state) = &*slot {
            let mut state = state.borrow_mut();
            if let Some(stage) = state.stages.last().copied() {
                let stack = state.stages.clone();
                state.events.push(StageEvent {
                    stage,
                    stack,
                    purpose: CheckpointPurpose::Work,
                    flag: Arc::as_ptr(&token.flag) as usize,
                    saw_cancelled,
                });
                let fire = state.trigger_kind == Some(TriggerKind::AfterFirstClear)
                    && !state.fired
                    && state
                        .trigger_stage
                        .is_some_and(|armed| state.stages.contains(&armed))
                    && !saw_cancelled;
                if fire {
                    state.fired = true;
                    if let Some(flag) = &state.trigger_flag {
                        flag.store(true, Ordering::Release);
                    }
                }
            }
        }
    });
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
            observer.trigger_fired(),
            "the trigger cancels the real source"
        );
        assert!(source.is_cancelled());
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
        assert_eq!(
            first
                .events()
                .into_iter()
                .filter(|event| event.purpose == CheckpointPurpose::Work)
                .count(),
            1
        );
        let second = StageObserver::begin();
        assert!(second.events().is_empty(), "a new observer starts empty");
        assert!(!second.trigger_fired());
        drop(second);
        {
            let _stage = enter_stage(CancellationStage::new("work"));
            let _ = token.is_cancelled();
        }
        assert_eq!(
            first
                .events()
                .into_iter()
                .filter(|event| event.purpose == CheckpointPurpose::Work)
                .count(),
            2,
            "dropping the inner observer restores the outer one"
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
