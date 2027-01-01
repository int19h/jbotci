//! Own a test child and the threads that read its pipes.
//!
//! `Drop` reaps the child and joins those threads.
//! The same cleanup runs on success and on unwind.
//! A second call does nothing harmful.
//! Each integration test crate uses the part it needs.

#![allow(dead_code)]

use std::io;
use std::process::{Child, ExitStatus};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, mpsc};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, requires};

/// A queued value can arrive before the deadline and reach the caller too late.
#[requires(true)]
#[ensures(true)]
pub(crate) fn recv_until<T>(
    receiver: &mpsc::Receiver<T>,
    deadline: Instant,
    mut now: impl FnMut() -> Instant,
) -> Result<T, mpsc::RecvTimeoutError> {
    let remaining = jbotci_interrupt::remaining_before(now(), deadline)
        .ok_or(mpsc::RecvTimeoutError::Timeout)?;
    let value = receiver.recv_timeout(remaining)?;
    if now() >= deadline {
        return Err(mpsc::RecvTimeoutError::Timeout);
    }
    Ok(value)
}

/// A child process and the threads that read its pipes.
///
/// The child stays stored after it is reaped.
/// Its process id does not change.
#[invariant(true)]
pub(crate) struct TestProcess {
    child: jbotci_test_helpers::stub_io::StopOnceChild,
    readers: Vec<JoinHandle<()>>,
    /// Set only after `join` returns for the readers owned at cleanup.
    joined: Arc<AtomicBool>,
    /// Set only after a poll sees that the child has exited.
    reaped: Arc<AtomicBool>,
}

impl TestProcess {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(child: Child) -> Self {
        Self {
            child: jbotci_test_helpers::stub_io::StopOnceChild::new(child),
            readers: Vec::new(),
            joined: Arc::new(AtomicBool::new(false)),
            reaped: Arc::new(AtomicBool::new(false)),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn add_reader(&mut self, reader: JoinHandle<()>) {
        self.joined.store(false, Ordering::SeqCst);
        self.readers.push(reader);
    }

    #[requires(true)]
    #[ensures(ret == self.readers.len())]
    pub(crate) fn reader_count(&self) -> usize {
        self.readers.len()
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn id(&self) -> u32 {
        self.child.id()
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn joined_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.joined)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn reaped_flag(&self) -> Arc<AtomicBool> {
        Arc::clone(&self.reaped)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn try_wait(&mut self) -> io::Result<Option<ExitStatus>> {
        let status = self.child.try_wait()?;
        if status.is_some() {
            self.reaped.store(true, Ordering::SeqCst);
        }
        Ok(status)
    }

    /// Poll until the child exits or `deadline` passes.
    ///
    /// A late exit still reaps the child but counts as a timeout.
    /// The caller reports that miss.
    /// Each sleep is the time left, and at most 20 ms.
    #[requires(true)]
    #[ensures(!matches!(ret, Ok(Some(_))) || self.reaped.load(Ordering::SeqCst))]
    pub(crate) fn wait_until(&mut self, deadline: Instant) -> io::Result<Option<ExitStatus>> {
        self.wait_until_with_clock(deadline, Instant::now)
    }

    #[requires(true)]
    #[ensures(!matches!(ret, Ok(Some(_))) || self.reaped.load(Ordering::SeqCst))]
    pub(crate) fn wait_until_with_clock(
        &mut self,
        deadline: Instant,
        mut now: impl FnMut() -> Instant,
    ) -> io::Result<Option<ExitStatus>> {
        loop {
            if let Some(status) = self.try_wait()? {
                return Ok((now() < deadline).then_some(status));
            }
            let Some(remaining) = jbotci_interrupt::remaining_before(now(), deadline) else {
                return Ok(None);
            };
            thread::sleep(remaining.min(Duration::from_millis(20)));
        }
    }

    /// Stop the child once and collect it before returning.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn kill_and_wait(&mut self) {
        if let Some(error) = self.stop_and_wait() {
            panic!("kill server: {error}");
        }
    }

    /// Return any stop or final wait error.
    #[requires(true)]
    #[ensures(!self.child.is_collected() || self.reaped.load(Ordering::SeqCst))]
    pub(crate) fn stop_and_wait(&mut self) -> Option<String> {
        let error = self.child.stop_and_wait();
        if self.child.is_collected() {
            self.reaped.store(true, Ordering::SeqCst);
        }
        error
    }

    /// Join every reader.
    ///
    /// A reader panic fails the caller.
    #[requires(true)]
    #[ensures(self.readers.is_empty())]
    pub(crate) fn join_readers_strict(&mut self) {
        let readers = std::mem::take(&mut self.readers);
        let mut failure = None;
        for reader in readers {
            if let Err(payload) = reader.join()
                && failure.is_none()
            {
                failure = Some(payload);
            }
        }
        self.joined.store(true, Ordering::SeqCst);
        if let Some(payload) = failure {
            std::panic::resume_unwind(payload);
        }
    }

    /// Join every reader when all of them finish before `deadline`.
    ///
    /// A late join counts as a timeout. Cleanup joins any unfinished readers.
    /// A reader panic fails the caller, as in `join_readers_strict`.
    #[requires(true)]
    #[ensures(!ret || self.readers.is_empty())]
    pub(crate) fn join_readers_until(&mut self, deadline: Instant) -> bool {
        self.join_readers_until_with_clock(deadline, Instant::now)
    }

    #[requires(true)]
    #[ensures(!ret || self.readers.is_empty())]
    pub(crate) fn join_readers_until_with_clock(
        &mut self,
        deadline: Instant,
        mut now: impl FnMut() -> Instant,
    ) -> bool {
        loop {
            if self.readers.iter().all(JoinHandle::is_finished) {
                self.join_readers_strict();
                return now() < deadline;
            }
            let Some(remaining) = jbotci_interrupt::remaining_before(now(), deadline) else {
                return false;
            };
            thread::sleep(remaining.min(Duration::from_millis(20)));
        }
    }

    #[requires(true)]
    #[ensures(self.readers.is_empty())]
    pub(crate) fn join_readers_quiet(&mut self) {
        let readers = std::mem::take(&mut self.readers);
        for reader in readers {
            let _ = reader.join();
        }
        self.joined.store(true, Ordering::SeqCst);
    }

    /// Collect the child before joining readers that can wait for its pipes.
    #[requires(true)]
    #[ensures(self.readers.is_empty())]
    pub(crate) fn finish_quiet(&mut self) {
        let error = self.stop_and_wait();
        self.join_readers_quiet();
        if let Some(error) = error {
            jbotci_test_helpers::stub_io::report_child_cleanup_failure(
                "LSP process cleanup failed",
                &error,
            );
        }
    }
}

impl Drop for TestProcess {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.finish_quiet();
    }
}

/// Close an input and join the reader thread that parses it.
///
/// The two-frame test has no child process.
/// `finish` reports a reader panic.
/// `Drop` ignores a join error so unwind does not panic again.
#[invariant(true)]
pub(crate) struct ReaderGuard {
    close_input: Option<Box<dyn FnOnce() + Send>>,
    reader: Option<JoinHandle<()>>,
}

impl ReaderGuard {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new(input: impl Send + 'static, reader: JoinHandle<()>) -> Self {
        Self {
            close_input: Some(Box::new(move || drop(input))),
            reader: Some(reader),
        }
    }

    #[requires(true)]
    #[ensures(self.reader.is_none())]
    pub(crate) fn finish(&mut self) {
        self.close_and_join(true);
    }

    #[requires(true)]
    #[ensures(self.reader.is_none())]
    fn close_and_join(&mut self, strict: bool) {
        if let Some(close_input) = self.close_input.take() {
            close_input();
        }
        if let Some(reader) = self.reader.take() {
            let joined = reader.join();
            if strict {
                joined.expect("the reader thread finishes");
            }
        }
    }
}

impl Drop for ReaderGuard {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        // `finish` already closed the input when the test passed.
        self.close_and_join(false);
    }
}
