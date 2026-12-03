//! Shared test-only stub I/O, port-scan, panic-prefix, fault-injection, and
//! stop-once child helpers.
//!
//! Callers supply their own stop, hang-limit, progress, and error policies.
//! This module is gated behind the `stub_io` feature of `xtask-common` and is
//! linked only through `[dev-dependencies]`.

use std::future::Future;
use std::io;
use std::ops::ControlFlow;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};

/// True when a socket error is a nonblocking or poll-timeout stall rather than
/// a terminal failure.
#[requires(true)]
#[ensures(ret == matches!(error.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock))]
pub fn is_poll_stall(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock
    )
}

/// Apply one `read` result to a byte buffer, retrying `ErrorKind::Interrupted`.
///
/// - `Ok(0)` calls `on_eof(bytes)` and returns `ControlFlow::Break(outcome)`.
/// - `Ok(count)` appends `&chunk[..count]` to `bytes` and calls `on_bytes(bytes)`.
/// - `Err(e)` with `ErrorKind::Interrupted` leaves `bytes` unchanged and returns `ControlFlow::Continue(())`.
/// - Any other `Err(e)` delegates to `on_error(e)`.
#[requires(result.as_ref().map_or(true, |count| *count <= chunk.len()))]
#[ensures(true)]
pub fn step_read_bytes<T>(
    bytes: &mut Vec<u8>,
    chunk: &[u8],
    result: io::Result<usize>,
    on_bytes: impl FnOnce(&mut Vec<u8>) -> ControlFlow<T>,
    on_eof: impl FnOnce(&mut Vec<u8>) -> T,
    on_error: impl FnOnce(io::Error) -> ControlFlow<T>,
) -> ControlFlow<T> {
    match result {
        Ok(0) => ControlFlow::Break(on_eof(bytes)),
        Ok(count) => {
            bytes.extend_from_slice(&chunk[..count]);
            on_bytes(bytes)
        }
        Err(error) if error.kind() == io::ErrorKind::Interrupted => ControlFlow::Continue(()),
        Err(error) => on_error(error),
    }
}

/// Read one byte at a time into a buffer, retrying `ErrorKind::Interrupted`.
///
/// On each iteration:
/// - `before_read(&mut bytes)` runs before `reader.read`; `Break(outcome)` stops the loop.
/// - `Ok(0)` calls `on_eof(bytes)` and returns its outcome.
/// - `Ok(_)` appends the byte to `bytes` and calls `on_byte(&mut bytes)`; `Break(outcome)` stops the loop.
/// - `Err(e)` with `ErrorKind::Interrupted` retries the loop immediately.
/// - Any other `Err(e)` calls `on_error(e)`; `Continue(())` retries and `Break(outcome)` stops the loop.
#[requires(true)]
#[ensures(true)]
pub fn read_bytes_loop<T>(
    reader: &mut impl io::Read,
    mut before_read: impl FnMut(&mut Vec<u8>) -> ControlFlow<T>,
    mut on_byte: impl FnMut(&mut Vec<u8>) -> ControlFlow<T>,
    on_eof: impl FnOnce(Vec<u8>) -> T,
    mut on_error: impl FnMut(io::Error) -> ControlFlow<T>,
) -> T {
    let mut bytes = Vec::new();
    let mut byte = [0_u8; 1];
    let mut on_eof = Some(on_eof);
    loop {
        if let ControlFlow::Break(outcome) = before_read(&mut bytes) {
            return outcome;
        }
        let result = reader.read(&mut byte);
        if let ControlFlow::Break(outcome) = step_read_bytes(
            &mut bytes,
            &byte,
            result,
            &mut on_byte,
            |bytes| on_eof.take().expect("eof callback runs at most once")(std::mem::take(bytes)),
            &mut on_error,
        ) {
            return outcome;
        }
    }
}

/// Advance a partial-write offset using one `write` result, retrying `ErrorKind::Interrupted`.
///
/// - `Ok(0)` calls `on_write_zero()` and returns `ControlFlow::Break(outcome)`.
/// - `Ok(count)` calls `on_progress(count)`; if that continues, advances `*offset` by `count`
///   and returns `ControlFlow::Continue(())`.
/// - `Err(e)` with `ErrorKind::Interrupted` leaves `*offset` unchanged and returns `ControlFlow::Continue(())`.
/// - Any other `Err(e)` delegates to `on_error(e)`.
#[requires(*offset <= total_len)]
#[requires(result.as_ref().map_or(true, |count| *count <= total_len - *offset))]
#[ensures(*offset <= total_len)]
pub fn step_write_offset<T>(
    offset: &mut usize,
    total_len: usize,
    result: io::Result<usize>,
    on_progress: impl FnOnce(usize) -> ControlFlow<T>,
    on_write_zero: impl FnOnce() -> T,
    on_error: impl FnOnce(io::Error) -> ControlFlow<T>,
) -> ControlFlow<T> {
    match result {
        Ok(0) => ControlFlow::Break(on_write_zero()),
        Ok(count) => {
            if let ControlFlow::Break(outcome) = on_progress(count) {
                return ControlFlow::Break(outcome);
            }
            *offset += count;
            ControlFlow::Continue(())
        }
        Err(error) if error.kind() == io::ErrorKind::Interrupted => ControlFlow::Continue(()),
        Err(error) => on_error(error),
    }
}

/// Write every byte in `bytes`, keeping the offset across partial writes and
/// retrying `ErrorKind::Interrupted`.
///
/// On each iteration while `offset < bytes.len()`:
/// - `before_write()` runs before `writer.write`; `Break(outcome)` stops the loop.
/// - `Ok(0)` calls `on_write_zero()` and returns its outcome.
/// - `Ok(count)` calls `on_progress(count)` and advances the offset by `count`; `Break(outcome)` stops the loop.
/// - `Err(e)` with `ErrorKind::Interrupted` retries with the same offset.
/// - Any other `Err(e)` calls `on_error(e)`; `Continue(())` retries with the same offset and `Break(outcome)` stops the loop.
///
/// When all bytes have been written, `on_done()` produces the return value.
#[requires(true)]
#[ensures(true)]
pub fn write_bytes_loop<T>(
    writer: &mut impl io::Write,
    bytes: &[u8],
    mut before_write: impl FnMut() -> ControlFlow<T>,
    mut on_progress: impl FnMut(usize) -> ControlFlow<T>,
    mut on_write_zero: impl FnMut() -> T,
    mut on_error: impl FnMut(io::Error) -> ControlFlow<T>,
    on_done: impl FnOnce() -> T,
) -> T {
    let mut offset = 0;
    while offset < bytes.len() {
        if let ControlFlow::Break(outcome) = before_write() {
            return outcome;
        }
        let result = writer.write(&bytes[offset..]);
        if let ControlFlow::Break(outcome) = step_write_offset(
            &mut offset,
            bytes.len(),
            result,
            &mut on_progress,
            &mut on_write_zero,
            &mut on_error,
        ) {
            return outcome;
        }
    }
    on_done()
}

/// Run one socket operation unless the stop flag is already set.
/// `Ok(false)` means the stop flag is true.
#[requires(true)]
#[ensures(true)]
pub fn call_until_stop<E>(
    stop: &AtomicBool,
    mut operation: impl FnMut() -> Result<(), E>,
) -> Result<bool, E> {
    if stop.load(Ordering::Acquire) {
        return Ok(false);
    }
    operation().map(|()| true)
}

/// Panic text with a label.
/// A payload that has no text is the label alone.
/// Any other payload is the label, a colon, and the text.
#[requires(!label.is_empty())]
#[ensures(ret.starts_with(label))]
#[ensures(!ret.is_empty())]
pub fn prefixed_panic_message(payload: &(dyn std::any::Any + Send), label: &str) -> String {
    let message = jbotci_interrupt::panic_message(payload, label);
    if message == label {
        message
    } else {
        format!("{label}: {message}")
    }
}

/// The next port after one failed bind.
/// An interrupt returns the same port.
/// An address that is already in use returns the next port.
/// The next port is never past `end`.
/// Any other error names the address and the cause.
#[requires(start <= end)]
#[ensures(true)]
pub fn bind_scan_step(port: u16, start: u16, end: u16, error: &io::Error) -> Result<u16, String> {
    match error.kind() {
        io::ErrorKind::Interrupted => Ok(port),
        io::ErrorKind::AddrInUse => match port.checked_add(1) {
            Some(next) if next <= end => Ok(next),
            _ => Err(format!("no free port in {start}..={end}")),
        },
        _ => Err(format!("cannot bind 127.0.0.1:{port}: {error}")),
    }
}

/// Bind one local port synchronously.
/// An interrupt retries the same port.
/// An address that is already in use advances to the next port.
/// Any other error names the address and the cause.
#[requires(start <= end)]
#[ensures(true)]
pub fn scan_local_port<T>(
    start: u16,
    end: u16,
    mut bind_port: impl FnMut(u16) -> io::Result<T>,
) -> Result<T, String> {
    let mut port = start;
    loop {
        match bind_port(port) {
            Ok(value) => return Ok(value),
            Err(error) => port = bind_scan_step(port, start, end, &error)?,
        }
    }
}

/// Bind one local port asynchronously.
/// An interrupt retries the same port.
/// An address that is already in use advances to the next port.
/// Any other error names the address and the cause.
#[requires(start <= end)]
#[ensures(true)]
pub async fn scan_local_port_async<T, F, Fut>(
    start: u16,
    end: u16,
    mut bind_port: F,
) -> Result<T, String>
where
    F: FnMut(u16) -> Fut,
    Fut: Future<Output = io::Result<T>>,
{
    let mut port = start;
    loop {
        match bind_port(port).await {
            Ok(value) => return Ok(value),
            Err(error) => port = bind_scan_step(port, start, end, &error)?,
        }
    }
}

/// A reader that returns `ErrorKind::Interrupted` before each byte.
/// The index is never past the end of the byte slice.
/// `exhausted` becomes true only after `read` returns `Ok(0)` at the end of `bytes`.
#[invariant(*index <= bytes.len())]
#[invariant(!*exhausted || *index == bytes.len())]
#[derive(Debug, Clone)]
pub struct InterruptBeforeEachByte {
    bytes: &'static [u8],
    index: usize,
    interrupt: bool,
    exhausted: bool,
}

impl InterruptBeforeEachByte {
    /// Start at the beginning of `bytes` with an interrupt before the first byte.
    #[requires(true)]
    #[ensures(ret.index() == 0)]
    #[ensures(!ret.is_exhausted())]
    pub fn new(bytes: &'static [u8]) -> Self {
        new!(Self {
            bytes,
            index: 0,
            interrupt: true,
            exhausted: false,
        })
    }

    /// Number of bytes delivered so far.
    #[requires(true)]
    #[ensures(ret <= self.bytes.len())]
    pub fn index(&self) -> usize {
        self.index
    }

    /// True once `read` has returned `Ok(0)` at end-of-stream.
    #[requires(true)]
    #[ensures(ret == self.exhausted)]
    pub fn is_exhausted(&self) -> bool {
        self.exhausted
    }
}

impl io::Read for InterruptBeforeEachByte {
    #[requires(true)]
    #[ensures(
        ret.as_ref()
            .map(|count| *count <= 1)
            .unwrap_or_else(|error| error.kind() == io::ErrorKind::Interrupted)
    )]
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if self.interrupt {
            *self = self.clone().with_data(data! { interrupt: false });
            return Err(io::Error::new(
                io::ErrorKind::Interrupted,
                "injected interrupt",
            ));
        }
        if self.index >= self.bytes.len() {
            *self = self.clone().with_data(data! { exhausted: true });
            return Ok(0);
        }
        let byte = self.bytes[self.index];
        let index = self.index + 1;
        *self = self.clone().with_data(data! {
            index: index,
            interrupt: true,
        });
        buf[0] = byte;
        Ok(1)
    }
}

/// A reader and writer that sets the stop flag and always returns `ErrorKind::Interrupted`.
#[invariant(true)]
#[derive(Debug)]
pub struct StopThenInterrupt {
    stop: Arc<AtomicBool>,
    calls: usize,
}

impl StopThenInterrupt {
    /// Start with zero recorded calls on `stop`.
    #[requires(true)]
    #[ensures(ret.calls() == 0)]
    pub fn new(stop: Arc<AtomicBool>) -> Self {
        Self { stop, calls: 0 }
    }

    /// Number of read or write calls observed so far.
    #[requires(true)]
    #[ensures(true)]
    pub fn calls(&self) -> usize {
        self.calls
    }
}

impl io::Read for StopThenInterrupt {
    #[requires(true)]
    #[ensures(ret.is_err())]
    fn read(&mut self, _buf: &mut [u8]) -> io::Result<usize> {
        self.calls += 1;
        self.stop.store(true, Ordering::Release);
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "injected interrupt",
        ))
    }
}

impl io::Write for StopThenInterrupt {
    #[requires(true)]
    #[ensures(ret.is_err())]
    fn write(&mut self, _buf: &[u8]) -> io::Result<usize> {
        self.calls += 1;
        self.stop.store(true, Ordering::Release);
        Err(io::Error::new(
            io::ErrorKind::Interrupted,
            "injected interrupt",
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A writer that replays a scripted sequence of byte counts and `io::ErrorKind` faults.
#[invariant(*cursor <= steps.len())]
#[derive(Debug)]
pub struct ScriptedWrite {
    steps: Vec<Result<usize, io::ErrorKind>>,
    cursor: usize,
    written: Vec<u8>,
}

impl ScriptedWrite {
    /// Start at step 0 with an empty captured buffer.
    #[requires(true)]
    #[ensures(ret.written().is_empty())]
    pub fn new(steps: Vec<Result<usize, io::ErrorKind>>) -> Self {
        new!(Self {
            steps,
            cursor: 0,
            written: Vec::new(),
        })
    }

    /// Bytes accepted by previous `write` calls.
    #[requires(true)]
    #[ensures(true)]
    pub fn written(&self) -> &[u8] {
        &self.written
    }
}

impl io::Write for ScriptedWrite {
    #[requires(true)]
    #[ensures(true)]
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        let mut data = std::mem::replace(self, Self::new(Vec::new())).into_data();
        let result = if data.cursor < data.steps.len() {
            let step = data.steps[data.cursor];
            data.cursor += 1;
            match step {
                Ok(count) => {
                    let count = count.min(buf.len());
                    data.written.extend_from_slice(&buf[..count]);
                    Ok(count)
                }
                Err(kind) => Err(io::Error::new(kind, "scripted write error")),
            }
        } else {
            Ok(0)
        };
        *self = Self::from_data(data);
        result
    }

    #[requires(true)]
    #[ensures(true)]
    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

/// A child process owner that stops and reaps at most once.
///
/// Observing an exit or a non-interrupt poll/wait error marks the child settled,
/// so neither an explicit stop nor `Drop` can kill a possibly reused pid.
#[cfg(not(target_arch = "wasm32"))]
#[invariant(true)]
#[derive(Debug)]
pub struct StopOnceChild {
    child: std::process::Child,
    settled: bool,
}

#[cfg(not(target_arch = "wasm32"))]
impl StopOnceChild {
    /// Wrap a newly spawned child process.
    #[requires(true)]
    #[ensures(!ret.settled)]
    pub fn new(child: std::process::Child) -> Self {
        Self {
            child,
            settled: false,
        }
    }

    /// Return the OS process identifier.
    #[requires(true)]
    #[ensures(true)]
    pub fn id(&self) -> u32 {
        self.child.id()
    }

    /// True once the child has been observed to exit, hit a non-interrupt wait
    /// error, or been stopped.
    #[requires(true)]
    #[ensures(ret == self.settled)]
    pub fn is_settled(&self) -> bool {
        self.settled
    }

    /// Poll the child once without blocking.
    /// An exit or a non-interrupt poll error marks the child settled.
    #[requires(true)]
    #[ensures(true)]
    pub fn poll(&mut self) -> jbotci_interrupt::ChildPoll<std::process::ExitStatus> {
        let poll = jbotci_interrupt::poll_child(&mut self.child);
        if matches!(
            poll.as_data(),
            jbotci_interrupt::ChildPollData::Exited(_) | jbotci_interrupt::ChildPollData::Failed(_)
        ) {
            self.settled = true;
        }
        poll
    }

    /// Nonblocking `try_wait` that marks the child settled on exit or non-interrupt error.
    #[requires(true)]
    #[ensures(true)]
    pub fn try_wait(&mut self) -> io::Result<Option<std::process::ExitStatus>> {
        match self.child.try_wait() {
            Ok(status) => {
                if status.is_some() {
                    self.settled = true;
                }
                Ok(status)
            }
            Err(error) => {
                if error.kind() != io::ErrorKind::Interrupted {
                    self.settled = true;
                }
                Err(error)
            }
        }
    }

    /// Blocking `wait` that marks the child settled on exit or non-interrupt error.
    #[requires(true)]
    #[ensures(true)]
    pub fn wait(&mut self) -> io::Result<std::process::ExitStatus> {
        match self.child.wait() {
            Ok(status) => {
                self.settled = true;
                Ok(status)
            }
            Err(error) => {
                if error.kind() != io::ErrorKind::Interrupted {
                    self.settled = true;
                }
                Err(error)
            }
        }
    }

    /// Kill and reap the child once within [`jbotci_interrupt::DRAIN_AFTER_DEADLINE`].
    /// Returns `None` if the child is already settled.
    #[requires(true)]
    #[ensures(self.settled)]
    pub fn stop_once(
        &mut self,
    ) -> Option<jbotci_interrupt::ReapAfterKill<std::process::ExitStatus>> {
        if self.settled {
            return None;
        }
        self.settled = true;
        Some(jbotci_interrupt::reap_after_kill(
            &mut self.child,
            std::time::Instant::now() + jbotci_interrupt::DRAIN_AFTER_DEADLINE,
            false,
            &jbotci_interrupt::SystemClock,
        ))
    }
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for StopOnceChild {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let _ = self.stop_once();
    }
}

/// Wall-clock bound for a wait on a blocking worker or background task.
/// `std::time` is the operating-system clock.
/// A paused Tokio runtime clock does not move it.
#[cfg(not(target_arch = "wasm32"))]
const HANG_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

/// Stop flag for the wall-clock hang-guard thread.
#[cfg(not(target_arch = "wasm32"))]
#[invariant(true)]
struct HangFlag {
    stop: std::sync::Mutex<bool>,
    wake: std::sync::Condvar,
}

/// The wall-clock thread for one hang-guarded wait.
#[cfg(not(target_arch = "wasm32"))]
#[invariant(true)]
struct HangWatch {
    flag: Arc<HangFlag>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl Drop for HangWatch {
    #[requires(true)]
    #[ensures(self.thread.is_none())]
    fn drop(&mut self) {
        if let Ok(mut stop) = self.flag.stop.lock() {
            *stop = true;
            self.flag.wake.notify_one();
        }
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Wait until `future` is ready, returning an error text if the 60-second
/// wall-clock hang guard fires first.
///
/// Under a paused clock, this is a hang guard, not a promptness check.
/// The wall clock runs on its own OS thread outside the Tokio runtime.
#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub async fn try_wait_for_worker<T>(future: impl Future<Output = T>) -> Result<T, &'static str> {
    let (timeout_tx, timeout_rx) = tokio::sync::oneshot::channel();
    let flag = Arc::new(HangFlag {
        stop: std::sync::Mutex::new(false),
        wake: std::sync::Condvar::new(),
    });
    let flag_for_thread = Arc::clone(&flag);
    let thread = std::thread::spawn(move || {
        let Ok(mut stop) = flag_for_thread.stop.lock() else {
            return;
        };
        let deadline = std::time::Instant::now() + HANG_LIMIT;
        loop {
            if *stop {
                return;
            }
            let now = std::time::Instant::now();
            if now >= deadline {
                drop(stop);
                let _ = timeout_tx.send(());
                return;
            }
            match flag_for_thread.wake.wait_timeout(stop, deadline - now) {
                Ok((next, _)) => stop = next,
                Err(_) => return,
            }
        }
    });
    let _watch = HangWatch {
        flag,
        thread: Some(thread),
    };
    tokio::pin!(future);
    tokio::select! {
        biased;
        value = &mut future => Ok(value),
        result = timeout_rx => {
            match result {
                Ok(()) => Err("this limit only stops a hang"),
                Err(_) => Err("the hang limit thread stopped"),
            }
        }
    }
}

/// Wait until `future` is ready.
///
/// A wall clock of 60 seconds runs on its own OS thread outside the paused
/// runtime. Under a paused clock, this is a hang guard, not a promptness
/// check: a live blocking task keeps the paused clock still, whereas an idle
/// paused runtime jumps straight to its next timer. When `future` is still
/// pending after 60 seconds, panic with a message stating that this limit
/// only stops a hang.
#[cfg(not(target_arch = "wasm32"))]
#[requires(true)]
#[ensures(true)]
pub async fn wait_for_worker<T>(future: impl Future<Output = T>) -> T {
    try_wait_for_worker(future)
        .await
        .unwrap_or_else(|message| panic!("{message}"))
}

/// Keeps a paused Tokio clock from auto-advancing while work runs outside
/// the Tokio blocking pool (such as an external OS thread).
///
/// Tokio inhibits paused-clock auto-advance while at least one `spawn_blocking`
/// task is alive. Call [`PausedClockHold::acquire`] before starting the
/// external work and [`PausedClockHold::release`] (or drop) when done.
#[cfg(not(target_arch = "wasm32"))]
#[invariant(release.is_some() == task.is_some())]
#[derive(Debug)]
pub struct PausedClockHold {
    release: Option<std::sync::mpsc::Sender<()>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

#[cfg(not(target_arch = "wasm32"))]
impl PausedClockHold {
    /// Start a live `spawn_blocking` task and wait until it is running.
    #[requires(true)]
    #[ensures(ret.release.is_some() && ret.task.is_some())]
    pub async fn acquire() -> Self {
        let (started_tx, started_rx) = tokio::sync::oneshot::channel();
        let (release_tx, release_rx) = std::sync::mpsc::channel();
        let task = tokio::task::spawn_blocking(move || {
            let _ = started_tx.send(());
            let _ = release_rx.recv();
        });
        wait_for_worker(started_rx)
            .await
            .expect("clock hold blocking task started");
        new!(Self {
            release: Some(release_tx),
            task: Some(task),
        })
    }

    /// Release the blocking task and wait for it to exit.
    #[requires(true)]
    #[ensures(true)]
    pub async fn release(self) {
        let data!(PausedClockHold { release, task }) = self.into_data();
        if let Some(release) = release {
            let _ = release.send(());
        }
        if let Some(task) = task {
            let _ = wait_for_worker(task).await;
        }
    }
}
// No manual `Drop` impl is needed (and `bityzba`'s `#[invariant]` generates
// `into_data(self)`, which forbids `Drop`): dropping `release` disconnects
// the `mpsc` channel and unblocks `release_rx.recv()`, while dropping `task`
// detaches the `JoinHandle`.

#[cfg(test)]
mod tests {
    use std::io;
    use std::ops::ControlFlow;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, new, requires};

    use super::{
        InterruptBeforeEachByte, ScriptedWrite, StopThenInterrupt, call_until_stop, is_poll_stall,
        prefixed_panic_message, read_bytes_loop, scan_local_port, step_read_bytes,
        step_write_offset, write_bytes_loop,
    };

    #[invariant(*cursor <= steps.len())]
    struct ScriptedRead {
        steps: Vec<Result<Option<u8>, io::ErrorKind>>,
        cursor: usize,
    }

    impl io::Read for ScriptedRead {
        #[requires(true)]
        #[ensures(true)]
        fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
            let mut data = std::mem::replace(
                self,
                new!(ScriptedRead {
                    steps: Vec::new(),
                    cursor: 0,
                }),
            )
            .into_data();
            let result = if data.cursor < data.steps.len() {
                let step = data.steps[data.cursor];
                data.cursor += 1;
                match step {
                    Ok(Some(byte)) => {
                        buf[0] = byte;
                        Ok(1)
                    }
                    Ok(None) => Ok(0),
                    Err(kind) => Err(io::Error::new(kind, "scripted read error")),
                }
            } else {
                Ok(0)
            };
            *self = ScriptedRead::from_data(data);
            result
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn is_poll_stall_matches_only_timeout_and_would_block() {
        assert!(is_poll_stall(&io::Error::new(
            io::ErrorKind::TimedOut,
            "timed out"
        )));
        assert!(is_poll_stall(&io::Error::new(
            io::ErrorKind::WouldBlock,
            "would block"
        )));
        assert!(!is_poll_stall(&io::Error::new(
            io::ErrorKind::Interrupted,
            "interrupted"
        )));
        assert!(!is_poll_stall(&io::Error::new(
            io::ErrorKind::BrokenPipe,
            "broken pipe"
        )));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn read_bytes_loop_retries_interrupts_and_stalls() {
        let mut reader = new!(ScriptedRead {
            steps: vec![
                Err(io::ErrorKind::Interrupted),
                Ok(Some(b'a')),
                Err(io::ErrorKind::WouldBlock),
                Ok(Some(b'\n')),
            ],
            cursor: 0,
        });
        let mut stalls = 0;
        let result = read_bytes_loop(
            &mut reader,
            |_| ControlFlow::Continue(()),
            |bytes| {
                if bytes.ends_with(b"\n") {
                    ControlFlow::Break(Ok(std::mem::take(bytes)))
                } else {
                    ControlFlow::Continue(())
                }
            },
            |bytes| Ok(bytes),
            |error| {
                if is_poll_stall(&error) {
                    stalls += 1;
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(Err(error.kind()))
                }
            },
        );
        assert_eq!(result, Ok(b"a\n".to_vec()));
        assert_eq!(stalls, 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn write_bytes_loop_keeps_offset_across_partial_writes_and_interrupts() {
        let mut writer = ScriptedWrite::new(vec![
            Err(io::ErrorKind::Interrupted),
            Ok(2),
            Err(io::ErrorKind::TimedOut),
            Ok(3),
        ]);
        let mut stalls = 0;
        let mut progress = Vec::new();
        let result = write_bytes_loop(
            &mut writer,
            b"hello",
            || ControlFlow::Continue(()),
            |count| {
                progress.push(count);
                ControlFlow::Continue(())
            },
            || Err(io::ErrorKind::WriteZero),
            |error| {
                if is_poll_stall(&error) {
                    stalls += 1;
                    ControlFlow::Continue(())
                } else {
                    ControlFlow::Break(Err(error.kind()))
                }
            },
            || Ok(()),
        );
        assert_eq!(result, Ok(()));
        assert_eq!(writer.written(), b"hello");
        assert_eq!(progress, vec![2, 3]);
        assert_eq!(stalls, 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn step_write_offset_advances_retries_interrupt_and_reports_zero_and_errors() {
        let mut offset = 0;
        let flow: ControlFlow<io::ErrorKind> = step_write_offset(
            &mut offset,
            5,
            Ok(2),
            |_| ControlFlow::Continue(()),
            || io::ErrorKind::WriteZero,
            |error| ControlFlow::Break(error.kind()),
        );
        assert!(matches!(flow, ControlFlow::Continue(())));
        assert_eq!(offset, 2);

        let flow: ControlFlow<io::ErrorKind> = step_write_offset(
            &mut offset,
            5,
            Err(io::Error::new(io::ErrorKind::Interrupted, "eintr")),
            |_| ControlFlow::Continue(()),
            || io::ErrorKind::WriteZero,
            |error| ControlFlow::Break(error.kind()),
        );
        assert!(matches!(flow, ControlFlow::Continue(())));
        assert_eq!(offset, 2);

        let flow: ControlFlow<io::ErrorKind> = step_write_offset(
            &mut offset,
            5,
            Ok(0),
            |_| ControlFlow::Continue(()),
            || io::ErrorKind::WriteZero,
            |error| ControlFlow::Break(error.kind()),
        );
        assert_eq!(flow, ControlFlow::Break(io::ErrorKind::WriteZero));
        assert_eq!(offset, 2);

        let flow: ControlFlow<io::ErrorKind> = step_write_offset(
            &mut offset,
            5,
            Err(io::Error::new(io::ErrorKind::BrokenPipe, "pipe")),
            |_| ControlFlow::Continue(()),
            || io::ErrorKind::WriteZero,
            |error| ControlFlow::Break(error.kind()),
        );
        assert_eq!(flow, ControlFlow::Break(io::ErrorKind::BrokenPipe));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn step_read_bytes_appends_chunks_retries_interrupt_and_stops_on_eof() {
        let mut bytes = Vec::new();
        let flow: ControlFlow<Result<(), io::ErrorKind>> = step_read_bytes(
            &mut bytes,
            b"abcd",
            Ok(2),
            |_| ControlFlow::Continue(()),
            |_| Ok(()),
            |error| ControlFlow::Break(Err(error.kind())),
        );
        assert!(matches!(flow, ControlFlow::Continue(())));
        assert_eq!(bytes, b"ab");

        let flow: ControlFlow<Result<(), io::ErrorKind>> = step_read_bytes(
            &mut bytes,
            b"xxxx",
            Err(io::Error::new(io::ErrorKind::Interrupted, "eintr")),
            |_| ControlFlow::Continue(()),
            |_| Ok(()),
            |error| ControlFlow::Break(Err(error.kind())),
        );
        assert!(matches!(flow, ControlFlow::Continue(())));
        assert_eq!(bytes, b"ab");

        let flow: ControlFlow<Result<(), io::ErrorKind>> = step_read_bytes(
            &mut bytes,
            b"xxxx",
            Ok(0),
            |_| ControlFlow::Continue(()),
            |_| Ok(()),
            |error| ControlFlow::Break(Err(error.kind())),
        );
        assert_eq!(flow, ControlFlow::Break(Ok(())));
        assert_eq!(bytes, b"ab");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn helper_utilities_cover_stop_flag_port_scan_panic_and_doubles() {
        let stop = Arc::new(AtomicBool::new(false));
        assert_eq!(
            call_until_stop(&stop, || Ok::<(), io::Error>(())).unwrap(),
            true
        );
        let mut double = StopThenInterrupt::new(Arc::clone(&stop));
        assert_eq!(
            io::Read::read(&mut double, &mut [0; 1]).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(double.calls(), 1);
        assert!(stop.load(Ordering::Acquire));
        assert_eq!(
            call_until_stop(&stop, || Ok::<(), io::Error>(())).unwrap(),
            false
        );

        let mut attempts = 0;
        let bound = scan_local_port(18800, 18802, |port| {
            attempts += 1;
            if attempts == 1 {
                Err(io::Error::new(io::ErrorKind::Interrupted, "eintr"))
            } else if port == 18800 {
                Err(io::Error::new(io::ErrorKind::AddrInUse, "in use"))
            } else {
                Ok(port)
            }
        })
        .expect("binds next port");
        assert_eq!(bound, 18801);

        let msg = prefixed_panic_message(&"boom", "worker panicked");
        assert_eq!(msg, "worker panicked: boom");

        let mut reader = InterruptBeforeEachByte::new(b"x");
        assert!(!reader.is_exhausted());
        assert_eq!(
            io::Read::read(&mut reader, &mut [0; 1]).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert_eq!(reader.index(), 0);
        assert!(!reader.is_exhausted());
        let mut buf = [0; 1];
        assert_eq!(io::Read::read(&mut reader, &mut buf).unwrap(), 1);
        assert_eq!(buf, *b"x");
        assert_eq!(reader.index(), 1);
        assert!(!reader.is_exhausted());
        assert_eq!(
            io::Read::read(&mut reader, &mut buf).unwrap_err().kind(),
            io::ErrorKind::Interrupted
        );
        assert!(!reader.is_exhausted());
        assert_eq!(io::Read::read(&mut reader, &mut buf).unwrap(), 0);
        assert!(reader.is_exhausted());
    }
}
