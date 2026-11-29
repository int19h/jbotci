//! A shared record of stub handler failures.
//! `axum::serve` does not return a handler panic.
//! The catch-panic layer stores that panic here.
//! Shutdown and drop report the stored text.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use axum::body::Body;
use axum::http::{Response, StatusCode};
#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

/// Handler failures recorded by one stub.
/// The slot is a shared list of handler failure texts.
/// Any list is valid.
#[invariant(true)]
#[derive(Clone, Debug)]
pub(crate) struct StubFailures {
    messages: Arc<Mutex<Vec<String>>>,
}

impl StubFailures {
    /// An empty failure slot.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new() -> Self {
        Self {
            messages: Arc::new(Mutex::new(Vec::new())),
        }
    }

    /// The catch-panic handler for this slot.
    /// The handler stores the panic text and answers 500.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn on_panic(
        &self,
    ) -> impl Fn(Box<dyn std::any::Any + Send>) -> Response<Body> + Clone + Send + Sync + 'static
    {
        let messages = Arc::clone(&self.messages);
        move |error: Box<dyn std::any::Any + Send>| {
            let message =
                jbotci_interrupt::panic_message(error.as_ref(), "the stub handler panicked");
            messages
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .push(message);
            Response::builder()
                .status(StatusCode::INTERNAL_SERVER_ERROR)
                .body(Body::from("stub handler failed"))
                .expect("the stub failure response is valid")
        }
    }

    /// Report every stored handler failure.
    /// A report during unwind returns without panicking.
    /// A poisoned mutex still yields its messages.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn report(&self) {
        if std::thread::panicking() {
            return;
        }
        let messages = match self.messages.lock() {
            Ok(guard) => guard.clone(),
            Err(poisoned) => poisoned.into_inner().clone(),
        };
        if !messages.is_empty() {
            panic!("{}", messages.join("\n"));
        }
    }
}

const STUB_STOP_LIMIT: Duration = Duration::from_secs(1);

/// Handle the outcome of a stub server task.
/// Cancellation is a normal stop.
/// A panic keeps its message, or uses `{label} panicked`.
/// Any other join error panics with `{label} failed: {error}`.
#[requires(!label.is_empty())]
#[ensures(true)]
fn handle_stub_task_result(result: Result<(), tokio::task::JoinError>, label: &str) {
    match result {
        Ok(()) => {}
        Err(error) if error.is_cancelled() => {}
        Err(error) if error.is_panic() => {
            let fallback = format!("{label} panicked");
            panic!(
                "{}",
                jbotci_interrupt::panic_message(error.into_panic().as_ref(), &fallback)
            );
        }
        Err(error) => panic!("{label} failed: {error}"),
    }
}

/// Await a stub server task.
/// Cancellation is a normal stop.
/// A panic keeps its message.
#[requires(!label.is_empty())]
#[ensures(true)]
pub(crate) async fn await_stub_server(task: tokio::task::JoinHandle<()>, label: &str) {
    handle_stub_task_result(task.await, label);
}

/// Await an aborted stub server task.
/// The wait stops at [`STUB_STOP_LIMIT`].
/// Cancellation is a normal stop.
/// A panic keeps its message.
/// A task that stays after the limit is left stopped.
#[requires(!label.is_empty())]
#[ensures(true)]
pub(crate) async fn await_aborted_stub_server(task: tokio::task::JoinHandle<()>, label: &str) {
    if let Ok(result) = tokio::time::timeout(STUB_STOP_LIMIT, task).await {
        handle_stub_task_result(result, label);
    }
}

/// Abort a stub server task and await it.
/// The await stops at [`STUB_STOP_LIMIT`].
#[requires(!label.is_empty())]
#[ensures(true)]
pub(crate) async fn shutdown_stub_server(task: tokio::task::JoinHandle<()>, label: &str) {
    task.abort();
    await_aborted_stub_server(task, label).await;
}
