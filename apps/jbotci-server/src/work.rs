//! Shared work admission for server adapters.
//!
//! Two lanes bound the blocking pool: `compute` (analysis and rendering) and
//! `fetch` (attachment downloads). Each lane has a fixed number of permits and
//! a bounded waiting queue. A permit is *moved into* the blocking worker and
//! released only when the worker exits, so an awaiter that gives up never
//! frees the slot early. When a deadline passes, the server sets that job's
//! cancellation flag. The job stops at its next check and returns, and the
//! permit returns with that exit. The lane stays honest about work that is
//! still running. Fetch transfers are bounded by the time left on their own
//! deadline. Preflight caps still bound input size and result counts.

use std::fmt;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
use tokio::sync::{OwnedSemaphorePermit, Semaphore, TryAcquireError};
use tokio::time::Instant;

/// Numeric admission limits. `*_workers` is the number of jobs a lane runs at
/// once; `*_queue` is how many further callers may wait for a worker (a
/// caller that finds a worker idle never queues, so zero means "no backlog":
/// idle workers admit, everything else is refused).
///
/// Earlier measurements used a 512 MiB deployment with the embedding model loaded.
/// The idle process used about 380 MiB. A diagram added about 50 MiB.
/// Two analysis workers at the earlier 16-megapixel cap peaked at 616 MiB.
/// One worker at the 8-megapixel cap peaked at 429 MiB.
/// These measurements support the retained defaults. They do not describe current production usage.
/// `docs/discord-app.md` records the workload and build details.
#[invariant(*compute_workers > 0 && *compute_workers <= Semaphore::MAX_PERMITS)]
#[invariant(*fetch_workers > 0 && *fetch_workers <= Semaphore::MAX_PERMITS)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorkLimits {
    pub(crate) compute_workers: usize,
    pub(crate) compute_queue: usize,
    pub(crate) fetch_workers: usize,
    pub(crate) fetch_queue: usize,
}

impl Default for WorkLimits {
    #[requires(true)]
    #[ensures(ret.compute_workers > 0 && ret.fetch_workers > 0)]
    fn default() -> Self {
        new!(WorkLimits {
            compute_workers: 1,
            compute_queue: 8,
            fetch_workers: 4,
            fetch_queue: 8,
        })
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum WorkLane {
    Compute,
    Fetch,
    /// The single embedding worker thread (meaning search); admitted by
    /// `ToolServices`, reported with the same error type.
    Embedding,
}

#[invariant(::Overloaded { .. } => true)]
#[invariant(::WaitTimedOut { .. } => true)]
#[invariant(::TimedOut { .. } => true)]
#[invariant(::MemoryLimit { .. } => true)]
#[invariant(::Panicked { .. } => true)]
#[invariant(::OutputLimit => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum WorkError {
    OutputLimit,
    /// The waiting queue is full; the request was refused without waiting.
    Overloaded {
        lane: WorkLane,
    },
    /// The lane did not admit the job before its deadline. The caller reports
    /// this as Busy.
    WaitTimedOut {
        lane: WorkLane,
    },
    /// The lane admitted the job, and the deadline passed before the job
    /// returned. The deadline sets the job's cancellation flag. The worker
    /// stops at its next check, then exits, and only then releases its permit.
    ///
    /// This error also covers a job whose closure the blocking pool starts
    /// only at or after the deadline. That closure returns without calling
    /// the job. After admission, the deadline belongs to the work and not to
    /// the wait for capacity: the lane permits are the admission control, and
    /// an admission that the lane has accepted reports its own deadline stop
    /// as this error too (`AdmissionStop::Deadline`). So the caller sees one
    /// error for one event, whether the deadline timer or the late closure
    /// finishes first.
    TimedOut {
        lane: WorkLane,
    },
    /// Live charged allocations crossed this admission's memory budget.
    MemoryLimit {
        lane: WorkLane,
    },
    Panicked {
        lane: WorkLane,
    },
}

impl fmt::Display for WorkError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&crate::failure::message(
            crate::error::ServerErrorCode::from(self),
        ))
    }
}

impl std::error::Error for WorkError {}

#[invariant(*capacity > 0 && *capacity <= Semaphore::MAX_PERMITS)]
#[invariant(permits.available_permits() <= *capacity)]
#[invariant(waiting.load(Ordering::Acquire) <= *max_waiting)]
#[derive(Debug)]
struct Lane {
    kind: WorkLane,
    permits: Arc<Semaphore>,
    capacity: usize,
    waiting: AtomicUsize,
    max_waiting: usize,
}

impl Lane {
    #[requires(capacity > 0 && capacity <= Semaphore::MAX_PERMITS)]
    #[ensures(ret.capacity == capacity)]
    fn new(kind: WorkLane, capacity: usize, max_waiting: usize) -> Self {
        new!(Lane {
            kind,
            permits: Arc::new(Semaphore::new(capacity)),
            capacity,
            waiting: AtomicUsize::new(0),
            max_waiting,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    async fn acquire(&self, deadline: Instant) -> Result<WorkLease, WorkError> {
        let lane = self.kind;
        // A deadline that has already passed admits no new work, even when a
        // worker is idle: nobody could use the result.
        if Instant::now() >= deadline {
            return Err(WorkError::WaitTimedOut { lane });
        }
        // An idle worker admits immediately; the waiting queue counts only the
        // contenders beyond the idle workers.
        let permit = match Arc::clone(&self.permits).try_acquire_owned() {
            Ok(permit) => permit,
            Err(TryAcquireError::Closed) => return Err(WorkError::Overloaded { lane }),
            Err(TryAcquireError::NoPermits) => {
                // Count ourselves as waiting before touching the semaphore so
                // the queue bound covers the race between many arrivals. The
                // slot is released by RAII: a caller dropped while it waits
                // (aborted task, client gone) gives the slot back the same
                // way a timed-out one does.
                self.waiting
                    .try_update(Ordering::AcqRel, Ordering::Acquire, |waiting| {
                        (waiting < self.max_waiting).then(|| waiting + 1)
                    })
                    .map_err(|_| WorkError::Overloaded { lane })?;
                let queue_slot = QueueSlot {
                    counter: &self.waiting,
                };
                let acquired =
                    tokio::time::timeout_at(deadline, Arc::clone(&self.permits).acquire_owned())
                        .await;
                drop(queue_slot);
                match acquired {
                    Ok(Ok(permit)) => permit,
                    Ok(Err(_closed)) => return Err(WorkError::Overloaded { lane }),
                    Err(_elapsed) => return Err(WorkError::WaitTimedOut { lane }),
                }
            }
        };
        // `timeout_at` polls what it wraps before it checks its timer, so a
        // permit that frees at or after the deadline still arrives as `Ok`.
        // Nobody can use that result, so hand the permit straight back.
        if Instant::now() >= deadline {
            return Err(WorkError::WaitTimedOut { lane });
        }
        Ok(new!(WorkLease {
            permit: Arc::new(permit)
        }))
    }

    /// Run `job` on the blocking pool under one of this lane's permits.
    /// `keepalive` is carried into the worker and dropped when the job ends,
    /// so a caller that gave up waiting does not release anything the running
    /// work still stands for. The job receives a cancellation token. This
    /// function sets that token when `deadline` passes. The permit stays with
    /// the worker until `job` returns.
    #[requires(true)]
    #[ensures(true)]
    async fn run<T, F>(
        &self,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
        job: F,
    ) -> Result<T, WorkError>
    where
        T: Send + 'static,
        F: FnOnce(jbotci_interrupt::CancellationToken) -> T + Send + 'static,
    {
        let lane = self.kind;
        let permit = self.acquire(deadline).await?;
        // One flag for this job. Dropping the source does not set it, so a
        // job that finishes on time is not cancelled by this value going away.
        let source = jbotci_interrupt::CancellationSource::new();
        let token = source.token();
        let failure_context = crate::failure::current();
        let handle = tokio::task::spawn_blocking(move || {
            crate::failure::in_worker(failure_context, move || {
                // The permit and whatever the caller tied to this work live
                // exactly as long as the worker.
                let _permit = permit;
                let _keepalive = keepalive;
                // The blocking pool has a queue of its own, and a caller that
                // already gave up cannot be told about a late result. Starting
                // expensive work here would only burn a worker, so check the
                // deadline once more at the moment the job really starts. A job
                // that has begun keeps the permit until it returns.
                if Instant::now() >= deadline {
                    return None;
                }
                let value = job(token.clone());
                trace_permit_release(&token, deadline);
                Some(value)
            })
        });
        match tokio::time::timeout_at(deadline, handle).await {
            Ok(Ok(Some(value))) if Instant::now() < deadline => Ok(value),
            // A result that lands as the deadline passes is still a timeout.
            // Set the flag so a job that has not returned yet stops.
            Ok(Ok(Some(_value))) => {
                source.cancel();
                Err(WorkError::TimedOut { lane })
            }
            // The closure started at or after the deadline and skipped the job.
            // The lane had already admitted the job, so this is the same
            // timeout as the timer arm below. Either arm can finish first.
            Ok(Ok(None)) => Err(WorkError::TimedOut { lane }),
            Ok(Err(_join)) => Err(WorkError::Panicked { lane }),
            Err(_elapsed) => {
                source.cancel();
                Err(WorkError::TimedOut { lane })
            }
        }
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret <= self.capacity)]
    fn active(&self) -> usize {
        self.capacity - self.permits.available_permits()
    }
}

/// One occupied place in a lane's waiting queue, released on drop.
#[invariant(true)]
struct QueueSlot<'a> {
    counter: &'a AtomicUsize,
}

impl Drop for QueueSlot<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.counter.fetch_sub(1, Ordering::AcqRel);
    }
}

/// Something a running job keeps alive: the work has started, so whatever it
/// stands for is still in progress even after its caller stopped waiting.
pub(crate) type WorkKeepalive = Arc<dyn std::any::Any + Send + Sync>;

#[cfg(test)]
/// Snapshot of lane occupancy, for diagnostics and tests.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WorkSnapshot {
    pub(crate) compute_active: usize,
    pub(crate) compute_waiting: usize,
    pub(crate) fetch_active: usize,
    pub(crate) fetch_waiting: usize,
}

/// Admission governor shared by all server adapters.
#[invariant(compute.kind == WorkLane::Compute && fetch.kind == WorkLane::Fetch)]
#[derive(Debug)]
pub(crate) struct WorkGovernor {
    compute: Lane,
    fetch: Lane,
}

impl WorkGovernor {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(limits: WorkLimits) -> Self {
        new!(WorkGovernor {
            compute: Lane::new(
                WorkLane::Compute,
                limits.compute_workers,
                limits.compute_queue,
            ),
            fetch: Lane::new(WorkLane::Fetch, limits.fetch_workers, limits.fetch_queue),
        })
    }

    #[requires(true)]
    #[ensures(ret.compute_workers == self.compute.capacity && ret.fetch_workers == self.fetch.capacity)]
    pub(crate) fn limits(&self) -> WorkLimits {
        new!(WorkLimits {
            compute_workers: self.compute.capacity,
            compute_queue: self.compute.max_waiting,
            fetch_workers: self.fetch.capacity,
            fetch_queue: self.fetch.max_waiting
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn owns_compute(&self, lease: &WorkLease) -> bool {
        Arc::ptr_eq(&self.compute.permits, lease.permit.semaphore())
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|lease| self.owns_compute(lease)) || ret.is_err())]
    pub(crate) async fn acquire_compute(&self, deadline: Instant) -> Result<WorkLease, WorkError> {
        self.compute.acquire(deadline).await
    }

    /// Run a CPU-bound analysis/rendering job.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn run_compute<T, F>(&self, deadline: Instant, job: F) -> Result<T, WorkError>
    where
        T: Send + 'static,
        F: FnOnce(jbotci_interrupt::CancellationToken) -> T + Send + 'static,
    {
        self.compute.run(deadline, None, job).await
    }

    /// Run a CPU-bound job that keeps `keepalive` for as long as it runs.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn run_compute_keeping<T, F>(
        &self,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
        job: F,
    ) -> Result<T, WorkError>
    where
        T: Send + 'static,
        F: FnOnce(jbotci_interrupt::CancellationToken) -> T + Send + 'static,
    {
        self.compute.run(deadline, keepalive, job).await
    }

    /// Run a blocking network fetch.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn run_fetch<T, F>(&self, deadline: Instant, job: F) -> Result<T, WorkError>
    where
        T: Send + 'static,
        F: FnOnce(jbotci_interrupt::CancellationToken) -> T + Send + 'static,
    {
        self.fetch.run(deadline, None, job).await
    }

    /// Run a network job that keeps `keepalive` for as long as it runs, so a
    /// request still in flight keeps standing for its delivery.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn run_fetch_keeping<T, F>(
        &self,
        deadline: Instant,
        keepalive: Option<WorkKeepalive>,
        job: F,
    ) -> Result<T, WorkError>
    where
        T: Send + 'static,
        F: FnOnce(jbotci_interrupt::CancellationToken) -> T + Send + 'static,
    {
        self.fetch.run(deadline, keepalive, job).await
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn snapshot(&self) -> WorkSnapshot {
        WorkSnapshot {
            compute_active: self.compute.active(),
            compute_waiting: self.compute.waiting.load(Ordering::Acquire),
            fetch_active: self.fetch.active(),
            fetch_waiting: self.fetch.waiting.load(Ordering::Acquire),
        }
    }
}

/// A paused clock and one blocking thread.
/// The drain task is correct only on that runtime.
#[cfg(test)]
pub(crate) mod paused_blocking {
    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, requires};

    /// A paused current-thread runtime with one blocking thread.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn paused_runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .start_paused(true)
            .max_blocking_threads(1)
            .build()
            .expect("runtime")
    }

    /// Run one empty blocking task.
    /// The runtime has one blocking thread.
    /// This task starts after the previous blocking task stored its result.
    /// `wait_for_worker` stops a hang when that task never returns.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn drain_blocking_thread() {
        wait_for_worker(
            "the drain task on the blocking thread",
            tokio::task::spawn_blocking(|| ()),
        )
        .await
        .expect("drain");
    }

    /// Poll `task` until it is finished.
    /// Yield at most 1000 times.
    /// Then abort `task` and fail the test.
    /// A live blocking task keeps a paused clock still.
    /// A refusal or a timeout that never comes fails here.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn join_ready<T>(task: tokio::task::JoinHandle<T>, message: &str) -> T {
        for _ in 0..1000 {
            if task.is_finished() {
                return task.await.expect("task");
            }
            tokio::task::yield_now().await;
        }
        task.abort();
        panic!("{message}");
    }

    pub(crate) use xtask_common::stub_io::wait_for_worker;

    /// Run `future` on `runtime`.
    /// When `future` panics, shut the runtime down in the background.
    /// This path catches every panic, not only the hang panic.
    /// Teardown then does not wait for a stuck blocking task.
    /// A normal return drops the runtime in the normal way.
    /// The background shutdown leaves the stuck worker thread running.
    /// That thread stays until the test process exits.
    /// The test has already failed.
    /// The hang message belongs to the timeout case only.
    /// A later test can meet that thread.
    /// A normal runtime drop waits for the stuck thread.
    /// That wait hangs.
    /// This path keeps the background shutdown.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn block_on_hang_guard<T>(
        runtime: tokio::runtime::Runtime,
        future: impl std::future::Future<Output = T>,
    ) -> T {
        let result =
            std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| runtime.block_on(future)));
        match result {
            Ok(value) => value,
            Err(payload) => {
                runtime.shutdown_background();
                std::panic::resume_unwind(payload);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::paused_blocking::{
        block_on_hang_guard, drain_blocking_thread, join_ready, paused_runtime, wait_for_worker,
    };
    use super::*;
    use std::future::Future;
    use std::sync::mpsc;
    use std::time::Duration;
    use tokio::sync::oneshot;

    /// Lane for a test job that must enter its closure.
    #[invariant(true)]
    enum GatedLane {
        Compute,
        Fetch,
    }

    /// A submitted job plus the signal from the first line of its closure.
    #[invariant(true)]
    struct GatedJob<T> {
        start_rx: oneshot::Receiver<()>,
        task: tokio::task::JoinHandle<Result<T, WorkError>>,
    }

    /// Wait until the closure enters.
    /// The paused clock stays still during the wait.
    /// `wait_for_worker` stops a hang when the worker never enters the closure.
    #[requires(true)]
    #[ensures(true)]
    async fn until_started<T>(job: GatedJob<T>) -> tokio::task::JoinHandle<Result<T, WorkError>> {
        let GatedJob { start_rx, task } = job;
        wait_for_worker("the gated job to start", start_rx)
            .await
            .expect("the worker starts before the deadline");
        task
    }

    /// Wait for closure entry, then return the job result.
    /// `wait_for_worker` stops a hang when the worker never returns.
    #[requires(true)]
    #[ensures(true)]
    async fn finish_gated<T>(job: GatedJob<T>) -> Result<T, WorkError> {
        let task = until_started(job).await;
        wait_for_worker("the gated job to finish", task)
            .await
            .expect("the job task finishes")
    }

    /// A deadline far ahead of the paused clock.
    /// Call this inside a paused runtime.
    /// Advance time only for a timeout case.
    #[requires(true)]
    #[ensures(true)]
    fn far_deadline() -> Instant {
        Instant::now() + Duration::from_secs(3600)
    }

    /// Submit `body` and keep the start signal for the caller.
    /// The signal is the first act of the closure.
    #[requires(true)]
    #[ensures(true)]
    fn open_gated<T, F>(
        governor: &Arc<WorkGovernor>,
        lane: GatedLane,
        deadline: Instant,
        body: F,
    ) -> GatedJob<T>
    where
        T: Send + 'static,
        F: FnOnce(jbotci_interrupt::CancellationToken) -> T + Send + 'static,
    {
        let (start_tx, start_rx) = oneshot::channel();
        let governor = Arc::clone(governor);
        let task = tokio::spawn(async move {
            let body = move |token| {
                start_tx
                    .send(())
                    .expect("the test waits for the worker start");
                body(token)
            };
            match lane {
                GatedLane::Compute => governor.run_compute(deadline, body).await,
                GatedLane::Fetch => governor.run_fetch(deadline, body).await,
            }
        });
        GatedJob { start_rx, task }
    }

    /// Submit a compute job.
    /// Call `until_started` or `finish_gated` to wait for closure entry.
    #[requires(true)]
    #[ensures(true)]
    fn gate_compute<T, F>(governor: &Arc<WorkGovernor>, deadline: Instant, body: F) -> GatedJob<T>
    where
        T: Send + 'static,
        F: FnOnce(jbotci_interrupt::CancellationToken) -> T + Send + 'static,
    {
        open_gated(governor, GatedLane::Compute, deadline, body)
    }

    /// Submit a fetch job.
    /// Call `until_started` or `finish_gated` to wait for closure entry.
    #[requires(true)]
    #[ensures(true)]
    fn gate_fetch<T, F>(governor: &Arc<WorkGovernor>, deadline: Instant, body: F) -> GatedJob<T>
    where
        T: Send + 'static,
        F: FnOnce(jbotci_interrupt::CancellationToken) -> T + Send + 'static,
    {
        open_gated(governor, GatedLane::Fetch, deadline, body)
    }

    /// Yield until `ready` is true.
    /// Give up after 1000 yields.
    #[requires(true)]
    #[ensures(true)]
    async fn yield_until(mut ready: impl FnMut() -> bool) -> bool {
        for _ in 0..1000 {
            if ready() {
                return true;
            }
            tokio::task::yield_now().await;
        }
        ready()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zero_queue_admits_idle_workers_and_refuses_backlog() {
        let governor = governor(1, 0);
        block_on_hang_guard(paused_runtime(), async {
            assert_eq!(
                finish_gated(gate_compute(&governor, far_deadline(), |_| 1)).await,
                Ok(1)
            );
            let (release_tx, release_rx) = mpsc::channel::<()>();
            let busy = until_started(gate_compute(&governor, far_deadline(), move |_| {
                let _ = release_rx.recv();
                2
            }))
            .await;
            assert_eq!(governor.snapshot().compute_active, 1);
            let refused = {
                let governor = Arc::clone(&governor);
                tokio::spawn(async move { governor.run_compute(far_deadline(), |_| 3).await })
            };
            assert_eq!(
                join_ready(
                    refused,
                    "backlog refusal parked instead of returning Overloaded",
                )
                .await,
                Err(WorkError::Overloaded {
                    lane: WorkLane::Compute
                }),
                "no backlog is allowed once the only worker is busy"
            );
            release_tx.send(()).expect("worker waiting");
            assert_eq!(
                wait_for_worker("the busy job to finish", busy)
                    .await
                    .expect("task"),
                Ok(2)
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn work_queued_past_its_deadline_never_starts() {
        // One blocking thread holds the pool.
        // The second job takes a permit and waits for that thread.
        // The test then moves the paused clock past the second deadline.
        // The deadline timer finishes first, so the caller reports TimedOut.
        // The freed thread later runs the closure.
        // The closure returns and skips the job body.
        // `a_closure_that_starts_after_its_deadline_reports_timed_out` covers
        // the other order and expects the same error.
        let runtime = paused_runtime();
        let governor = governor(2, 4);
        let ran = Arc::new(AtomicUsize::new(0));
        let (release_tx, release_rx) = mpsc::channel::<()>();
        block_on_hang_guard(runtime, async {
            let occupied = until_started(gate_compute(&governor, far_deadline(), move |_| {
                release_rx.recv().expect("release");
                "occupied"
            }))
            .await;
            let counter = Arc::clone(&ran);
            let deadline = Instant::now() + Duration::from_secs(1);
            let queued = {
                let governor = Arc::clone(&governor);
                tokio::spawn(async move {
                    governor
                        .run_compute(deadline, move |_| {
                            counter.fetch_add(1, Ordering::SeqCst);
                            "queued"
                        })
                        .await
                })
            };
            assert!(
                yield_until(|| governor.snapshot().compute_active == 2).await,
                "the second permit is taken before its closure runs"
            );
            tokio::time::advance(Duration::from_secs(2)).await;
            assert_eq!(
                join_ready(
                    queued,
                    "the queued caller parked instead of returning TimedOut",
                )
                .await,
                Err(WorkError::TimedOut {
                    lane: WorkLane::Compute
                }),
                "the caller gives up during the wait for a thread"
            );
            release_tx.send(()).expect("worker waiting");
            assert_eq!(
                wait_for_worker("the occupied job to finish", occupied)
                    .await
                    .expect("task"),
                Ok("occupied")
            );
            drain_blocking_thread().await;
            assert_eq!(
                governor.snapshot().compute_active,
                0,
                "both permits returned"
            );
            assert_eq!(
                ran.load(Ordering::SeqCst),
                0,
                "the expired job returned without doing its work"
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_closure_that_starts_after_its_deadline_reports_timed_out() {
        // A fresh paused runtime with one blocking thread.
        // The second closure waits behind the holder.
        // The clock passes the second deadline.
        // The test leaves that caller unpolled.
        // The holder exits.
        // An empty blocking task then runs.
        // That task starts only after the late closure stored its result.
        // The caller task then polls once more.
        // The late closure finishes first, so the caller reports TimedOut.
        // `work_queued_past_its_deadline_never_starts` covers the other order.
        // The job body does not run.
        let runtime = paused_runtime();
        let governor = governor(2, 4);
        let ran = Arc::new(AtomicUsize::new(0));
        let (release_tx, release_rx) = mpsc::channel::<()>();
        block_on_hang_guard(runtime, async {
            let occupied = until_started(gate_compute(&governor, far_deadline(), move |_| {
                release_rx.recv().expect("release");
                "occupied"
            }))
            .await;
            let counter = Arc::clone(&ran);
            let deadline = Instant::now() + Duration::from_secs(1);
            let governor_for_queued = Arc::clone(&governor);
            let (parked_tx, parked_rx) = oneshot::channel();
            let (poll_tx, poll_rx) = oneshot::channel();
            let queued = tokio::spawn(async move {
                let mut job =
                    std::pin::pin!(governor_for_queued.run_compute(deadline, move |_| {
                        counter.fetch_add(1, Ordering::SeqCst);
                        "queued"
                    }));
                // Poll the caller until it parks on the deadline.
                // The task then waits.
                // The next poll of this caller waits for the late closure to return.
                let mut parked = false;
                for _ in 0..1000 {
                    if parked {
                        break;
                    }
                    tokio::select! {
                        biased;
                        _ = &mut job => panic!("the queued job finished before its deadline"),
                        _ = tokio::task::yield_now() => {}
                    }
                    parked = governor_for_queued.snapshot().compute_active == 2;
                }
                let _ = parked_tx.send(parked);
                poll_rx.await.expect("the test releases the final poll");
                job.await
            });
            let parked = wait_for_worker("the queued caller to park", parked_rx)
                .await
                .expect("the queued caller reports that it parked");
            assert!(
                parked,
                "the queued job parks after it takes the second permit"
            );
            tokio::time::advance(Duration::from_secs(2)).await;
            release_tx.send(()).expect("worker waiting");
            assert_eq!(
                wait_for_worker("the occupied job to finish", occupied)
                    .await
                    .expect("task"),
                Ok("occupied")
            );
            drain_blocking_thread().await;
            assert_eq!(
                governor.snapshot().compute_active,
                0,
                "the late closure returned its permit"
            );
            assert_eq!(ran.load(Ordering::SeqCst), 0);
            poll_tx.send(()).expect("the final poll is waiting");
            assert_eq!(
                join_ready(
                    queued,
                    "the queued caller parked instead of returning TimedOut",
                )
                .await,
                Err(WorkError::TimedOut {
                    lane: WorkLane::Compute
                }),
                "the closure returns ahead of the caller poll"
            );
            assert_eq!(ran.load(Ordering::SeqCst), 0, "the job body stays at zero");
        });
    }

    /// Which side of `run_admitted` sees a late closure first.
    #[invariant(true)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    enum LateStartOrder {
        /// The caller polls after the deadline and before the closure runs.
        TimerFirst,
        /// The closure runs and returns before the caller polls again.
        ClosureFirst,
    }

    /// Admit one request, queue its closure behind a held blocking thread,
    /// and move the paused clock past the admission deadline. Then let the
    /// caller or the closure see the expiry first, as `order` says.
    #[requires(true)]
    #[ensures(true)]
    fn admitted_closure_started_after_its_deadline(order: LateStartOrder) -> WorkError {
        let execution =
            crate::ServerExecution::new(crate::ServerPolicy::default().with_data(bityzba::data! {
                deadline: Duration::from_secs(1),
            }));
        let ran = Arc::new(AtomicUsize::new(0));
        let (release_tx, release_rx) = mpsc::channel::<()>();
        block_on_hang_guard(paused_runtime(), async {
            // A plain blocking task holds the only blocking thread. It is not
            // admission work, so the compute lane stays idle and admits.
            let (started_tx, started_rx) = oneshot::channel();
            let mut holder = Some(tokio::task::spawn_blocking(move || {
                started_tx.send(()).expect("the test waits for the holder");
                release_rx.recv().expect("release");
            }));
            wait_for_worker("the holder to start", started_rx)
                .await
                .expect("the holder occupies the blocking thread");
            let context = execution
                .admit(None)
                .await
                .expect("an idle compute lane admits");
            let counter = Arc::clone(&ran);
            let mut late = Box::pin(context.run(move || {
                counter.fetch_add(1, Ordering::SeqCst);
                "late"
            }));
            // One poll queues the closure behind the holder and arms the
            // deadline timer.
            std::future::poll_fn(|poll_context| {
                assert!(late.as_mut().poll(poll_context).is_pending());
                std::task::Poll::Ready(())
            })
            .await;
            tokio::time::advance(Duration::from_secs(2)).await;
            if order == LateStartOrder::ClosureFirst {
                release_tx.send(()).expect("holder waiting");
                wait_for_worker("the holder to finish", holder.take().expect("one release"))
                    .await
                    .expect("holder task");
                // The drain task starts only after the late closure stored
                // its result.
                drain_blocking_thread().await;
            }
            let error = wait_for_worker("the late admitted caller", late)
                .await
                .expect_err("the admission deadline passed before the closure started");
            if order == LateStartOrder::TimerFirst {
                release_tx.send(()).expect("holder waiting");
                wait_for_worker("the holder to finish", holder.take().expect("one release"))
                    .await
                    .expect("holder task");
                drain_blocking_thread().await;
            }
            assert_eq!(ran.load(Ordering::SeqCst), 0, "the job body never ran");
            assert_eq!(
                context.stop_reason(),
                Some(crate::stop::AdmissionStop::Deadline),
                "the admission records the same deadline stop"
            );
            drop(context);
            assert_eq!(execution.governor.snapshot().compute_active, 0);
            error
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_admitted_closure_that_starts_after_its_deadline_reports_timed_out() {
        for order in [LateStartOrder::TimerFirst, LateStartOrder::ClosureFirst] {
            assert_eq!(
                admitted_closure_started_after_its_deadline(order),
                WorkError::TimedOut {
                    lane: WorkLane::Compute
                },
                "{order:?}"
            );
        }
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn an_expired_deadline_admits_no_work_even_with_idle_workers() {
        let governor = governor(2, 4);
        let ran = Arc::new(AtomicUsize::new(0));
        let counter = Arc::clone(&ran);
        let result = governor
            .run_compute(Instant::now(), move |_| {
                counter.fetch_add(1, Ordering::SeqCst);
                1
            })
            .await;
        assert_eq!(
            result,
            Err(WorkError::WaitTimedOut {
                lane: WorkLane::Compute
            })
        );
        assert_eq!(ran.load(Ordering::SeqCst), 0);
        assert_eq!(governor.snapshot().compute_active, 0);
    }

    #[requires(true)]
    #[ensures(true)]
    fn governor(workers: usize, queue: usize) -> Arc<WorkGovernor> {
        Arc::new(WorkGovernor::new(new!(WorkLimits {
            compute_workers: workers,
            compute_queue: queue,
            fetch_workers: 1,
            fetch_queue: 1,
        })))
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_timed_out_worker_keeps_its_permit_until_it_exits() {
        // The worker blocks on a channel.
        // The test sends on that channel after the caller returns.
        // The flag is true while the worker still holds the permit.
        // A late flag fails the test.
        let runtime = paused_runtime();
        let governor = governor(1, 4);
        block_on_hang_guard(runtime, async {
            let (start_tx, start_rx) = oneshot::channel();
            let (check_tx, check_rx) = mpsc::channel();
            let (flag_tx, flag_rx) = oneshot::channel();
            let (release_tx, release_rx) = mpsc::channel();
            let deadline = Instant::now() + Duration::from_millis(500);
            let slow = {
                let governor = Arc::clone(&governor);
                tokio::spawn(async move {
                    governor
                        .run_compute(deadline, move |cancellation| {
                            start_tx
                                .send(())
                                .expect("the test waits for the worker start");
                            check_rx.recv().expect("the test asks for the flag");
                            flag_tx
                                .send(cancellation.is_cancelled())
                                .expect("the test reads the flag");
                            let _ = release_rx.recv();
                            "slow"
                        })
                        .await
                })
            };
            wait_for_worker("the slow job to start", start_rx)
                .await
                .expect("the worker starts before the deadline");
            tokio::time::advance(Duration::from_secs(1)).await;
            assert_eq!(
                join_ready(
                    slow,
                    "the timed-out caller parked instead of returning TimedOut",
                )
                .await,
                Err(WorkError::TimedOut {
                    lane: WorkLane::Compute
                })
            );
            assert_eq!(
                governor.snapshot().compute_active,
                1,
                "the permit is still held before the flag check"
            );
            check_tx
                .send(())
                .expect("the worker is waiting for the flag check");
            assert!(
                flag_rx.await.expect("the worker sends the flag"),
                "the flag is set before the worker returns the permit"
            );
            assert_eq!(
                governor.snapshot().compute_active,
                1,
                "the permit is still held"
            );

            // The second job waits on the only permit.
            // Its closure must not start.
            // `finish_gated` waits for that start, so this job does not use it.
            let blocked = gate_compute(&governor, far_deadline(), |_| "second");
            assert!(
                yield_until(|| governor.snapshot().compute_waiting == 1).await,
                "the second job waits for the only permit"
            );
            tokio::time::advance(Duration::from_secs(3601)).await;
            let GatedJob {
                start_rx: mut blocked_start,
                task: blocked_task,
            } = blocked;
            assert_eq!(
                join_ready(
                    blocked_task,
                    "the waiting caller parked instead of returning WaitTimedOut",
                )
                .await,
                Err(WorkError::WaitTimedOut {
                    lane: WorkLane::Compute
                })
            );
            assert!(
                blocked_start.try_recv().is_err(),
                "the waiting job does not enter its closure"
            );

            release_tx
                .send(())
                .expect("the worker is waiting for release");
            drain_blocking_thread().await;
            assert_eq!(governor.snapshot().compute_active, 0);
            assert_eq!(
                finish_gated(gate_compute(&governor, far_deadline(), |_| "third")).await,
                Ok("third")
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_waiting_queue_is_bounded() {
        let governor = governor(1, 1);
        let (release_tx, release_rx) = mpsc::channel::<()>();
        block_on_hang_guard(paused_runtime(), async {
            let holder = until_started(gate_compute(&governor, far_deadline(), move |_| {
                let _ = release_rx.recv();
            }))
            .await;
            assert_eq!(governor.snapshot().compute_active, 1);
            let waiter = gate_compute(&governor, far_deadline(), |_| "waited");
            assert!(
                yield_until(|| governor.snapshot().compute_waiting == 1).await,
                "one caller waits for the only permit"
            );
            // The queue holds one waiter. The next arrival is refused at once.
            let refused = {
                let governor = Arc::clone(&governor);
                tokio::spawn(
                    async move { governor.run_compute(far_deadline(), |_| "refused").await },
                )
            };
            let refused = join_ready(
                refused,
                "queue refusal parked instead of returning Overloaded",
            )
            .await;
            assert_eq!(
                refused,
                Err(WorkError::Overloaded {
                    lane: WorkLane::Compute
                })
            );
            release_tx.send(()).expect("holder waiting");
            assert_eq!(finish_gated(waiter).await, Ok("waited"));
            wait_for_worker("the holder job to finish", holder)
                .await
                .expect("holder task")
                .expect("holder ran");
            assert_eq!(
                governor.snapshot(),
                WorkSnapshot {
                    compute_active: 0,
                    compute_waiting: 0,
                    fetch_active: 0,
                    fetch_waiting: 0,
                }
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_aborted_waiter_gives_its_queue_slot_back() {
        let governor = governor(1, 1);
        let (release_tx, release_rx) = mpsc::channel::<()>();
        block_on_hang_guard(paused_runtime(), async {
            let holder = until_started(gate_compute(&governor, far_deadline(), move |_| {
                let _ = release_rx.recv();
            }))
            .await;
            assert_eq!(governor.snapshot().compute_active, 1);
            // This body stays out of the closure. The test aborts the waiter
            // during the permit wait.
            let waiter = {
                let governor = Arc::clone(&governor);
                tokio::spawn(async move { governor.run_compute(far_deadline(), |_| "never").await })
            };
            assert!(
                yield_until(|| governor.snapshot().compute_waiting == 1).await,
                "the waiter holds the only queue slot"
            );
            waiter.abort();
            assert!(waiter.await.is_err(), "aborted task reports cancellation");
            assert!(
                yield_until(|| governor.snapshot().compute_waiting == 0).await,
                "queue slot returned"
            );
            let next = gate_compute(&governor, far_deadline(), |_| "admitted");
            // The next job sits in the queue before the holder leaves.
            // A free permit skips the queue.
            assert!(
                yield_until(|| governor.snapshot().compute_waiting == 1).await,
                "the next job waits in the queue"
            );
            release_tx.send(()).expect("holder waiting");
            wait_for_worker("the holder job to finish", holder)
                .await
                .expect("holder task")
                .expect("holder ran");
            assert_eq!(finish_gated(next).await, Ok("admitted"));
            assert_eq!(governor.snapshot().compute_active, 0);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn panicking_workers_release_their_permit() {
        let governor = governor(1, 1);
        block_on_hang_guard(paused_runtime(), async {
            let result = finish_gated(gate_compute(&governor, far_deadline(), |_| -> u8 {
                panic!("deterministic worker failure")
            }))
            .await;
            assert_eq!(
                result,
                Err(WorkError::Panicked {
                    lane: WorkLane::Compute
                })
            );
            assert_eq!(governor.snapshot().compute_active, 0);
            assert_eq!(
                finish_gated(gate_fetch(&governor, far_deadline(), |_| 7)).await,
                Ok(7)
            );
        });
    }
}

/// Clones retain one admitted slot. They never admit another operation.
#[invariant(permit.num_permits() == 1)]
#[derive(Debug, Clone)]
pub(crate) struct WorkLease {
    permit: Arc<OwnedSemaphorePermit>,
}

#[invariant(true)]
struct CompletedWork<T> {
    value: T,
    _lease: WorkLease,
}

/// A finished admitted job's value, with the slot and the admission that it
/// belongs to.
///
/// Fields drop in declaration order. The value can own memory that the
/// admission's account charged, so it drops first. The admission drops last,
/// and when it is the last owner, it takes the final memory sample. A caller
/// that took the value keeps its own context, so the admission does not end
/// here.
#[invariant(true)]
struct AdmittedCompletion<T> {
    value: T,
    _lease: WorkLease,
    _admission: std::sync::Arc<crate::execution::AdmissionCancellation>,
}

/// Record how long after `deadline` a cancelled worker released its permit.
///
/// Set `JBOTCI_WORK_TRACE` to print one line. The permit drops when the
/// worker closure returns, which is where this is called. The variable is
/// off unless a measurement run sets it, so production stays quiet.
#[requires(true)]
#[ensures(true)]
fn trace_permit_release(cancellation: &jbotci_interrupt::CancellationToken, deadline: Instant) {
    if cancellation.is_cancelled() && std::env::var_os("JBOTCI_WORK_TRACE").is_some() {
        let late = Instant::now().saturating_duration_since(deadline);
        eprintln!(
            "jbotci work trace: permit release {} ms after deadline",
            late.as_millis()
        );
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|error| matches!(error, WorkError::MemoryLimit { .. } | WorkError::TimedOut { .. })))]
fn admission_error(account: &crate::memory::BudgetAccount) -> Option<WorkError> {
    match account.stop().reason() {
        crate::stop::AdmissionStop::Memory | crate::stop::AdmissionStop::Deadline => {
            Some(account.stop_error(WorkLane::Compute))
        }
        crate::stop::AdmissionStop::Running | crate::stop::AdmissionStop::Finished => None,
    }
}

#[requires(true)]
#[ensures(matches!(ret, WorkError::MemoryLimit { .. } | WorkError::TimedOut { .. }))]
fn stop_at_deadline(
    cancellation: &jbotci_interrupt::CancellationSource,
    account: &crate::memory::BudgetAccount,
) -> WorkError {
    let stop = account.stop();
    let _ = stop.try_stop(stop.admission_id(), crate::stop::AdmissionStop::Deadline);
    cancellation.cancel();
    match account.stop().reason() {
        crate::stop::AdmissionStop::Memory | crate::stop::AdmissionStop::Deadline => {
            account.stop_error(WorkLane::Compute)
        }
        crate::stop::AdmissionStop::Running | crate::stop::AdmissionStop::Finished => {
            WorkError::TimedOut {
                lane: WorkLane::Compute,
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn seal_admitted(
    account: &crate::memory::BudgetAccount,
    deadline: Instant,
    cancellation: &jbotci_interrupt::CancellationSource,
) -> Result<(), WorkError> {
    if let Some(error) = admission_error(account) {
        return Err(error);
    }
    if Instant::now() >= deadline {
        return Err(stop_at_deadline(cancellation, account));
    }
    let stop = account.stop();
    stop.finish(stop.admission_id(), true, true).map_err(|_| {
        admission_error(account).unwrap_or(WorkError::Panicked {
            lane: WorkLane::Compute,
        })
    })
}

#[requires(true)]
#[ensures(true)]
pub(crate) async fn run_admitted<T, F>(
    lease: WorkLease,
    deadline: Instant,
    cancellation: &std::sync::Arc<crate::execution::AdmissionCancellation>,
    account: std::sync::Arc<crate::memory::BudgetAccount>,
    seal: bool,
    job: F,
) -> Result<T, WorkError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    if let Some(error) = admission_error(&account) {
        return Err(error);
    }
    if account.stop().reason() == crate::stop::AdmissionStop::Finished {
        return Err(WorkError::Panicked {
            lane: WorkLane::Compute,
        });
    }
    if Instant::now() >= deadline {
        return Err(stop_at_deadline(&cancellation.source, &account));
    }
    let token = cancellation.source.token();
    let flag = cancellation.source.clone();
    let cancellation_owner = std::sync::Arc::clone(cancellation);
    let worker_account = std::sync::Arc::clone(&account);
    let failure_context = crate::failure::current();
    let handle = tokio::task::spawn_blocking(move || {
        crate::failure::in_worker(failure_context, move || {
            // Locals drop in reverse declaration order, and they drop before the
            // closure's other captures. The admission is declared first, so a job
            // that does not run drops its captures, and the slot is released,
            // before the admission can take the final sample.
            let admission = cancellation_owner;
            let lease = lease;
            let job = job;
            if admission_error(&worker_account).is_some() {
                return None;
            }
            if Instant::now() >= deadline {
                let _ = stop_at_deadline(&flag, &worker_account);
                return None;
            }
            let value = crate::memory::with_budget_scope(worker_account, job);
            trace_permit_release(&token, deadline);
            Some(AdmittedCompletion {
                value,
                _lease: lease,
                _admission: admission,
            })
        })
    });
    match tokio::time::timeout_at(deadline, handle).await {
        Ok(Ok(Some(completed))) if Instant::now() < deadline => {
            if let Some(error) = admission_error(&account) {
                return Err(error);
            }
            if seal {
                return seal_admitted(&account, deadline, &cancellation.source)
                    .map(|()| completed.value);
            }
            Ok(completed.value)
        }
        Ok(Ok(Some(_completed))) => Err(stop_at_deadline(&cancellation.source, &account)),
        Ok(Ok(None)) => Err(admission_error(&account).unwrap_or(WorkError::TimedOut {
            lane: WorkLane::Compute,
        })),
        Ok(Err(error)) => {
            if let Some(error) = admission_error(&account) {
                return Err(error);
            }
            if !error.is_panic() {
                crate::failure::log(
                    crate::failure::current(),
                    crate::failure::Cause::WorkerLost,
                    None,
                );
            }
            Err(WorkError::Panicked {
                lane: WorkLane::Compute,
            })
        }
        Err(_) => Err(stop_at_deadline(&cancellation.source, &account)),
    }
}

/// Encode an already-canonical refusal outside the spent admission account.
/// The closure cannot run a tool or inspect provisional output.
#[requires(true)]
#[ensures(true)]
pub(crate) async fn run_canonical_refusal<T, F>(
    lease: WorkLease,
    deadline: Instant,
    expiry: WorkError,
    job: F,
) -> Result<T, WorkError>
where
    T: Send + 'static,
    F: FnOnce() -> T + Send + 'static,
{
    if Instant::now() >= deadline {
        return Err(expiry);
    }
    let failure_context = crate::failure::current();
    let handle = tokio::task::spawn_blocking(move || {
        crate::failure::in_worker(failure_context, move || CompletedWork {
            value: job(),
            _lease: lease,
        })
    });
    match tokio::time::timeout_at(deadline, handle).await {
        Ok(Ok(completed)) if Instant::now() < deadline => Ok(completed.value),
        Ok(Ok(_)) | Err(_) => Err(expiry),
        Ok(Err(error)) => {
            if !error.is_panic() {
                crate::failure::log(
                    crate::failure::current(),
                    crate::failure::Cause::WorkerLost,
                    None,
                );
            }
            Err(WorkError::Panicked {
                lane: WorkLane::Compute,
            })
        }
    }
}
