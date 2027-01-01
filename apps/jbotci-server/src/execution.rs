//! Admission and operation context shared by server adapters.
use crate::error::ServerErrorCode;
use crate::memory::BudgetAccount;
use crate::policy::ServerPolicy;
use crate::stop::{AdmissionStop, AdmissionStopState};
use crate::work::{WorkError, WorkGovernor, WorkLease, run_admitted, seal_admitted};
use bityzba::{contract_trait, invariant, new, requires};
use jbotci_interrupt::Clock;
use std::num::NonZeroU64;
use std::sync::Arc;
use std::sync::atomic::{AtomicU64, Ordering};
use tokio::time::Instant;

/// A clock that samples the runtime that set the deadline.
#[invariant(true)]
#[derive(Debug, Clone)]
pub(crate) struct TokioClock(tokio::runtime::Handle);

impl TokioClock {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn capture() -> Self {
        Self(tokio::runtime::Handle::current())
    }
}

#[contract_trait]
impl Clock for TokioClock {
    fn now(&self) -> std::time::Instant {
        let _runtime = self.0.enter();
        Instant::now().into_std()
    }
}

static NEXT_ADMISSION_ID: AtomicU64 = AtomicU64::new(1);

#[requires(true)]
#[ensures(ret.is_none_or(|id| id.get() > 0))]
fn next_admission_id() -> Option<NonZeroU64> {
    NEXT_ADMISSION_ID
        .try_update(Ordering::AcqRel, Ordering::Acquire, |id| id.checked_add(1))
        .ok()
        .and_then(NonZeroU64::new)
}

#[cfg(not(feature = "memory_probe"))]
pub type FinalSample = ();

#[cfg(feature = "memory_probe")]
#[invariant(::Finished(_) => true)]
#[invariant(::WriterActive => true)]
#[invariant(::ScopeActive => true)]
#[invariant(::Unfinished => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FinalSample {
    Finished(crate::memory::MemoryUsage),
    WriterActive,
    ScopeActive,
    Unfinished,
}

#[cfg(not(feature = "memory_probe"))]
type ProbeRegistry = ();

#[cfg(feature = "memory_probe")]
#[invariant(::Waiting(_) => true)]
#[invariant(::Complete(_) => true)]
#[derive(Debug)]
enum ProbeAdmission {
    Waiting(tokio::sync::oneshot::Receiver<FinalSample>),
    Complete(FinalSample),
}

#[cfg(feature = "memory_probe")]
#[invariant(true)]
#[derive(Debug, Default)]
struct ProbeRegistry {
    admissions: std::sync::Mutex<Vec<ProbeAdmission>>,
    collecting: tokio::sync::Mutex<()>,
    enabled: std::sync::atomic::AtomicBool,
}

#[cfg(feature = "memory_probe")]
impl ProbeRegistry {
    #[requires(true)]
    #[ensures(true)]
    fn enable(&self) {
        self.enabled
            .store(true, std::sync::atomic::Ordering::Relaxed);
    }

    #[requires(true)]
    #[ensures(true)]
    fn enabled(&self) -> bool {
        self.enabled.load(std::sync::atomic::Ordering::Relaxed)
    }

    #[requires(true)]
    #[ensures(true)]
    fn add(&self, receiver: tokio::sync::oneshot::Receiver<FinalSample>) {
        self.admissions
            .lock()
            .unwrap()
            .push(ProbeAdmission::Waiting(receiver));
    }

    #[requires(true)]
    #[ensures(true)]
    fn take(&self) -> Vec<ProbeAdmission> {
        std::mem::take(&mut *self.admissions.lock().unwrap())
    }

    #[requires(true)]
    #[ensures(true)]
    fn restore(&self, mut retained: Vec<ProbeAdmission>) {
        let mut admissions = self.admissions.lock().unwrap();
        retained.append(&mut admissions);
        *admissions = retained;
    }
}

#[cfg(feature = "memory_probe")]
#[invariant(true)]
#[derive(Debug)]
struct ProbeBatch<'a> {
    registry: &'a ProbeRegistry,
    current: Option<ProbeAdmission>,
    waiting: std::collections::VecDeque<ProbeAdmission>,
    unfinished: Vec<ProbeAdmission>,
    terminal: Vec<FinalSample>,
    expired: Vec<FinalSample>,
}

#[cfg(feature = "memory_probe")]
impl<'a> ProbeBatch<'a> {
    #[requires(true)]
    #[ensures(true)]
    fn new(registry: &'a ProbeRegistry) -> Self {
        Self {
            registry,
            current: None,
            waiting: registry.take().into(),
            unfinished: Vec::new(),
            terminal: Vec::new(),
            expired: Vec::new(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(mut self) -> Vec<FinalSample> {
        self.terminal.append(&mut self.expired);
        let completed = std::mem::take(&mut self.terminal);
        drop(self);
        completed
    }
}

#[cfg(feature = "memory_probe")]
impl Drop for ProbeBatch<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let mut retained = Vec::new();
        retained.extend(self.current.take());
        retained.extend(self.waiting.drain(..));
        retained.extend(self.unfinished.drain(..));
        retained.extend(self.terminal.drain(..).map(ProbeAdmission::Complete));
        self.registry.restore(retained);
    }
}

#[cfg(feature = "memory_probe")]
#[doc(hidden)]
#[invariant(true)]
#[derive(Debug)]
pub struct MemoryProbe {
    execution: Arc<ServerExecution>,
}

#[cfg(feature = "memory_probe")]
impl MemoryProbe {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(execution: Arc<ServerExecution>) -> Self {
        execution.probe.enable();
        Self { execution }
    }

    #[doc(hidden)]
    #[requires(true)]
    #[ensures(true)]
    pub fn channel_for_test(&self) -> tokio::sync::oneshot::Sender<FinalSample> {
        let (sender, receiver) = tokio::sync::oneshot::channel();
        self.execution.probe.add(receiver);
        sender
    }

    /// Return one terminal result for each admission that no earlier call finished.
    /// An unfinished admission stays in the list for a later call.
    #[requires(true)]
    #[ensures(true)]
    pub async fn finish(&self, wait: std::time::Duration) -> Vec<FinalSample> {
        let _collecting = self.execution.probe.collecting.lock().await;
        let mut batch = ProbeBatch::new(&self.execution.probe);
        loop {
            batch.current = batch.waiting.pop_front();
            let Some(admission) = batch.current.as_mut() else {
                break;
            };
            let receiver = match admission {
                ProbeAdmission::Complete(sample) => {
                    batch.terminal.push(*sample);
                    batch.current = None;
                    continue;
                }
                ProbeAdmission::Waiting(receiver) => receiver,
            };
            let expired = match tokio::time::timeout(wait, receiver).await {
                Ok(Ok(sample)) => {
                    batch.terminal.push(sample);
                    false
                }
                Ok(Err(_)) => {
                    batch.terminal.push(FinalSample::Unfinished);
                    false
                }
                Err(_) => {
                    batch.expired.push(FinalSample::Unfinished);
                    true
                }
            };
            let admission = batch.current.take().unwrap();
            if expired {
                batch.unfinished.push(admission);
            }
        }
        batch.finish()
    }
}

#[invariant(governor.limits() == policy.work)]
#[derive(Debug)]
pub(crate) struct ServerExecution {
    pub(crate) policy: ServerPolicy,
    pub(crate) governor: Arc<WorkGovernor>,
    probe: ProbeRegistry,
}
impl ServerExecution {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(policy: ServerPolicy) -> Arc<Self> {
        Arc::new(new!(ServerExecution {
            governor: Arc::new(WorkGovernor::new(policy.work)),
            policy,
            probe: ProbeRegistry::default(),
        }))
    }

    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new_with_probe(policy: ServerPolicy) -> Arc<Self> {
        let execution = Self::new(policy);
        execution.probe.enable();
        execution
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn deadline(&self, earlier: Option<Instant>) -> Result<Instant, WorkError> {
        let configured =
            Instant::now()
                .checked_add(self.policy.deadline)
                .ok_or(WorkError::Panicked {
                    lane: crate::work::WorkLane::Compute,
                })?;
        Ok(earlier.map_or(configured, |earlier| earlier.min(configured)))
    }
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn admit(
        self: &Arc<Self>,
        earlier: Option<Instant>,
    ) -> Result<AdmittedWorkContext, WorkError> {
        let clock = TokioClock::capture();
        let deadline = self.deadline(earlier)?;
        let lease = self.governor.acquire_compute(deadline).await?;
        let admission_id = next_admission_id().ok_or(WorkError::Panicked {
            lane: crate::work::WorkLane::Compute,
        })?;
        let source = jbotci_interrupt::CancellationSource::new();
        let stop = Arc::new(AdmissionStopState::new(admission_id));
        let account = Arc::new(BudgetAccount::for_admission(
            self.policy.request_memory_bytes,
            Arc::clone(&stop),
            source.clone(),
        ));
        #[cfg(feature = "memory_probe")]
        let final_sample = if self.probe.enabled() {
            let (sender, receiver) = tokio::sync::oneshot::channel();
            self.probe.add(receiver);
            Some(sender)
        } else {
            None
        };
        let sleeper_source = source.clone();
        let sleeper_stop = Arc::clone(&stop);
        let sleeper = tokio::spawn(async move {
            tokio::time::sleep_until(deadline).await;
            let _ = sleeper_stop.try_stop(admission_id, AdmissionStop::Deadline);
            sleeper_source.cancel();
        });
        let limits = jbotci_output::budget::RenderLimits::new(
            jbotci_output::budget::ByteLimit::new(self.policy.text_bytes)
                .expect("validated text limit"),
            jbotci_output::budget::ByteLimit::new(self.policy.response_bytes)
                .expect("validated response limit"),
        );
        let output = jbotci_output::budget::RequestOutput::new(
            limits,
            jbotci_output::budget::ByteLimit::new(self.policy.response_bytes)
                .expect("validated response limit"),
        );
        Ok(new!(AdmittedWorkContext {
            execution: Arc::clone(self),
            output,
            lease,
            deadline,
            clock,
            cancellation: Arc::new(AdmissionCancellation {
                source,
                sleeper,
                stop,
                account,
                #[cfg(feature = "memory_probe")]
                final_sample,
                #[cfg(not(feature = "memory_probe"))]
                final_sample: None,
            }),
        }))
    }
}

/// The owner of one admission's cancellation flag, and the task that sets it.
#[invariant(true)]
#[derive(Debug)]
pub(crate) struct AdmissionCancellation {
    pub(crate) source: jbotci_interrupt::CancellationSource,
    sleeper: tokio::task::JoinHandle<()>,
    stop: Arc<AdmissionStopState>,
    account: Arc<BudgetAccount>,
    #[cfg_attr(not(feature = "memory_probe"), allow(dead_code))]
    final_sample: Option<tokio::sync::oneshot::Sender<FinalSample>>,
}

impl Drop for AdmissionCancellation {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.sleeper.abort();
        #[cfg(feature = "memory_probe")]
        if let Some(sender) = self.final_sample.take() {
            let sample = if self.account.scope_is_active_for_probe() {
                FinalSample::ScopeActive
            } else if let Some(usage) = self.account.snapshot() {
                FinalSample::Finished(usage)
            } else {
                FinalSample::WriterActive
            };
            let _ = sender.send(sample);
        }
    }
}

#[invariant(execution.governor.owns_compute(lease))]
#[derive(Debug, Clone)]
pub(crate) struct AdmittedWorkContext {
    pub(crate) execution: Arc<ServerExecution>,
    pub(crate) output: jbotci_output::budget::RequestOutput,
    pub(crate) lease: WorkLease,
    pub(crate) deadline: Instant,
    pub(crate) clock: TokioClock,
    cancellation: Arc<AdmissionCancellation>,
}
impl AdmittedWorkContext {
    /// The flag this admission's jobs check. It stays clear until memory or the deadline stops it.
    #[requires(true)]
    #[ensures(!ret.is_cancelled_uninstrumented() || self.cancellation.source.is_cancelled())]
    pub(crate) fn token(&self) -> jbotci_interrupt::CancellationToken {
        self.cancellation.source.token()
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn cancellation_source(&self) -> &jbotci_interrupt::CancellationSource {
        &self.cancellation.source
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn memory_account(&self) -> Arc<BudgetAccount> {
        Arc::clone(&self.cancellation.account)
    }

    #[requires(true)]
    #[ensures(ret.is_none_or(|stop| matches!(stop, AdmissionStop::Memory | AdmissionStop::Deadline)))]
    pub(crate) fn stop_reason(&self) -> Option<AdmissionStop> {
        match self.cancellation.stop.reason() {
            stop @ (AdmissionStop::Memory | AdmissionStop::Deadline) => Some(stop),
            AdmissionStop::Running | AdmissionStop::Finished => None,
        }
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|error| matches!(error, WorkError::MemoryLimit { .. } | WorkError::TimedOut { .. })))]
    pub(crate) fn cancellation_error(&self) -> Option<WorkError> {
        self.cancellation_error_for(crate::work::WorkLane::Compute)
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|error| matches!(error, WorkError::MemoryLimit { .. } | WorkError::TimedOut { .. })))]
    pub(crate) fn cancellation_error_for(&self, lane: crate::work::WorkLane) -> Option<WorkError> {
        self.stop_reason()
            .map(|stop| stop.cancellation_work_error(lane))
    }

    #[requires(true)]
    #[ensures(matches!(ret, WorkError::MemoryLimit { .. } | WorkError::TimedOut { .. }))]
    pub(crate) fn stop_at_deadline(&self, lane: crate::work::WorkLane) -> WorkError {
        let stop = &self.cancellation.stop;
        let _ = stop.try_stop(stop.admission_id(), AdmissionStop::Deadline);
        self.cancellation.source.cancel();
        self.cancellation_error_for(lane)
            .unwrap_or(WorkError::TimedOut { lane })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn run<T, F>(&self, job: F) -> Result<T, WorkError>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        run_admitted(
            self.lease.clone(),
            self.deadline,
            &self.cancellation,
            self.memory_account(),
            false,
            job,
        )
        .await
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn run_final<T, F>(&self, job: F) -> Result<T, WorkError>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        run_admitted(
            self.lease.clone(),
            self.deadline,
            &self.cancellation,
            self.memory_account(),
            true,
            job,
        )
        .await
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn run_final_result<T, E, F>(&self, job: F) -> Result<Result<T, E>, WorkError>
    where
        T: Send + 'static,
        E: Send + 'static,
        F: FnOnce() -> Result<T, E> + Send + 'static,
    {
        let result = self.run(job).await?;
        if result.is_ok() {
            seal_admitted(
                &self.memory_account(),
                self.deadline,
                self.cancellation_source(),
            )?;
        }
        Ok(result)
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn work_error_code(error: &WorkError) -> ServerErrorCode {
    ServerErrorCode::from(error)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn work_error_response(error: WorkError) -> axum::response::Response {
    response_for_code(ServerErrorCode::from(&error), None)
}

#[requires(true)]
#[ensures(true)]
fn response_for_code(
    code: ServerErrorCode,
    context: Option<AdmittedWorkContext>,
) -> axum::response::Response {
    let failure_message = (code == ServerErrorCode::Failed).then(|| {
        let failure = crate::failure::current();
        crate::failure::log(failure.clone(), crate::failure::Cause::WorkerLost, None);
        crate::failure::failure_text(failure.reference())
    });
    let message = failure_message.as_deref().unwrap_or_else(|| code.message());
    let body = match context {
        Some(context) => owned_body(message.as_bytes().to_vec(), Some(context)),
        None => axum::body::Body::from(message.to_owned()),
    };
    axum::http::Response::builder()
        .status(code.status())
        .header("x-jbotci-error", code.as_str())
        .header("content-type", "text/plain; charset=utf-8")
        .extension(code)
        .body(body)
        .expect("fixed error response")
}

#[invariant(::Bytes(_) => true)]
#[invariant(::Output(_) => true)]
enum ResponseStorage {
    Bytes(Vec<u8>),
    Output(jbotci_output::budget::JsonOutput),
}

impl ResponseStorage {
    #[requires(true)]
    #[ensures(true)]
    fn as_bytes(&self) -> &[u8] {
        match self {
            Self::Bytes(bytes) => bytes,
            Self::Output(output) => output.as_bytes(),
        }
    }
}

#[invariant(context.as_ref().is_none_or(|context| {
    storage.as_bytes().len() <= context.execution.policy.response_bytes
        || is_canonical_refusal(storage.as_bytes())
}))]
struct ResponseBytes {
    // Fields drop in this order: the charged storage is freed before the
    // context can end the admission and take its final sample.
    storage: ResponseStorage,
    context: Option<AdmittedWorkContext>,
}
impl AsRef<[u8]> for ResponseBytes {
    #[requires(true)]
    #[ensures(ret.len() == self.storage.as_bytes().len())]
    fn as_ref(&self) -> &[u8] {
        self.storage.as_bytes()
    }
}

#[requires(context.as_ref().is_none_or(|context| {
    bytes.len() <= context.execution.policy.response_bytes
        || is_canonical_refusal(bytes.as_slice())
}))]
#[ensures(true)]
pub(crate) fn owned_body(bytes: Vec<u8>, context: Option<AdmittedWorkContext>) -> axum::body::Body {
    owned_response_body(new!(ResponseBytes {
        storage: ResponseStorage::Bytes(bytes),
        context,
    }))
}

#[requires(true)]
#[ensures(true)]
fn is_canonical_refusal(bytes: &[u8]) -> bool {
    ServerErrorCode::ALL
        .iter()
        .any(|code| code.message().as_bytes() == bytes)
        || bytes
            .strip_prefix(b"The operation failed. Reference: ")
            .and_then(|tail| tail.strip_suffix(b"."))
            .is_some_and(|reference| {
                reference.len() == 8
                    && reference
                        .iter()
                        .all(|byte| crate::failure::REFERENCE_ALPHABET.contains(byte))
            })
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn owned_output(
    output: jbotci_output::budget::JsonOutput,
    context: Option<AdmittedWorkContext>,
) -> axum::body::Body {
    owned_response_body(new!(ResponseBytes {
        storage: ResponseStorage::Output(output),
        context,
    }))
}

/// Wrap response bytes in a body. The bytes can own the admission.
///
/// `Bytes::from_owner` moves `bytes` into an allocation of its own, and
/// `Body::from` boxes that value again. Each of these allocations can hold
/// the last context. It ends the admission when it drops, and only then is it
/// freed. So both are made outside the request account: the account takes
/// its final sample when the admission ends, and a finished request must own
/// no live bytes (#1335). The storage inside stays charged and is freed
/// before the context.
#[requires(true)]
#[ensures(true)]
fn owned_response_body(bytes: ResponseBytes) -> axum::body::Body {
    crate::memory::outside_budget_scope(|| {
        axum::body::Body::from(axum::body::Bytes::from_owner(bytes))
    })
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn json_response<T: serde::Serialize>(
    status: axum::http::StatusCode,
    value: &T,
    policy: &ServerPolicy,
    context: Option<AdmittedWorkContext>,
) -> axum::response::Response {
    use axum::http::Response;
    let limit =
        jbotci_output::budget::ByteLimit::new(policy.response_bytes).expect("validated policy");
    let request = context.as_ref().map_or_else(
        || {
            jbotci_output::budget::RequestOutput::new(
                jbotci_output::budget::RenderLimits::new(
                    jbotci_output::budget::ByteLimit::new(policy.text_bytes)
                        .expect("validated text limit"),
                    limit,
                ),
                limit,
            )
        },
        |context| context.output.clone(),
    );
    match jbotci_output::budget::bounded_json_with_text_budget_in_request(value, &request) {
        Ok(output) => Response::builder()
            .status(status)
            .header("content-type", "application/json")
            .body(owned_output(output, context))
            .expect("JSON response"),
        Err(error) => {
            let code = if error.io_error_kind() == Some(std::io::ErrorKind::FileTooLarge) {
                ServerErrorCode::OutputLimit
            } else {
                crate::failure::log(
                    crate::failure::current(),
                    crate::failure::Cause::EncodingFailed,
                    None,
                );
                ServerErrorCode::Failed
            };
            response_for_code(code, context)
        }
    }
}

impl AdmittedWorkContext {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) async fn run_keeping<T, F>(
        &self,
        keepalive: Option<crate::work::WorkKeepalive>,
        job: F,
    ) -> Result<T, WorkError>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        self.run(move || {
            let _keepalive = keepalive;
            job()
        })
        .await
    }
}

/// Stable reasons for operation and output budget failures.
#[requires(true)]
#[ensures(true)]
pub(crate) fn operation_error_code(error: &anyhow::Error) -> Option<ServerErrorCode> {
    for cause in error.chain() {
        if let Some(error) = cause.downcast_ref::<WorkError>() {
            return Some(ServerErrorCode::from(error));
        }
        // A cancellation is the deadline, not a user error and not a crash.
        // The response stays the canonical deadline body and status.
        if cause
            .downcast_ref::<jbotci_interrupt::Interrupted>()
            .is_some()
            || cause
                .downcast_ref::<jbotci_web_core::WebComputeError>()
                .is_some_and(|error| error.is_interrupted())
            || cause
                .downcast_ref::<jbotci_output::OutputError>()
                .is_some_and(|error| matches!(error, jbotci_output::OutputError::Interrupted))
            || cause
                .downcast_ref::<jbotci_gentufa::GentufaExportError>()
                .is_some_and(|error| {
                    matches!(error, jbotci_gentufa::GentufaExportError::Interrupted)
                })
            || cause
                .downcast_ref::<jbotci_jvozba::JvozbaError>()
                .is_some_and(|error| matches!(error, jbotci_jvozba::JvozbaError::Interrupted))
            || cause
                .downcast_ref::<jbotci_gimfihi::GimfihiError>()
                .is_some_and(|error| matches!(error, jbotci_gimfihi::GimfihiError::Interrupted))
        {
            return Some(ServerErrorCode::Deadline);
        }
        if cause
            .downcast_ref::<jbotci_output::budget::OutputLimitError>()
            .is_some()
            || cause
                .downcast_ref::<std::io::Error>()
                .is_some_and(|error| error.kind() == std::io::ErrorKind::FileTooLarge)
            || cause
                .downcast_ref::<serde_json::Error>()
                .is_some_and(|error| {
                    error.io_error_kind() == Some(std::io::ErrorKind::FileTooLarge)
                })
            || cause
                .downcast_ref::<jbotci_output::OutputError>()
                .is_some_and(|error| matches!(error, jbotci_output::OutputError::Limit { .. }))
            || cause
                .downcast_ref::<jbotci_cll::CllError>()
                .is_some_and(|error| matches!(error, jbotci_cll::CllError::OutputLimit { .. }))
            || cause
                .downcast_ref::<jbotci_web_core::WebComputeError>()
                .is_some_and(|error| error.is_output_limit())
            || cause
                .downcast_ref::<jbotci_gentufa::GentufaExportError>()
                .is_some_and(|error| matches!(error, jbotci_gentufa::GentufaExportError::Limit(_)))
        {
            return Some(ServerErrorCode::OutputLimit);
        }
        if cause
            .downcast_ref::<crate::policy::RequestLimitError>()
            .is_some_and(|error| matches!(error, crate::policy::RequestLimitError::CompoundParts))
            || cause
                .downcast_ref::<jbotci_search::vlacku::DictionaryCardLimitError>()
                .is_some()
            || cause
                .downcast_ref::<jbotci_jvozba::JvozbaError>()
                .is_some_and(|error| {
                    matches!(error, jbotci_jvozba::JvozbaError::TooMuchWork { .. })
                })
        {
            return Some(ServerErrorCode::OperationLimit);
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
pub(crate) async fn operation_error_response(
    error: anyhow::Error,
    context: AdmittedWorkContext,
) -> axum::response::Response {
    if let Some(error) = context.cancellation_error() {
        return response_for_code(ServerErrorCode::from(&error), Some(context));
    }
    if let Some(code) = operation_error_code(&error) {
        return response_for_code(code, Some(context));
    }
    let limit = jbotci_output::budget::ByteLimit::new(
        context
            .execution
            .policy
            .text_bytes
            .min(context.execution.policy.response_bytes),
    )
    .expect("positive text and response limits");
    match context
        .run_final(move || jbotci_output::budget::bounded_format(format_args!("{error}"), limit))
        .await
    {
        Ok(Ok(message)) => axum::http::Response::builder()
            .status(axum::http::StatusCode::BAD_REQUEST)
            .header("content-type", "text/plain; charset=utf-8")
            .body(owned_body(message.into_bytes(), Some(context)))
            .expect("bounded operation error response"),
        Ok(Err(_)) => response_for_code(ServerErrorCode::OutputLimit, Some(context)),
        Err(error) => response_for_code(ServerErrorCode::from(&error), Some(context)),
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) async fn admitted_json_response<T: serde::Serialize + Send + 'static>(
    status: axum::http::StatusCode,
    value: T,
    context: AdmittedWorkContext,
) -> axum::response::Response {
    let owner = context.clone();
    match context
        .run_final(move || {
            json_response(status, &value, &owner.execution.policy, Some(owner.clone()))
        })
        .await
    {
        Ok(response) => response,
        Err(error) => work_error_response(error),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use axum::{body::to_bytes, http::StatusCode};
    use bityzba::data;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn json_quota_errors_keep_the_canonical_output_code_without_an_inner_cause() {
        let error = serde_json::Error::io(std::io::Error::from(std::io::ErrorKind::FileTooLarge));
        let error = anyhow::Error::new(error).context("JSON encoding failed");
        assert_eq!(
            operation_error_code(&error),
            Some(ServerErrorCode::OutputLimit)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_ready_normal_result_is_dropped_if_the_caller_resumes_after_its_deadline() {
        use crate::work::paused_blocking::{
            block_on_hang_guard, drain_blocking_thread, paused_runtime, wait_for_worker,
        };
        use std::{future::Future, task::Poll};

        block_on_hang_guard(paused_runtime(), async {
            let execution = ServerExecution::new(ServerPolicy::default());
            let context = execution.admit(None).await.unwrap();
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release, wait) = std::sync::mpsc::channel();
            let mut result = Box::pin(context.run(move || {
                started_tx.send(()).unwrap();
                wait.recv().unwrap();
                "late normal result"
            }));
            std::future::poll_fn(|cx| {
                assert!(result.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            wait_for_worker("the job to start", started_rx)
                .await
                .unwrap();
            release.send(()).unwrap();
            drain_blocking_thread().await;
            tokio::time::advance(execution.policy.deadline).await;
            assert!(matches!(result.await, Err(WorkError::TimedOut { .. })));
        });
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn json_responses_enforce_text_and_wire_boundaries_and_keep_the_lease() {
        let value = serde_json::json!({"text": "é\n"});
        let expected = serde_json::to_vec(&value).unwrap();
        let policy = ServerPolicy::default().with_data(data! {
            text_bytes: "é\n".len(), response_bytes: expected.len(),
        });
        let execution = ServerExecution::new(policy);
        let context = execution.admit(None).await.unwrap();
        let accounts = context.output.clone();
        let response = admitted_json_response(StatusCode::OK, value.clone(), context).await;
        assert_eq!(response.status(), StatusCode::OK);
        assert_eq!(execution.governor.snapshot().compute_active, 1);
        let bytes = to_bytes(response.into_body(), 4096).await.unwrap();
        assert_eq!(bytes.as_ref(), expected);
        assert_eq!(execution.governor.snapshot().compute_active, 1);
        assert_eq!(accounts.text().used(), "é\n".len());
        assert_eq!(accounts.response().used(), expected.len());
        assert!(accounts.capacity().current > 0);
        drop(bytes);
        assert_eq!(execution.governor.snapshot().compute_active, 0);
        assert_eq!(accounts.text().used(), 0);
        assert_eq!(accounts.response().used(), 0);
        assert_eq!(accounts.capacity().current, 0);
        for policy in [
            execution
                .policy
                .clone()
                .with_data(data! { text_bytes: "é\n".len() - 1 }),
            execution
                .policy
                .clone()
                .with_data(data! { response_bytes: expected.len() - 1 }),
        ] {
            let response = json_response(StatusCode::OK, &value, &policy, None);
            assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
            assert_eq!(
                response.headers()["x-jbotci-error"],
                "output_limit_exceeded"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dropping_an_admitted_caller_keeps_its_worker_and_deadline_owner_alive() {
        use crate::work::paused_blocking::{
            block_on_hang_guard, drain_blocking_thread, paused_runtime, wait_for_worker,
        };

        block_on_hang_guard(paused_runtime(), async {
            let execution = ServerExecution::new(ServerPolicy::default());
            let context = execution.admit(None).await.unwrap();
            let token = context.token();
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release_tx, release_rx) = std::sync::mpsc::channel();
            let caller = tokio::spawn(async move {
                context
                    .run(move || {
                        started_tx.send(()).unwrap();
                        release_rx.recv().unwrap();
                    })
                    .await
            });
            wait_for_worker("the job to start", started_rx)
                .await
                .unwrap();
            caller.abort();
            let _ = caller.await;
            assert_eq!(execution.governor.snapshot().compute_active, 1);
            tokio::time::advance(execution.policy.deadline).await;
            let mut deadline_fired = false;
            for _ in 0..100 {
                if token.is_cancelled_uninstrumented() {
                    deadline_fired = true;
                    break;
                }
                tokio::task::yield_now().await;
            }
            assert!(
                deadline_fired,
                "the dropped caller must not disarm the worker's deadline"
            );
            release_tx.send(()).unwrap();
            drain_blocking_thread().await;
            assert_eq!(execution.governor.snapshot().compute_active, 0);
        });
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn admitted_panics_release_capacity_and_expired_work_never_runs() {
        let execution = ServerExecution::new(ServerPolicy::default());
        let context = execution.admit(None).await.unwrap();
        assert!(matches!(
            context.run(|| panic!("local test panic")).await,
            Err(WorkError::Panicked { .. })
        ));
        assert_eq!(execution.governor.snapshot().compute_active, 1);
        let context = context.with_data(data! { deadline: Instant::now() });
        assert!(matches!(
            context.run(|| panic!("expired work ran")).await,
            Err(WorkError::TimedOut { .. })
        ));
        drop(context);
        assert_eq!(execution.governor.snapshot().compute_active, 0);
    }
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn operation_errors_use_both_text_and_wire_limits() {
        for (text_bytes, response_bytes, fits) in [(2, 2, true), (1, 2, false), (2, 1, false)] {
            let policy = ServerPolicy::default().with_data(data! {
                text_bytes: text_bytes, response_bytes: response_bytes,
            });
            let execution = ServerExecution::new(policy);
            let response = operation_error_response(
                anyhow::anyhow!("é"),
                execution.admit(None).await.unwrap(),
            )
            .await;
            if fits {
                assert_eq!(response.status(), StatusCode::BAD_REQUEST);
                assert_eq!(to_bytes(response.into_body(), 64).await.unwrap(), "é");
            } else {
                assert_eq!(response.status(), StatusCode::UNPROCESSABLE_ENTITY);
                assert_eq!(
                    response.headers()["x-jbotci-error"],
                    "output_limit_exceeded"
                );
                drop(response);
            }
            assert_eq!(execution.governor.snapshot().compute_active, 0);
        }
    }
}

#[cfg(test)]
mod memory_admission_tests {
    use super::*;
    use bityzba::data;

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn rest_memory_refusal_uses_the_canonical_status_header_and_text() {
        let response = work_error_response(WorkError::MemoryLimit {
            lane: crate::work::WorkLane::Compute,
        });
        assert_eq!(
            response.status(),
            axum::http::StatusCode::UNPROCESSABLE_ENTITY
        );
        assert_eq!(
            response.headers()["x-jbotci-error"],
            "memory_limit_exceeded"
        );
        assert_eq!(
            response.extensions().get::<ServerErrorCode>(),
            Some(&ServerErrorCode::MemoryLimit)
        );
        let body = axum::body::to_bytes(response.into_body(), 4096)
            .await
            .unwrap();
        assert_eq!(
            body.as_ref(),
            b"The operation exceeds the server memory limit."
        );
    }

    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn memory_crossing_discards_success_even_without_a_cancellation_poll() {
        let policy = ServerPolicy::default().with_data(data! {
            request_memory_bytes: std::num::NonZeroUsize::MIN,
        });
        let execution = ServerExecution::new(policy);
        let context = execution.admit(None).await.unwrap();
        let account = context.memory_account();
        assert_eq!(
            context
                .run(move || {
                    account.charge_for_test(2);
                    "provisional success"
                })
                .await,
            Err(WorkError::MemoryLimit {
                lane: crate::work::WorkLane::Compute
            })
        );
        assert_eq!(execution.governor.snapshot().compute_active, 1);
        let second = context.run(|| unreachable!("a stopped admission cannot run again"));
        assert_eq!(
            second.await,
            Err(WorkError::MemoryLimit {
                lane: crate::work::WorkLane::Compute
            })
        );
        drop(context);
        assert_eq!(execution.governor.snapshot().compute_active, 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn memory_wins_when_the_deadline_expires_during_cleanup() {
        use crate::work::paused_blocking::{
            block_on_hang_guard, drain_blocking_thread, paused_runtime, wait_for_worker,
        };
        use std::{future::Future, task::Poll};

        block_on_hang_guard(paused_runtime(), async {
            let policy = ServerPolicy::default().with_data(data! {
                request_memory_bytes: std::num::NonZeroUsize::MIN,
            });
            let execution = ServerExecution::new(policy);
            let context = execution.admit(None).await.unwrap();
            let account = context.memory_account();
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release, wait) = std::sync::mpsc::channel();
            let mut result = Box::pin(context.run(move || {
                account.charge_for_test(2);
                started_tx.send(()).unwrap();
                wait.recv().unwrap();
                "late memory result"
            }));
            std::future::poll_fn(|cx| {
                assert!(result.as_mut().poll(cx).is_pending());
                Poll::Ready(())
            })
            .await;
            wait_for_worker("the job to start", started_rx)
                .await
                .unwrap();
            tokio::time::advance(execution.policy.deadline).await;
            release.send(()).unwrap();
            drain_blocking_thread().await;
            assert_eq!(
                result.await,
                Err(WorkError::MemoryLimit {
                    lane: crate::work::WorkLane::Compute
                })
            );
        });
    }

    /// Memory that a test job charges to its admission's account. It releases
    /// the charge when it drops, as an owned allocation does under the
    /// counting allocator. Library tests do not install that allocator.
    #[cfg(feature = "memory_probe")]
    #[invariant(true)]
    #[derive(Debug)]
    struct ChargedValue {
        account: Arc<BudgetAccount>,
        bytes: usize,
    }

    #[cfg(feature = "memory_probe")]
    impl ChargedValue {
        #[requires(bytes > 0)]
        #[ensures(ret.bytes == bytes)]
        fn charge(account: Arc<BudgetAccount>, bytes: usize) -> Self {
            assert!(account.charge_for_test(bytes), "the test charge fits");
            Self { account, bytes }
        }
    }

    #[cfg(feature = "memory_probe")]
    impl Drop for ChargedValue {
        #[requires(true)]
        #[ensures(true)]
        fn drop(&mut self) {
            self.account.release_for_test(self.bytes);
        }
    }

    /// Poll `future` once, so that its blocking job is spawned before the
    /// test moves the paused clock.
    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    async fn poll_once<F: std::future::Future + Unpin>(future: &mut F) {
        use std::{pin::Pin, task::Poll};
        std::future::poll_fn(|cx| {
            assert!(Pin::new(&mut *future).poll(cx).is_pending());
            Poll::Ready(())
        })
        .await;
    }

    /// The one final sample of the only admission. It must be finished.
    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    async fn finished_usage(probe: &MemoryProbe) -> crate::memory::MemoryUsage {
        let samples = probe.finish(std::time::Duration::from_secs(1)).await;
        let [FinalSample::Finished(usage)] = samples.as_slice() else {
            panic!("expected one finished sample, got {samples:?}");
        };
        *usage
    }

    /// The caller times out and drops its context while the worker runs.
    /// The worker then returns an owned error. The error drops before the
    /// admission takes the final sample.
    #[cfg(feature = "memory_probe")]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_timed_out_worker_drops_its_owned_error_before_the_final_sample() {
        use crate::work::paused_blocking::{
            block_on_hang_guard, drain_blocking_thread, paused_runtime, wait_for_worker,
        };
        block_on_hang_guard(paused_runtime(), async {
            let execution = ServerExecution::new(ServerPolicy::default());
            let probe = MemoryProbe::new(Arc::clone(&execution));
            let context = execution.admit(None).await.unwrap();
            let account = context.memory_account();
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release, wait) = std::sync::mpsc::channel();
            let mut result = Box::pin(context.run_final_result(
                move || -> Result<(), ChargedValue> {
                    let working = ChargedValue::charge(Arc::clone(&account), 32);
                    started_tx.send(()).unwrap();
                    wait.recv().unwrap();
                    drop(working);
                    Err(ChargedValue::charge(account, 64))
                },
            ));
            poll_once(&mut result).await;
            wait_for_worker("the job to start", started_rx)
                .await
                .unwrap();
            tokio::time::advance(execution.policy.deadline).await;
            assert!(matches!(result.await, Err(WorkError::TimedOut { .. })));
            drop(context);
            assert_eq!(
                probe.finish(std::time::Duration::ZERO).await,
                [FinalSample::Unfinished]
            );
            release.send(()).unwrap();
            drain_blocking_thread().await;
            drain_blocking_thread().await;
            let usage = finished_usage(&probe).await;
            assert_eq!((usage.live, usage.peak), (0, 64));
        });
    }

    /// The caller drops its future and its context while the worker runs.
    /// The worker's successful value drops before the final sample.
    #[cfg(feature = "memory_probe")]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_abandoned_worker_drops_its_value_before_the_final_sample() {
        use crate::work::paused_blocking::{
            block_on_hang_guard, drain_blocking_thread, paused_runtime, wait_for_worker,
        };
        block_on_hang_guard(paused_runtime(), async {
            let execution = ServerExecution::new(ServerPolicy::default());
            let probe = MemoryProbe::new(Arc::clone(&execution));
            let context = execution.admit(None).await.unwrap();
            let account = context.memory_account();
            let (started_tx, started_rx) = tokio::sync::oneshot::channel();
            let (release, wait) = std::sync::mpsc::channel();
            let mut result = Box::pin(context.run_final(move || {
                started_tx.send(()).unwrap();
                wait.recv().unwrap();
                ChargedValue::charge(account, 64)
            }));
            poll_once(&mut result).await;
            wait_for_worker("the job to start", started_rx)
                .await
                .unwrap();
            drop(result);
            drop(context);
            assert_eq!(
                probe.finish(std::time::Duration::ZERO).await,
                [FinalSample::Unfinished]
            );
            release.send(()).unwrap();
            drain_blocking_thread().await;
            drain_blocking_thread().await;
            let usage = finished_usage(&probe).await;
            assert_eq!((usage.live, usage.peak), (0, 64));
        });
    }

    /// The deadline passes while the job waits for the only blocking thread.
    /// The job never runs, and its charged capture drops before the final
    /// sample.
    #[cfg(feature = "memory_probe")]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_queued_job_drops_its_capture_before_the_final_sample() {
        use crate::work::paused_blocking::{
            block_on_hang_guard, drain_blocking_thread, paused_runtime,
        };
        use std::sync::atomic::AtomicBool;
        block_on_hang_guard(paused_runtime(), async {
            let execution = ServerExecution::new(ServerPolicy::default());
            let probe = MemoryProbe::new(Arc::clone(&execution));
            let context = execution.admit(None).await.unwrap();
            let account = context.memory_account();
            let (unblock, blocked) = std::sync::mpsc::channel::<()>();
            // The runtime has one blocking thread, so the job queues behind
            // this task.
            let blocker = tokio::task::spawn_blocking(move || blocked.recv().unwrap());
            let capture = ChargedValue::charge(Arc::clone(&account), 32);
            let called = Arc::new(AtomicBool::new(false));
            let job_called = Arc::clone(&called);
            let mut result = Box::pin(context.run_keeping(None, move || {
                job_called.store(true, Ordering::SeqCst);
                drop(capture);
            }));
            poll_once(&mut result).await;
            tokio::time::advance(execution.policy.deadline).await;
            assert!(matches!(result.await, Err(WorkError::TimedOut { .. })));
            drop(context);
            assert_eq!(account.snapshot_for_test().live, 32);
            assert_eq!(
                probe.finish(std::time::Duration::ZERO).await,
                [FinalSample::Unfinished]
            );
            unblock.send(()).unwrap();
            blocker.await.unwrap();
            drain_blocking_thread().await;
            drain_blocking_thread().await;
            assert!(!called.load(Ordering::SeqCst), "the expired job never runs");
            let usage = finished_usage(&probe).await;
            assert_eq!((usage.live, usage.peak), (0, 32));
        });
    }

    /// The caller takes the value in time. The value keeps its charge until
    /// the caller drops it, and then the final sample finds nothing live.
    #[cfg(feature = "memory_probe")]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_value_taken_in_time_keeps_its_charge_until_the_caller_drops_it() {
        use crate::work::paused_blocking::{block_on_hang_guard, paused_runtime};
        block_on_hang_guard(paused_runtime(), async {
            let execution = ServerExecution::new(ServerPolicy::default());
            let probe = MemoryProbe::new(Arc::clone(&execution));
            let context = execution.admit(None).await.unwrap();
            let account = context.memory_account();
            let job_account = Arc::clone(&account);
            let value = context
                .run_final(move || ChargedValue::charge(job_account, 64))
                .await
                .expect("the job finishes in time");
            assert_eq!(value.bytes, 64);
            assert_eq!(account.snapshot_for_test().live, 64);
            drop(value);
            assert_eq!(account.snapshot_for_test().live, 0);
            drop(context);
            let usage = finished_usage(&probe).await;
            assert_eq!((usage.live, usage.peak), (0, 64));
        });
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn a_closed_final_sample_channel_reports_unfinished_once() {
        let execution = ServerExecution::new(ServerPolicy::default());
        let probe = MemoryProbe::new(Arc::clone(&execution));
        let (sender, receiver) = tokio::sync::oneshot::channel();
        execution.probe.add(receiver);
        drop(sender);
        assert_eq!(
            probe.finish(std::time::Duration::ZERO).await,
            [FinalSample::Unfinished]
        );
        assert!(probe.finish(std::time::Duration::ZERO).await.is_empty());
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn cancelling_collection_restores_ready_and_pending_samples() {
        use std::{future::Future, task::Poll};
        let execution = ServerExecution::new(ServerPolicy::default());
        let probe = MemoryProbe::new(Arc::clone(&execution));
        let ready = execution.admit(None).await.unwrap();
        drop(ready);
        let pending = execution.admit(None).await.unwrap();
        let mut collection = Box::pin(probe.finish(std::time::Duration::from_secs(10)));
        std::future::poll_fn(|context| {
            assert!(collection.as_mut().poll(context).is_pending());
            Poll::Ready(())
        })
        .await;
        drop(collection);
        let samples = probe.finish(std::time::Duration::ZERO).await;
        assert_eq!(samples.len(), 2, "{samples:?}");
        assert_eq!(
            samples
                .iter()
                .filter(|sample| matches!(sample, FinalSample::Finished(_)))
                .count(),
            1
        );
        assert_eq!(
            samples
                .iter()
                .filter(|sample| matches!(sample, FinalSample::Unfinished))
                .count(),
            1
        );
        drop(pending);
        let samples = probe.finish(std::time::Duration::from_secs(1)).await;
        assert_eq!(samples.len(), 1, "{samples:?}");
        assert!(matches!(samples[0], FinalSample::Finished(_)));
        assert!(probe.finish(std::time::Duration::ZERO).await.is_empty());
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn collection_merges_admissions_that_arrive_during_a_wait() {
        use std::{future::Future, task::Poll};
        let policy = ServerPolicy::default();
        let work = policy.work.with_data(data! { compute_workers: 2 });
        let execution = ServerExecution::new(policy.with_data(data! { work: work }));
        let probe = MemoryProbe::new(Arc::clone(&execution));
        let ready = execution.admit(None).await.unwrap();
        drop(ready);
        let pending = execution.admit(None).await.unwrap();
        let mut collection = Box::pin(probe.finish(std::time::Duration::from_secs(10)));
        std::future::poll_fn(|context| {
            assert!(collection.as_mut().poll(context).is_pending());
            Poll::Ready(())
        })
        .await;
        let arriving = execution.admit(None).await.unwrap();
        drop(arriving);
        drop(collection);
        let samples = probe.finish(std::time::Duration::ZERO).await;
        assert_eq!(samples.len(), 3, "{samples:?}");
        assert_eq!(
            samples
                .iter()
                .filter(|sample| matches!(sample, FinalSample::Finished(_)))
                .count(),
            2
        );
        assert_eq!(
            samples
                .iter()
                .filter(|sample| matches!(sample, FinalSample::Unfinished))
                .count(),
            1
        );
        drop(pending);
        let samples = probe.finish(std::time::Duration::from_secs(1)).await;
        assert_eq!(samples.len(), 1, "{samples:?}");
        assert!(matches!(samples[0], FinalSample::Finished(_)));
        assert!(probe.finish(std::time::Duration::ZERO).await.is_empty());
    }

    #[cfg(feature = "memory_probe")]
    #[requires(true)]
    #[ensures(true)]
    async fn expect_one_finished(probe: &MemoryProbe) {
        let samples = probe.finish(std::time::Duration::from_secs(1)).await;
        assert!(
            matches!(samples.as_slice(), [FinalSample::Finished(_)]),
            "expected one final sample, got {samples:?}"
        );
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn an_admission_can_end_in_any_way_and_still_reports_once() {
        let execution = ServerExecution::new(ServerPolicy::default());
        let probe = MemoryProbe::new(Arc::clone(&execution));

        let context = execution.admit(None).await.unwrap();
        drop(context);
        expect_one_finished(&probe).await;

        let context = execution.admit(None).await.unwrap();
        context.run(|| ()).await.unwrap();
        drop(context);
        expect_one_finished(&probe).await;

        let context = execution.admit(None).await.unwrap();
        let result = context
            .run_final_result(|| Err::<(), _>(WorkError::OutputLimit))
            .await
            .unwrap();
        assert!(matches!(result, Err(WorkError::OutputLimit)));
        drop(context);
        expect_one_finished(&probe).await;

        let context = execution.admit(None).await.unwrap();
        assert!(matches!(
            context.run(|| panic!("probe panic")).await,
            Err(WorkError::Panicked { .. })
        ));
        drop(context);
        expect_one_finished(&probe).await;

        let context = execution.admit(None).await.unwrap();
        let body = owned_body(Vec::new(), Some(context));
        drop(body);
        expect_one_finished(&probe).await;
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn a_scope_that_outlives_its_owners_is_reported() {
        let execution = ServerExecution::new(ServerPolicy::default());
        let probe = MemoryProbe::new(Arc::clone(&execution));
        let context = execution.admit(None).await.unwrap();
        let account = context.memory_account();
        let (started, wait_started) = std::sync::mpsc::channel();
        let (release, wait_release) = std::sync::mpsc::channel();
        let worker = std::thread::spawn(move || {
            crate::memory::with_budget_scope(account, || {
                started.send(()).unwrap();
                wait_release.recv().unwrap();
            });
        });
        wait_started.recv().unwrap();
        drop(context);
        assert_eq!(
            probe.finish(std::time::Duration::from_secs(1)).await,
            [FinalSample::ScopeActive]
        );
        release.send(()).unwrap();
        worker.join().unwrap();
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn an_execution_without_a_probe_registers_no_receivers() {
        let execution = ServerExecution::new(ServerPolicy::default());
        let context = execution.admit(None).await.unwrap();
        drop(context);
        assert!(execution.probe.take().is_empty());
    }

    #[cfg(feature = "memory_probe")]
    #[tokio::test]
    #[requires(true)]
    #[ensures(true)]
    async fn a_busy_refusal_has_no_sample() {
        let execution = ServerExecution::new(ServerPolicy::default());
        let probe = MemoryProbe::new(Arc::clone(&execution));
        let lease = execution
            .governor
            .acquire_compute(Instant::now() + execution.policy.deadline)
            .await
            .unwrap();
        let result = execution.admit(Some(Instant::now())).await;
        assert!(result.is_err());
        assert!(probe.finish(std::time::Duration::ZERO).await.is_empty());
        drop(lease);
    }
}
