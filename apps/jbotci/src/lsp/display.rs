//! The first request starts a revision-owned job. Cancelling a waiter never
//! cancels another request's work. Replacing the revision stops both walks.
use super::{PendingAnalysis, run_with_worker_permit};
use bityzba::{invariant, requires};
use jbotci_ide::DocumentSnapshot;
use jbotci_interrupt::CancellationSource;
use std::sync::{Arc, OnceLock};
use tokio::sync::{Semaphore, watch};

#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Projection {
    Brackets,
    Regions,
}

/// The sender publishes true after the snapshot stores the projection.
/// If the worker fails, the channel closes with false and stays failed.
#[invariant(true)]
struct DisplayJob {
    ready: watch::Receiver<bool>,
    worker: PendingAnalysis,
}

#[invariant(true)]
#[derive(Default)]
pub(super) struct DisplayJobs {
    brackets: OnceLock<DisplayJob>,
    regions: OnceLock<DisplayJob>,
}

impl Drop for DisplayJobs {
    #[requires(true)]
    #[ensures(self.brackets.get().is_none() && self.regions.get().is_none())]
    fn drop(&mut self) {
        for job in [self.brackets.take(), self.regions.take()]
            .into_iter()
            .flatten()
        {
            job.worker.cancel();
        }
    }
}

impl DisplayJobs {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn request(
        &self,
        projection: Projection,
        snapshot: &Arc<DocumentSnapshot>,
        permits: &Arc<Semaphore>,
    ) -> watch::Receiver<bool> {
        let slot = match projection {
            Projection::Brackets => &self.brackets,
            Projection::Regions => &self.regions,
        };
        slot.get_or_init(|| {
            let (sender, receiver) = watch::channel(false);
            let cancellation = CancellationSource::new();
            let token = cancellation.token();
            let snapshot = Arc::clone(snapshot);
            let permits = Arc::clone(permits);
            #[cfg(test)]
            let hook = super::tests::DISPLAY_HOOK.take();
            let task = tokio::spawn(async move {
                let result = run_with_worker_permit(permits, move || {
                    #[cfg(test)]
                    if let Some(hook) = hook {
                        hook();
                    }
                    if token.is_cancelled() {
                        return Err(jbotci_interrupt::Interrupted);
                    }
                    match projection {
                        Projection::Brackets => snapshot.prepare_brackets(&token),
                        Projection::Regions => snapshot.prepare_regions(&token),
                    }
                })
                .await;
                if matches!(result, Ok(Ok(()))) {
                    sender.send_replace(true);
                }
            });
            DisplayJob {
                ready: receiver,
                worker: PendingAnalysis {
                    task: task.abort_handle(),
                    cancellation,
                },
            }
        })
        .ready
        .clone()
    }
}
