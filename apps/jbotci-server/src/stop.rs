//! First-winner stop state for one admitted operation.

use std::num::NonZeroU64;
use std::sync::atomic::{AtomicU8, Ordering};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};

use crate::work::{WorkError, WorkLane};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AdmissionStop {
    Running,
    Memory,
    Deadline,
    Finished,
}

impl AdmissionStop {
    #[requires(true)]
    #[ensures(ret <= 3)]
    fn as_u8(self) -> u8 {
        match self {
            Self::Running => 0,
            Self::Memory => 1,
            Self::Deadline => 2,
            Self::Finished => 3,
        }
    }

    #[requires(value <= 3)]
    #[ensures(ret.as_u8() == value)]
    fn from_u8(value: u8) -> Self {
        match value {
            0 => Self::Running,
            1 => Self::Memory,
            2 => Self::Deadline,
            3 => Self::Finished,
            _ => unreachable!("validated stop state"),
        }
    }

    #[requires(matches!(self, Self::Memory | Self::Deadline))]
    #[ensures(matches!(ret, WorkError::MemoryLimit { .. } | WorkError::TimedOut { .. }))]
    pub(crate) fn cancellation_work_error(self, lane: WorkLane) -> WorkError {
        match self {
            Self::Memory => WorkError::MemoryLimit { lane },
            Self::Deadline => WorkError::TimedOut { lane },
            Self::Running | Self::Finished => {
                unreachable!("only a cancellation has a cancellation error")
            }
        }
    }
}

#[invariant(state.load(Ordering::Acquire) <= 3)]
#[derive(Debug)]
pub(crate) struct AdmissionStopState {
    admission_id: NonZeroU64,
    state: AtomicU8,
}

impl AdmissionStopState {
    #[requires(true)]
    #[ensures(ret.reason() == AdmissionStop::Running)]
    pub(crate) fn new(admission_id: NonZeroU64) -> Self {
        new!(AdmissionStopState {
            admission_id,
            state: AtomicU8::new(AdmissionStop::Running.as_u8()),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn admission_id(&self) -> NonZeroU64 {
        self.admission_id
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn reason(&self) -> AdmissionStop {
        AdmissionStop::from_u8(self.state.load(Ordering::Acquire))
    }

    #[requires(admission_id == self.admission_id)]
    #[requires(matches!(stop, AdmissionStop::Memory | AdmissionStop::Deadline))]
    #[ensures(matches!(ret, AdmissionStop::Memory | AdmissionStop::Deadline | AdmissionStop::Finished))]
    pub(crate) fn try_stop(&self, admission_id: NonZeroU64, stop: AdmissionStop) -> AdmissionStop {
        let _ = admission_id;
        self.state
            .compare_exchange(
                AdmissionStop::Running.as_u8(),
                stop.as_u8(),
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .map_or_else(AdmissionStop::from_u8, |_| stop)
    }

    #[requires(admission_id == self.admission_id)]
    #[requires(sealed && timely)]
    #[ensures(ret.is_ok() || matches!(ret, Err(AdmissionStop::Memory | AdmissionStop::Deadline | AdmissionStop::Finished)))]
    pub(crate) fn finish(
        &self,
        admission_id: NonZeroU64,
        sealed: bool,
        timely: bool,
    ) -> Result<(), AdmissionStop> {
        let _ = (admission_id, sealed, timely);
        match self.state.compare_exchange(
            AdmissionStop::Running.as_u8(),
            AdmissionStop::Finished.as_u8(),
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => Ok(()),
            Err(state) => Err(AdmissionStop::from_u8(state)),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Barrier};

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stop_requires_the_active_admission_and_the_first_cause_wins() {
        let state = AdmissionStopState::new(NonZeroU64::MIN);
        assert_eq!(state.reason(), AdmissionStop::Running);
        assert_eq!(
            state.try_stop(NonZeroU64::MIN, AdmissionStop::Memory),
            AdmissionStop::Memory
        );
        assert_eq!(
            state.try_stop(NonZeroU64::MIN, AdmissionStop::Deadline),
            AdmissionStop::Memory
        );
        assert_eq!(
            state.finish(NonZeroU64::MIN, true, true),
            Err(AdmissionStop::Memory)
        );
        assert_eq!(
            state
                .try_stop(NonZeroU64::MIN, AdmissionStop::Memory)
                .cancellation_work_error(WorkLane::Compute),
            WorkError::MemoryLimit {
                lane: WorkLane::Compute
            }
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn concurrent_memory_and_deadline_have_one_stable_winner() {
        for _ in 0..100 {
            let state = Arc::new(AdmissionStopState::new(NonZeroU64::MIN));
            let barrier = Arc::new(Barrier::new(3));
            let mut threads = Vec::new();
            for stop in [AdmissionStop::Memory, AdmissionStop::Deadline] {
                let state = Arc::clone(&state);
                let barrier = Arc::clone(&barrier);
                threads.push(std::thread::spawn(move || {
                    barrier.wait();
                    state.try_stop(NonZeroU64::MIN, stop)
                }));
            }
            barrier.wait();
            let first = threads.pop().unwrap().join().unwrap();
            let second = threads.pop().unwrap().join().unwrap();
            assert_eq!(first, second);
            assert_eq!(state.reason(), first);
            assert!(matches!(
                first,
                AdmissionStop::Memory | AdmissionStop::Deadline
            ));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn finish_seals_running_work_and_rejects_a_later_stop() {
        let state = AdmissionStopState::new(NonZeroU64::MIN);
        assert_eq!(state.finish(NonZeroU64::MIN, true, true), Ok(()));
        assert_eq!(
            state.finish(NonZeroU64::MIN, true, true),
            Err(AdmissionStop::Finished)
        );
        assert_eq!(state.reason(), AdmissionStop::Finished);
        assert_eq!(
            state.try_stop(NonZeroU64::MIN, AdmissionStop::Deadline),
            AdmissionStop::Finished
        );
    }
}
