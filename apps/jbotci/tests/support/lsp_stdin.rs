//! One writer thread owns the server stdin.
//!
//! The test thread must not block inside a write.
//! A full pipe blocks the writer thread.
//! The test waits for that thread until the caller deadline.
//! When the deadline passes, the test names the message that was not sent.
//! Drop stops the server so a blocked write can finish, then joins the writer.
//! The join has a short limit of its own.

use std::io::{self, Write};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use serde_json::Value;

use super::test_process::TestProcess;

/// Join limit after the server stops or stdin closes.
///
/// The blocked write is already free to finish.
/// This limit applies only to the join.
const WRITER_JOIN_TIMEOUT: Duration = Duration::from_secs(5);

#[invariant(!frame.is_empty(), "the frame is not empty")]
struct WriteJob {
    frame: Vec<u8>,
    ack: Sender<io::Result<()>>,
}

/// `Open` owns the job sender and the writer thread together.
/// `Closing` transfers the handle to the join in progress.
/// `Closed` means the sender is gone and the thread was joined.
#[invariant(::Open { .. } => true)]
enum WriterState {
    Open {
        jobs: Sender<WriteJob>,
        thread: JoinHandle<()>,
    },
    Closing,
    Closed,
}

#[invariant(true)]
pub(crate) struct StdinWriter {
    state: WriterState,
    process: Arc<Mutex<TestProcess>>,
}

impl StdinWriter {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn spawn(
        stdin: impl Write + Send + 'static,
        process: Arc<Mutex<TestProcess>>,
    ) -> Self {
        let (sender, receiver) = mpsc::channel();
        let thread = thread::Builder::new()
            .name("lsp-stdin-writer".to_owned())
            .spawn(move || writer_loop(stdin, receiver))
            .expect("spawn LSP stdin writer");
        Self {
            state: WriterState::Open {
                jobs: sender,
                thread,
            },
            process,
        }
    }

    /// Wait until the writer accepts `message`, or until `deadline` passes.
    ///
    /// The writer accepts the message when the kernel takes the bytes.
    /// The wait does not mean that the server read the message.
    #[requires(message.is_object())]
    #[ensures(true)]
    pub(crate) fn write_until(&self, message: &Value, deadline: Instant) {
        if let Err(failure) = self.try_write_until(message, deadline) {
            panic!("{failure}");
        }
    }

    /// Wait like `write_until`, and return a miss or a failure as text.
    ///
    /// A caller that must stop the server before it reports uses this form.
    #[requires(message.is_object())]
    #[ensures(ret.as_ref().err().is_none_or(|failure| !failure.is_empty()))]
    pub(crate) fn try_write_until(&self, message: &Value, deadline: Instant) -> Result<(), String> {
        let label = message_label(message);
        let frame = frame_of(message);
        self.write_frame_until(&label, frame, deadline)
    }

    /// Close stdin and join the writer.
    ///
    /// Do not kill the server.
    /// Call this only after the last write has returned.
    /// The server can then see end of file and exit.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn close_for_exit(mut self) {
        self.shutdown(false);
    }

    #[requires(!label.is_empty())]
    #[ensures(ret.as_ref().err().is_none_or(|failure| !failure.is_empty()))]
    fn write_frame_until(
        &self,
        label: &str,
        frame: Vec<u8>,
        deadline: Instant,
    ) -> Result<(), String> {
        let WriterState::Open { jobs, .. } = &self.state else {
            return Err(format!("LSP stdin writer stopped before it sent {label}"));
        };
        if Instant::now() >= deadline {
            return Err(format!(
                "LSP deadline expired before the client sent {label}"
            ));
        };
        let (ack_sender, ack_receiver) = mpsc::channel();
        if jobs
            .send(new!(WriteJob {
                frame: frame,
                ack: ack_sender,
            }))
            .is_err()
        {
            return Err(format!("LSP stdin writer stopped before it sent {label}"));
        }
        match super::test_process::recv_until(&ack_receiver, deadline, Instant::now) {
            Ok(Ok(())) => Ok(()),
            Ok(Err(error)) => Err(format!(
                "LSP write failed before the client sent {label}: {error}"
            )),
            Err(RecvTimeoutError::Timeout) => Err(format!(
                "LSP deadline expired before the client sent {label}"
            )),
            Err(RecvTimeoutError::Disconnected) => {
                Err(format!("LSP stdin writer stopped before it sent {label}"))
            }
        }
    }

    /// `kill` stops the server before the join.
    /// The stop closes the read end, so a blocked write can finish.
    /// A second panic during unwind hides the first failure, so the join does not panic.
    /// When the join limit passes, the process exits.
    #[requires(true)]
    #[ensures(!matches!(self.state, WriterState::Open { .. }))]
    fn shutdown(&mut self, kill: bool) {
        if !matches!(self.state, WriterState::Open { .. }) {
            return;
        }
        let stop_error = if kill { self.stop_server() } else { None };
        let WriterState::Open { jobs, thread } =
            std::mem::replace(&mut self.state, WriterState::Closing)
        else {
            return;
        };
        drop(jobs);
        let joined = join_writer(thread);
        self.state = WriterState::Closed;
        if !kill {
            joined.expect("LSP stdin writer finishes");
        }
        if let Some(error) = stop_error {
            jbotci_test_helpers::stub_io::report_child_cleanup_failure(
                "LSP stdin cleanup failed",
                &error,
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn stop_server(&self) -> Option<String> {
        let mut process = self
            .process
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner());
        process.stop_and_wait()
    }
}

impl Drop for StdinWriter {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.shutdown(true);
    }
}

#[requires(true)]
#[ensures(true)]
fn writer_loop(mut stdin: impl Write, jobs: Receiver<WriteJob>) {
    while let Ok(job) = jobs.recv() {
        let data!(WriteJob { frame, ack }) = job.into_data();
        let write_result = write_frame(&mut stdin, &frame);
        // The test can leave this wait at its deadline and drop the receiver.
        let _ = ack.send(write_result);
    }
}

#[requires(!frame.is_empty())]
#[ensures(true)]
fn write_frame(stdin: &mut impl Write, frame: &[u8]) -> io::Result<()> {
    stdin.write_all(frame)?;
    stdin.flush()
}

#[requires(true)]
#[ensures(true)]
fn join_writer(thread: JoinHandle<()>) -> thread::Result<()> {
    join_writer_until(thread, Instant::now() + WRITER_JOIN_TIMEOUT, Instant::now).unwrap_or_else(
        || {
            // A panic during cleanup can hide the original failure.
            eprintln!(
                "LSP stdin writer missed its {} second deadline",
                WRITER_JOIN_TIMEOUT.as_secs()
            );
            std::process::exit(101);
        },
    )
}

#[requires(true)]
#[ensures(true)]
fn join_writer_until(
    thread: JoinHandle<()>,
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
) -> Option<thread::Result<()>> {
    loop {
        if thread.is_finished() {
            let result = thread.join();
            return (now() < deadline).then_some(result);
        }
        let remaining = jbotci_interrupt::remaining_before(now(), deadline)?;
        thread::sleep(remaining.min(Duration::from_millis(20)));
    }
}

/// Name a request or a notification by its method.
/// Name a reply by the server request id.
#[requires(message.is_object())]
#[ensures(!ret.is_empty())]
pub(crate) fn message_label(message: &Value) -> String {
    if let Some(method) = message.get("method").and_then(Value::as_str) {
        if !method.is_empty() {
            return method.to_owned();
        }
    }
    if let Some(id) = message.get("id") {
        return format!("a reply to server request {id}");
    }
    "an LSP message".to_owned()
}

#[requires(message.is_object())]
#[ensures(!ret.is_empty())]
fn frame_of(message: &Value) -> Vec<u8> {
    let body = serde_json::to_vec(message).expect("serialize LSP message");
    let mut frame = format!("Content-Length: {}\r\n\r\n", body.len()).into_bytes();
    frame.extend_from_slice(&body);
    frame
}

#[test]
#[requires(true)]
#[ensures(true)]
fn finished_writer_deadline() {
    let deadline = Instant::now();
    for observed in [deadline - Duration::from_nanos(1), deadline] {
        let writer = thread::spawn(|| {});
        while !writer.is_finished() {
            thread::yield_now();
        }
        let joined = join_writer_until(writer, deadline, || observed);
        assert_eq!(joined.is_some(), observed < deadline);
    }
}
