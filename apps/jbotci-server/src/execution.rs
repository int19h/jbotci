//! Admission and operation context shared by server adapters.
use crate::error::ServerErrorCode;
use crate::policy::ServerPolicy;
use crate::work::{WorkError, WorkGovernor, WorkLease, run_admitted};
use bityzba::{contract_trait, invariant, new, requires};
use jbotci_interrupt::Clock;
use std::sync::Arc;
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

#[invariant(governor.limits() == policy.work)]
#[derive(Debug)]
pub(crate) struct ServerExecution {
    pub(crate) policy: ServerPolicy,
    pub(crate) governor: Arc<WorkGovernor>,
}
impl ServerExecution {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(policy: ServerPolicy) -> Arc<Self> {
        Arc::new(new!(ServerExecution {
            governor: Arc::new(WorkGovernor::new(policy.work)),
            policy,
        }))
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
        // One flag for every job under this admission. The sleeper sets it
        // when `deadline` passes. The last clone of the context aborts the
        // sleeper; dropping it does not clear or set the flag.
        let source = jbotci_interrupt::CancellationSource::new();
        let sleeper_source = source.clone();
        let sleeper = tokio::spawn(async move {
            tokio::time::sleep_until(deadline).await;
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
            cancellation: Arc::new(AdmissionCancellation { source, sleeper }),
        }))
    }
}

/// The owner of one admission's cancellation flag, and the task that sets it.
#[invariant(true)]
#[derive(Debug)]
struct AdmissionCancellation {
    source: jbotci_interrupt::CancellationSource,
    sleeper: tokio::task::JoinHandle<()>,
}

impl Drop for AdmissionCancellation {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        // Abort only the wait. A flag that was already set stays set, and a
        // flag that is still clear stays clear: a finished admission must not
        // cancel a token a caller copied out.
        self.sleeper.abort();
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
    /// The flag this admission's jobs check. It stays clear until the deadline.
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
    pub(crate) async fn run<T, F>(&self, job: F) -> Result<T, WorkError>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send + 'static,
    {
        run_admitted(
            self.lease.clone(),
            self.deadline,
            self.cancellation_source(),
            job,
        )
        .await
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
    let body = match context {
        Some(context) => owned_body(code.message().as_bytes().to_vec(), Some(context)),
        None => axum::body::Body::from(code.message()),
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
    Output(jbotci_output::budget::OutputPiece),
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
        || ServerErrorCode::ALL.iter().any(|code| code.message().as_bytes() == storage.as_bytes())
}))]
struct ResponseBytes {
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
        || ServerErrorCode::ALL.iter().any(|code| code.message().as_bytes() == bytes.as_slice())
}))]
#[ensures(true)]
pub(crate) fn owned_body(bytes: Vec<u8>, context: Option<AdmittedWorkContext>) -> axum::body::Body {
    axum::body::Body::from(axum::body::Bytes::from_owner(new!(ResponseBytes {
        storage: ResponseStorage::Bytes(bytes),
        context,
    })))
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn owned_output(
    output: jbotci_output::budget::OutputPiece,
    context: Option<AdmittedWorkContext>,
) -> axum::body::Body {
    axum::body::Body::from(axum::body::Bytes::from_owner(new!(ResponseBytes {
        storage: ResponseStorage::Output(output),
        context,
    })))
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
                eprintln!("JSON response encoding failed: {error}");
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
#[ensures(!ret.is_empty())]
pub(crate) fn operation_error_message(code: ServerErrorCode) -> &'static str {
    code.message()
}

#[requires(true)]
#[ensures(true)]
pub(crate) async fn operation_error_response(
    error: anyhow::Error,
    context: AdmittedWorkContext,
) -> axum::response::Response {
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
        .run(move || jbotci_output::budget::bounded_format(format_args!("{error}"), limit))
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
        .run(move || json_response(status, &value, &owner.execution.policy, Some(owner.clone())))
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
            wait_for_worker(started_rx).await.unwrap();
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
    fn dropping_an_admitted_caller_keeps_its_running_worker_in_the_slot() {
        use crate::work::paused_blocking::{
            block_on_hang_guard, drain_blocking_thread, paused_runtime, wait_for_worker,
        };

        block_on_hang_guard(paused_runtime(), async {
            let execution = ServerExecution::new(ServerPolicy::default());
            let context = execution.admit(None).await.unwrap();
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
            wait_for_worker(started_rx).await.unwrap();
            caller.abort();
            let _ = caller.await;
            assert_eq!(execution.governor.snapshot().compute_active, 1);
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
