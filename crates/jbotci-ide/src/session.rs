//! Session transitions. The host serializes events and delivers the effects.
#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};

/// One open per epoch, one analysis attempt per generation under fixed settings.
#[invariant(*epoch > 0 && *generation > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AnalysisIdentity {
    pub epoch: u64,
    pub generation: u64,
}

impl AnalysisIdentity {
    #[requires(epoch > 0)]
    #[ensures(ret.epoch == epoch && ret.generation == 1)]
    pub fn open(epoch: u64) -> Self {
        new!(AnalysisIdentity {
            epoch,
            generation: 1
        })
    }

    #[requires(self.generation < u64::MAX)]
    #[ensures(ret.epoch == self.epoch && ret.generation == self.generation + 1)]
    pub fn edited(self) -> Self {
        new!(AnalysisIdentity {
            epoch: self.epoch,
            generation: self.generation + 1
        })
    }
}

#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnalysisPhase {
    Preparing,
    Confirming,
    Ready,
    Failed,
}

#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum JobResult {
    Prepared,
    Confirmed,
    Failed,
}

impl AnalysisPhase {
    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Preparing | Self::Confirming))]
    pub fn running(self) -> bool {
        matches!(self, Self::Preparing | Self::Confirming)
    }

    /// Ignore other jobs, duplicate results and results from the wrong stage.
    #[requires(true)]
    #[ensures(ret.is_none() || (current == job && self.running()))]
    #[ensures(ret != Some(Self::Ready) || (self == Self::Confirming && result == JobResult::Confirmed))]
    pub fn advance(
        self,
        current: AnalysisIdentity,
        job: AnalysisIdentity,
        result: JobResult,
    ) -> Option<Self> {
        if current != job {
            return None;
        }
        match (self, result) {
            (Self::Preparing, JobResult::Prepared) => Some(Self::Confirming),
            (Self::Confirming, JobResult::Confirmed) => Some(Self::Ready),
            (Self::Preparing | Self::Confirming, JobResult::Failed) => Some(Self::Failed),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn only_the_matching_stage_can_commit() {
        use AnalysisPhase::*;
        let key = AnalysisIdentity::open(1);
        for phase in [Preparing, Confirming, Ready, Failed] {
            for result in [JobResult::Prepared, JobResult::Confirmed, JobResult::Failed] {
                assert_eq!(phase.advance(key.edited(), key, result), None);
                assert_eq!(phase.advance(AnalysisIdentity::open(2), key, result), None);
                if !phase.running() {
                    assert_eq!(phase.advance(key, key, result), None);
                }
            }
        }
        assert_eq!(Preparing.advance(key, key, JobResult::Confirmed), None);
        assert_eq!(Confirming.advance(key, key, JobResult::Prepared), None);
    }
}
