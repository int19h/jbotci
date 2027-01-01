//! Exercise installed-index updates through the same setup entry point as the CLI and desktop.
//
// Deadline, wake, and teardown rules for these tests.
// A deadline is checked before a result is accepted.
// Every sleep or wait stops at the remaining time.
// An exit first observed after the deadline is a timeout.
// Every pending operation uses that same deadline.
// An interrupt keeps the byte offset and the bytes already read.
// A waiter reads the milestone and the worker result under one mutex.
// That mutex is the mutex of the condition variable.
// Teardown joins or awaits every task before it reports another error.
// Cancellation is a normal stop.
// A panic keeps its message.
// A receive loop accepts end of file or the expected reset as closure.
// Any other socket error reports its cause.

use super::*;
use jbotci_test_helpers::stub_io::hang_failure_text;
use std::io::{Seek, SeekFrom};
use std::net::TcpListener;
use std::sync::Condvar;
use std::sync::atomic::{AtomicBool, Ordering as AtomicOrdering};
use std::thread::JoinHandle;

#[requires(true)]
#[ensures(true)]
fn setup_test_dir() -> tempfile::TempDir {
    let root = std::env::var_os("CARGO_TARGET_DIR")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    tempfile::tempdir_in(root).unwrap()
}

const PACK_SOCKET_POLL: std::time::Duration = std::time::Duration::from_millis(100);
const PACK_HANG_LIMIT: std::time::Duration = std::time::Duration::from_secs(60);

// Each hang failure names its wait with one of these texts.
// `hang_failure_text` adds the statement that the limit only stops a hang.
const PACK_LINE_WAIT: &str = "a request line from the pack client";
const PACK_WRITE_WAIT: &str = "the pack client to take the response bytes";
const PACK_HEADER_WAIT: &str = "the pack response header";
const PACK_CLOSE_WAIT: &str = "the pack server to close the socket";
const PACK_ACCEPT_WAIT: &str = "the pack accept loop to start";
const PACK_REQUEST_WAIT: &str = "the pack server to record a request";
const PACK_RESPONSE_WAIT: &str = "the pack server to start the response";
const PACK_STALL_WAIT: &str = "a pack response write to stall";

std::thread_local! {
    static PACK_WAIT_ENTRIES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    static PACK_WAIT_TIMEOUTS: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// Return wait entries and timed-out waits since the last read.
/// Both counts are then zero.
#[requires(true)]
#[ensures(true)]
fn take_pack_wait_counts() -> (u32, u32) {
    (
        PACK_WAIT_ENTRIES.with(|count| count.replace(0)),
        PACK_WAIT_TIMEOUTS.with(|count| count.replace(0)),
    )
}

/// One read from the pack server socket.
/// `Line` keeps the bytes through the newline, or through end of file.
/// That text is not empty.
/// `End` means the client closed the socket before the next byte.
/// `Stopped` means the stop flag is true.
/// `Broken` carries the socket error text.
/// That text is not empty.
#[invariant(::Line(text) => !text.is_empty())]
#[invariant(::Broken(message) => !message.is_empty())]
enum PackRead {
    Line(String),
    End,
    Stopped,
    Broken(String),
}

/// One write to the pack server socket.
/// `Done` means every byte was written.
/// `Stopped` means the stop flag is true.
/// `Broken` carries the socket error text.
/// That text is not empty.
#[invariant(::Broken(message) => !message.is_empty())]
enum PackWrite {
    Done,
    Stopped,
    Broken(String),
}

/// The text of a socket error.
/// The text is not empty.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn socket_error_text(error: &std::io::Error) -> String {
    let message = error.to_string();
    if !message.is_empty() {
        return message;
    }
    let kind = format!("{:?}", error.kind());
    if !kind.is_empty() {
        return kind;
    }
    "socket error".to_owned()
}

/// Read one request line.
/// An interrupt returns to this loop.
/// The stop flag and the hang limit are checked on every pass.
/// The clock is read after each read returns.
/// A byte or end of file at the hang limit or later is a hang.
/// A stall is tried again while the stop flag is false.
/// A stall of 60 seconds with a false stop flag fails the hang limit.
/// The failure text names the wait and says that this limit only stops a hang.
/// A true stop flag ends the read.
#[requires(true)]
#[ensures(true)]
fn read_pack_line(stream: &mut impl std::io::Read, stop: &AtomicBool) -> PackRead {
    read_pack_line_for(stream, stop, PACK_HANG_LIMIT)
}

/// Read one request line with an explicit hang limit.
/// The clock is read after each read returns.
/// A byte or end of file at the limit or later is a hang.
#[requires(!limit.is_zero())]
#[ensures(true)]
fn read_pack_line_for(
    stream: &mut impl std::io::Read,
    stop: &AtomicBool,
    limit: std::time::Duration,
) -> PackRead {
    use std::cell::Cell;
    use std::ops::ControlFlow;
    let progressed = Cell::new(std::time::Instant::now());
    jbotci_test_helpers::stub_io::read_bytes_loop(
        stream,
        |_| {
            if stop.load(AtomicOrdering::Acquire) {
                return ControlFlow::Break(new!(PackRead::Stopped));
            }
            if progressed.get().elapsed() >= limit {
                panic!("{}", hang_failure_text(PACK_LINE_WAIT));
            }
            ControlFlow::Continue(())
        },
        |line| {
            if progressed.get().elapsed() >= limit {
                panic!("{}", hang_failure_text(PACK_LINE_WAIT));
            }
            progressed.set(std::time::Instant::now());
            if line.last() == Some(&b'\n') {
                ControlFlow::Break(new!(PackRead::Line(
                    String::from_utf8_lossy(line).into_owned(),
                )))
            } else {
                ControlFlow::Continue(())
            }
        },
        |line| {
            if progressed.get().elapsed() >= limit {
                panic!("{}", hang_failure_text(PACK_LINE_WAIT));
            }
            if line.is_empty() {
                new!(PackRead::End)
            } else {
                new!(PackRead::Line(String::from_utf8_lossy(&line).into_owned(),))
            }
        },
        |error| {
            if jbotci_test_helpers::stub_io::is_poll_stall(&error) {
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(new!(PackRead::Broken(socket_error_text(&error))))
            }
        },
    )
}

/// Milestones and the worker result for one pack server.
/// One mutex holds every value that a waiter tests.
#[invariant(true)]
struct PackProgress {
    accept_ready: bool,
    requests: Vec<String>,
    response_started: bool,
    write_stalled: bool,
    worker_result: Option<Result<(), String>>,
}

/// A milestone that the pack server worker signals once.
/// Each signal is one flag in `PackProgress`.
/// The worker sets the flag and wakes every waiter.
#[invariant(true)]
#[derive(Clone, Copy, Debug)]
enum PackSignal {
    /// The accept loop polled the listener for the first time.
    AcceptReady,
    /// The worker is about to write the response header.
    ResponseStarted,
    /// A write stalled before the stop flag.
    WriteStalled,
}

impl PackSignal {
    /// The flag of this signal in `progress`.
    #[requires(true)]
    #[ensures(true)]
    fn flag(self, progress: &mut PackProgress) -> &mut bool {
        match self {
            PackSignal::AcceptReady => &mut progress.accept_ready,
            PackSignal::ResponseStarted => &mut progress.response_started,
            PackSignal::WriteStalled => &mut progress.write_stalled,
        }
    }

    /// True when the worker has set this signal in `progress`.
    #[requires(true)]
    #[ensures(true)]
    fn is_set(self, progress: &PackProgress) -> bool {
        match self {
            PackSignal::AcceptReady => progress.accept_ready,
            PackSignal::ResponseStarted => progress.response_started,
            PackSignal::WriteStalled => progress.write_stalled,
        }
    }

    /// The text that names a wait for this signal.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn wait_text(self) -> &'static str {
        match self {
            PackSignal::AcceptReady => PACK_ACCEPT_WAIT,
            PackSignal::ResponseStarted => PACK_RESPONSE_WAIT,
            PackSignal::WriteStalled => PACK_STALL_WAIT,
        }
    }
}

/// Set one signal.
/// The first set wakes every waiter.
/// A later set of the same signal changes nothing.
#[requires(true)]
#[ensures(true)]
fn raise_pack_signal(progress: &Mutex<PackProgress>, wake: &Condvar, signal: PackSignal) {
    let mut guard = progress.lock().expect("the pack server progress is open");
    let flag = signal.flag(&mut guard);
    if !*flag {
        *flag = true;
        wake.notify_all();
    }
}

/// A progress record with no milestones and no worker result.
#[requires(true)]
#[ensures(
    !ret.accept_ready
        && ret.requests.is_empty()
        && !ret.response_started
        && !ret.write_stalled
        && ret.worker_result.is_none()
)]
fn fresh_pack_progress() -> PackProgress {
    PackProgress {
        accept_ready: false,
        requests: Vec::new(),
        response_started: false,
        write_stalled: false,
        worker_result: None,
    }
}

/// Write every byte.
/// The socket timeout is 100 milliseconds.
/// An interrupt leaves the byte offset unchanged.
/// The stop flag and the hang limit are checked on every pass.
/// The clock is read after each write returns.
/// A positive write at the hang limit or later is a hang.
/// A stall is tried again while the stop flag is false.
/// The first stall before the stop flag records that the write blocked.
/// A stall of 60 seconds with a false stop flag fails the hang limit.
/// The failure text names the wait and says that this limit only stops a hang.
/// A true stop flag ends the write.
#[requires(true)]
#[ensures(true)]
fn write_pack_bytes(
    stream: &mut impl std::io::Write,
    bytes: &[u8],
    stop: &AtomicBool,
    progress: &Mutex<PackProgress>,
    wake: &Condvar,
) -> PackWrite {
    write_pack_bytes_for(stream, bytes, stop, progress, wake, PACK_HANG_LIMIT)
}

/// Write every byte with an explicit hang limit.
/// The clock is read after each write returns.
/// A positive write at the limit or later is a hang.
#[requires(!limit.is_zero())]
#[ensures(true)]
fn write_pack_bytes_for(
    stream: &mut impl std::io::Write,
    bytes: &[u8],
    stop: &AtomicBool,
    progress: &Mutex<PackProgress>,
    wake: &Condvar,
    limit: std::time::Duration,
) -> PackWrite {
    use std::cell::Cell;
    use std::ops::ControlFlow;
    let progressed = Cell::new(std::time::Instant::now());
    jbotci_test_helpers::stub_io::write_bytes_loop(
        stream,
        bytes,
        || {
            if stop.load(AtomicOrdering::Acquire) {
                return ControlFlow::Break(new!(PackWrite::Stopped));
            }
            if progressed.get().elapsed() >= limit {
                panic!("{}", hang_failure_text(PACK_WRITE_WAIT));
            }
            ControlFlow::Continue(())
        },
        |_| {
            if progressed.get().elapsed() >= limit {
                panic!("{}", hang_failure_text(PACK_WRITE_WAIT));
            }
            progressed.set(std::time::Instant::now());
            ControlFlow::Continue(())
        },
        || {
            new!(PackWrite::Broken(
                "the pack server write returned no bytes".to_owned(),
            ))
        },
        |error| {
            if jbotci_test_helpers::stub_io::is_poll_stall(&error) {
                if !stop.load(AtomicOrdering::Acquire) {
                    raise_pack_signal(progress, wake, PackSignal::WriteStalled);
                }
                ControlFlow::Continue(())
            } else {
                ControlFlow::Break(new!(PackWrite::Broken(socket_error_text(&error))))
            }
        },
        || new!(PackWrite::Done),
    )
}

/// Read bytes until the response header ends.
/// The header ends at a blank line.
/// The socket timeout is 100 milliseconds.
/// An interrupt returns to this loop.
/// The hang limit is checked on every pass.
/// A stall is tried again for the same limit.
/// The failure text names the wait and says that this limit only stops a hang.
/// End of file returns the bytes read so far.
#[requires(!limit.is_zero())]
#[ensures(true)]
fn read_pack_response_header_for(
    stream: &mut impl std::io::Read,
    limit: std::time::Duration,
    now: &impl Fn() -> std::time::Instant,
) -> String {
    use std::ops::ControlFlow;
    let started = now();
    jbotci_test_helpers::stub_io::read_bytes_loop(
        stream,
        |_| {
            if now().saturating_duration_since(started) >= limit {
                panic!("{}", hang_failure_text(PACK_HEADER_WAIT));
            }
            ControlFlow::Continue(())
        },
        |bytes| {
            if now().saturating_duration_since(started) >= limit {
                panic!("{}", hang_failure_text(PACK_HEADER_WAIT));
            }
            if bytes.ends_with(b"\r\n\r\n") {
                ControlFlow::Break(String::from_utf8_lossy(bytes).into_owned())
            } else {
                ControlFlow::Continue(())
            }
        },
        |bytes| {
            if now().saturating_duration_since(started) >= limit {
                panic!("{}", hang_failure_text(PACK_HEADER_WAIT));
            }
            String::from_utf8_lossy(&bytes).into_owned()
        },
        |error| {
            if jbotci_test_helpers::stub_io::is_poll_stall(&error) {
                ControlFlow::Continue(())
            } else {
                panic!("the pack response header failed: {error}")
            }
        },
    )
}

/// Read the response header from a pack client socket.
/// The hang limit is 60 seconds.
#[requires(true)]
#[ensures(true)]
fn read_pack_response_header(stream: &mut std::net::TcpStream) -> String {
    let started = std::time::Instant::now();
    if started.elapsed() >= PACK_HANG_LIMIT {
        panic!("{}", hang_failure_text(PACK_HEADER_WAIT));
    }
    let remaining = PACK_HANG_LIMIT.saturating_sub(started.elapsed());
    let poll = PACK_SOCKET_POLL.min(remaining);
    if poll.is_zero() {
        panic!("{}", hang_failure_text(PACK_HEADER_WAIT));
    }
    stream
        .set_read_timeout(Some(poll))
        .unwrap_or_else(|error| panic!("the pack client accepts a read timeout: {error}"));
    let remaining = PACK_HANG_LIMIT.saturating_sub(started.elapsed());
    if remaining.is_zero() {
        panic!("{}", hang_failure_text(PACK_HEADER_WAIT));
    }
    read_pack_response_header_for(stream, remaining, &std::time::Instant::now)
}

/// Read one file chunk.
/// The stop flag is checked once.
/// A local file read does not retry an interrupt.
/// `Ok(None)` means the stop flag is true.
#[requires(true)]
#[ensures(true)]
fn read_pack_file_chunk(
    file: &mut impl std::io::Read,
    buf: &mut [u8],
    stop: &AtomicBool,
) -> Result<Option<usize>, String> {
    if stop.load(AtomicOrdering::Acquire) {
        return Ok(None);
    }
    match file.read(buf) {
        Ok(count) => Ok(Some(count)),
        Err(error) => Err(format!("the pack server file read failed: {error}")),
    }
}

/// A reader that fails once with a reset.
#[invariant(true)]
struct ResetOnce {
    calls: usize,
}

impl std::io::Read for ResetOnce {
    #[requires(true)]
    #[ensures(ret.is_err())]
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        self.calls += 1;
        Err(std::io::Error::new(
            std::io::ErrorKind::ConnectionReset,
            "injected reset",
        ))
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn read_pack_line_returns_to_the_stop_flag_on_persistent_interrupts() {
    let stop = Arc::new(AtomicBool::new(false));
    let mut reader = jbotci_test_helpers::stub_io::StopThenInterrupt::new(Arc::clone(&stop));
    match read_pack_line(&mut reader, &stop).into_data() {
        data!(PackRead::Stopped) => {}
        _ => panic!("the pack line returns to the stop flag"),
    }
    assert!(reader.calls() < 5, "calls={}", reader.calls());
}

/// A reader that always returns Interrupted.
#[invariant(true)]
struct AlwaysInterrupt {
    calls: usize,
}

impl std::io::Read for AlwaysInterrupt {
    #[requires(true)]
    #[ensures(ret.is_err())]
    fn read(&mut self, _buf: &mut [u8]) -> std::io::Result<usize> {
        self.calls = self.calls.saturating_add(1);
        if self.calls > 10_000 {
            panic!(
                "the interrupted reader was called more than 10000 times. A broken deadline loop must stop"
            );
        }
        Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "injected interrupt",
        ))
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn read_pack_response_header_reaches_a_100_ms_limit_on_persistent_interrupts() {
    // The clock moves 1 ms on each check.
    // The check runs once before the loop and once before each read.
    // A 100 ms limit therefore stops after about 100 reads.
    // 400 reads is four times that count.
    // A longer limit fails this bound. The wall clock does not.
    let mut reader = AlwaysInterrupt { calls: 0 };
    let origin = std::time::Instant::now();
    let ticks = std::cell::Cell::new(0u64);
    let now = || {
        let tick = ticks.get();
        ticks.set(tick.saturating_add(1));
        origin + std::time::Duration::from_millis(tick)
    };
    let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        read_pack_response_header_for(&mut reader, std::time::Duration::from_millis(100), &now);
    }));
    let message = panic_payload_text(result.expect_err("the hang limit fires"));
    assert_eq!(message, hang_failure_text(PACK_HEADER_WAIT));
    assert!(reader.calls > 0, "the reader must be polled");
    assert!(
        reader.calls <= 400,
        "a 100 ms limit took {} reads",
        reader.calls
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn write_pack_bytes_keeps_the_offset_across_interrupts() {
    let mut writer = jbotci_test_helpers::stub_io::ScriptedWrite::new(vec![
        Err(std::io::ErrorKind::Interrupted),
        Ok(1),
        Err(std::io::ErrorKind::Interrupted),
        Ok(3),
    ]);
    let stop = AtomicBool::new(false);
    let progress = Mutex::new(fresh_pack_progress());
    let wake = Condvar::new();
    match write_pack_bytes(&mut writer, b"abcd", &stop, &progress, &wake).into_data() {
        data!(PackWrite::Done) => {}
        _ => panic!("the pack write finishes"),
    }
    assert_eq!(writer.written(), b"abcd");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn write_pack_bytes_rejects_a_write_after_the_deadline() {
    // The pre-write check passes.
    // The write finishes after the limit.
    // The result is a hang.
    let limit = std::time::Duration::from_millis(40);
    let stop = AtomicBool::new(false);
    let progress = Mutex::new(fresh_pack_progress());
    let wake = Condvar::new();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut writer = LatePackBytes {
            delay: limit + std::time::Duration::from_millis(80),
            paused: false,
            payload: 0,
        };
        let _ = write_pack_bytes_for(&mut writer, b"abcd", &stop, &progress, &wake, limit);
    }));
    let message = panic_payload_text(caught.expect_err("a late write is a hang"));
    assert_eq!(message, hang_failure_text(PACK_WRITE_WAIT));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn write_pack_bytes_returns_to_the_stop_flag_on_persistent_interrupts() {
    let stop = Arc::new(AtomicBool::new(false));
    let mut writer = jbotci_test_helpers::stub_io::StopThenInterrupt::new(Arc::clone(&stop));
    let progress = Mutex::new(fresh_pack_progress());
    let wake = Condvar::new();
    match write_pack_bytes(&mut writer, b"abcd", &stop, &progress, &wake).into_data() {
        data!(PackWrite::Stopped) => {}
        _ => panic!("the pack write returns to the stop flag"),
    }
    assert!(writer.calls() < 5, "calls={}", writer.calls());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn read_pack_file_chunk_returns_an_interrupt() {
    let stop = Arc::new(AtomicBool::new(false));
    let mut reader = jbotci_test_helpers::stub_io::StopThenInterrupt::new(Arc::clone(&stop));
    let mut buf = [0_u8; 8];
    let error = read_pack_file_chunk(&mut reader, &mut buf, &stop)
        .expect_err("one interrupt is the file read error");
    assert!(error.contains("injected interrupt"), "{error}");
    assert_eq!(reader.calls(), 1);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn call_until_stop_returns_one_interrupt() {
    let stop = Arc::new(AtomicBool::new(false));
    let mut calls = 0_u32;
    let error = jbotci_test_helpers::stub_io::call_until_stop(&stop, || {
        calls += 1;
        stop.store(true, AtomicOrdering::Release);
        Err(std::io::Error::new(
            std::io::ErrorKind::Interrupted,
            "injected interrupt",
        ))
    })
    .expect_err("one interrupt is the error");
    assert_eq!(error.kind(), std::io::ErrorKind::Interrupted);
    assert_eq!(calls, 1);
}

/// A reader or writer that pauses once and then returns one scripted result.
/// `payload` 0 means end of file.
/// Any other payload is one byte.
#[invariant(true)]
struct LatePackBytes {
    delay: std::time::Duration,
    paused: bool,
    payload: u8,
}

impl std::io::Read for LatePackBytes {
    #[requires(true)]
    #[ensures(true)]
    fn read(&mut self, buf: &mut [u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if !self.paused {
            self.paused = true;
            std::thread::sleep(self.delay);
        }
        if self.payload == 0 {
            return Ok(0);
        }
        buf[0] = self.payload;
        self.payload = 0;
        Ok(1)
    }
}

impl std::io::Write for LatePackBytes {
    #[requires(true)]
    #[ensures(true)]
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        if buf.is_empty() {
            return Ok(0);
        }
        if !self.paused {
            self.paused = true;
            std::thread::sleep(self.delay);
        }
        Ok(buf.len())
    }

    #[requires(true)]
    #[ensures(true)]
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn read_pack_line_retries_an_interrupted_read() {
    // One interrupt comes before each byte.
    // A read path that stops on Interrupted fails this test.
    let head = b"GET /pack HTTP/1.1\r\n";
    let mut reader = jbotci_test_helpers::stub_io::InterruptBeforeEachByte::new(head);
    let stop = AtomicBool::new(false);
    match read_pack_line(&mut reader, &stop).into_data() {
        data!(PackRead::Line(text)) => assert_eq!(text, "GET /pack HTTP/1.1\r\n"),
        _ => panic!("the pack line is complete"),
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn read_pack_line_rejects_a_byte_after_the_deadline() {
    // The pre-read check passes.
    // The byte arrives after the limit.
    // The line is a hang.
    let limit = std::time::Duration::from_millis(40);
    let stop = AtomicBool::new(false);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut reader = LatePackBytes {
            delay: limit + std::time::Duration::from_millis(80),
            paused: false,
            payload: b'\n',
        };
        let _ = read_pack_line_for(&mut reader, &stop, limit);
    }));
    let message = panic_payload_text(caught.expect_err("a late byte is a hang"));
    assert_eq!(message, hang_failure_text(PACK_LINE_WAIT));

    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut reader = LatePackBytes {
            delay: limit + std::time::Duration::from_millis(80),
            paused: false,
            payload: 0,
        };
        let _ = read_pack_line_for(&mut reader, &stop, limit);
    }));
    let message = panic_payload_text(caught.expect_err("late end of file is a hang"));
    assert_eq!(message, hang_failure_text(PACK_LINE_WAIT));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn read_pack_line_reports_one_reset() {
    // The reset is not an interrupt.
    // The helper must not call the reader again.
    let mut reader = ResetOnce { calls: 0 };
    let stop = AtomicBool::new(false);
    match read_pack_line(&mut reader, &stop).into_data() {
        data!(PackRead::Broken(message)) => assert!(message.contains("injected reset")),
        _ => panic!("the pack line reports the reset"),
    }
    assert_eq!(reader.calls, 1);
}

#[invariant(::Status { code, reason, .. } => *code >= 100 && !reason.is_empty())]
#[derive(Clone)]
enum PackOverride {
    Status {
        code: u16,
        reason: String,
        body: Vec<u8>,
    },
    DropConnection,
}

#[invariant(true)]
struct PackServer {
    address: std::net::SocketAddr,
    progress: Arc<Mutex<PackProgress>>,
    overrides: Arc<Mutex<HashMap<String, PackOverride>>>,
    wake: Arc<Condvar>,
    stop: Arc<AtomicBool>,
    worker: Option<JoinHandle<Result<(), String>>>,
}

impl PackServer {
    #[requires(root.is_dir())]
    #[ensures(ret.worker.is_some())]
    fn start(root: PathBuf) -> Self {
        let listener = jbotci_test_helpers::stub_io::bind_loopback(TcpListener::bind)
            .expect("bind the pack server to a free loopback port");
        listener.set_nonblocking(true).unwrap_or_else(|error| {
            panic!("the pack server socket accepts nonblocking mode: {error}")
        });
        let address = listener
            .local_addr()
            .expect("the pack server has a local address");
        let progress = Arc::new(Mutex::new(fresh_pack_progress()));
        let overrides = Arc::new(Mutex::new(HashMap::<String, PackOverride>::new()));
        let wake = Arc::new(Condvar::new());
        let stop = Arc::new(AtomicBool::new(false));
        let worker_progress = Arc::clone(&progress);
        let worker_overrides = Arc::clone(&overrides);
        let worker_wake = Arc::clone(&wake);
        let worker_stop = Arc::clone(&stop);
        let worker = std::thread::spawn(move || -> Result<(), String> {
            let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(
                || -> Result<(), String> {
                    // The listener does not block in accept.
                    // The first WouldBlock poll records that the accept loop is running.
                    // Each pass reads the stop flag.
                    // Shutdown can join without a wakeup connection.
                    // An interrupted accept is tried again.
                    // Any other socket error stops the worker and names the error.
                    'accept: while !worker_stop.load(AtomicOrdering::Acquire) {
                        let (mut stream, _) = match listener.accept() {
                            Ok(connection) => connection,
                            Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                                raise_pack_signal(
                                    &worker_progress,
                                    &worker_wake,
                                    PackSignal::AcceptReady,
                                );
                                std::thread::sleep(std::time::Duration::from_millis(2));
                                continue;
                            }
                            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {
                                continue;
                            }
                            Err(error) => {
                                return Err(format!("the pack server accept failed: {error}"));
                            }
                        };
                        // On macOS and BSD, an accepted socket keeps the nonblocking mode of the listener.
                        // A nonblocking read returns WouldBlock.
                        // Set this socket to blocking mode before the read.
                        // The socket timeout is 100 milliseconds.
                        // An interrupt returns to the stop flag.
                        if !jbotci_test_helpers::stub_io::call_until_stop(&worker_stop, || {
                            stream.set_nonblocking(false)
                        })
                        .map_err(|error| {
                            format!(
                                "the pack server accepted socket did not become blocking: {error}"
                            )
                        })? {
                            break;
                        }
                        if !jbotci_test_helpers::stub_io::call_until_stop(&worker_stop, || {
                            stream.set_read_timeout(Some(PACK_SOCKET_POLL))
                        })
                        .map_err(|error| {
                            format!("the pack server accepted socket has no read timeout: {error}")
                        })? {
                            break;
                        }
                        if !jbotci_test_helpers::stub_io::call_until_stop(&worker_stop, || {
                            stream.set_write_timeout(Some(PACK_SOCKET_POLL))
                        })
                        .map_err(|error| {
                            format!("the pack server accepted socket has no write timeout: {error}")
                        })? {
                            break;
                        }
                        let line = match read_pack_line(&mut stream, &worker_stop).into_data() {
                            data!(PackRead::Line(line)) => line,
                            data!(PackRead::Stopped) => break,
                            data!(PackRead::End) => continue,
                            data!(PackRead::Broken(message)) => {
                                return Err(format!("the pack server read failed: {message}"));
                            }
                        };
                        let mut parts = line.split_whitespace();
                        let method = parts.next().unwrap_or("");
                        if method != "GET" {
                            return Err(format!(
                                "the pack server saw a request that is not GET: {line}"
                            ));
                        }
                        let Some(relative) = parts.next() else {
                            return Err(format!("the pack server request has no path: {line}"));
                        };
                        let relative = relative.trim_start_matches('/').to_owned();
                        // Record the request, then wake a test that waits for it.
                        // The request list and the worker result share one mutex.
                        {
                            let mut progress = worker_progress
                                .lock()
                                .expect("the pack server request list is open");
                            progress.requests.push(relative.clone());
                            worker_wake.notify_one();
                        }
                        loop {
                            match read_pack_line(&mut stream, &worker_stop).into_data() {
                                data!(PackRead::Stopped) => break 'accept,
                                data!(PackRead::Broken(message)) => {
                                    return Err(format!("the pack server read failed: {message}"));
                                }
                                data!(PackRead::End) => break,
                                data!(PackRead::Line(header)) if header == "\r\n" => break,
                                data!(PackRead::Line(_)) => {}
                            }
                        }
                        let override_reply = worker_overrides
                            .lock()
                            .expect("the pack server overrides are open")
                            .get(&relative)
                            .cloned();
                        if let Some(reply) = override_reply {
                            match reply.into_data() {
                                data!(PackOverride::DropConnection) => {
                                    drop(stream);
                                    continue;
                                }
                                data!(PackOverride::Status { code, reason, body }) => {
                                    let header = format!(
                                        "HTTP/1.1 {code} {reason}\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                                        body.len()
                                    );
                                    raise_pack_signal(
                                        &worker_progress,
                                        &worker_wake,
                                        PackSignal::ResponseStarted,
                                    );
                                    match write_pack_bytes(
                                        &mut stream,
                                        header.as_bytes(),
                                        &worker_stop,
                                        &worker_progress,
                                        &worker_wake,
                                    )
                                    .into_data()
                                    {
                                        data!(PackWrite::Done) => {}
                                        data!(PackWrite::Stopped) => break,
                                        data!(PackWrite::Broken(message)) => {
                                            return Err(format!(
                                                "the pack server write failed: {message}"
                                            ));
                                        }
                                    }
                                    if !body.is_empty() {
                                        match write_pack_bytes(
                                            &mut stream,
                                            &body,
                                            &worker_stop,
                                            &worker_progress,
                                            &worker_wake,
                                        )
                                        .into_data()
                                        {
                                            data!(PackWrite::Done) => {}
                                            data!(PackWrite::Stopped) => break,
                                            data!(PackWrite::Broken(message)) => {
                                                return Err(format!(
                                                    "the pack server write failed: {message}"
                                                ));
                                            }
                                        }
                                    }
                                    continue;
                                }
                            }
                        }
                        let path =
                            root.join(safe_pack_relative_path(&relative).map_err(|error| {
                                format!("the pack server path is not safe: {error}")
                            })?);
                        let mut file = match File::open(&path) {
                    Ok(file) => file,
                    Err(error) if error.kind() == std::io::ErrorKind::NotFound => {
                        match write_pack_bytes(
                            &mut stream,
                            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                            &worker_stop,
                            &worker_progress,
                            &worker_wake,
                        )
                        .into_data()
                        {
                            data!(PackWrite::Stopped) => break,
                            data!(PackWrite::Done) => continue,
                            data!(PackWrite::Broken(message)) => {
                                return Err(format!("the pack server write failed: {message}"));
                            }
                        }
                    }
                    Err(error) => {
                        return Err(format!(
                            "the pack server cannot open {}: {error}",
                            path.display()
                        ));
                    }
                };
                        let length = file.metadata().map_err(|error| {
                            format!("the pack server file length failed: {error}")
                        })?;
                        let header = format!(
                            "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                            length.len()
                        );
                        // io::copy uses sendfile for a file and a socket.
                        // sendfile ignores the write timeout.
                        // Each chunk uses the 100 millisecond timeout.
                        // The record is set immediately before the first header write.
                        raise_pack_signal(
                            &worker_progress,
                            &worker_wake,
                            PackSignal::ResponseStarted,
                        );
                        match write_pack_bytes(
                            &mut stream,
                            header.as_bytes(),
                            &worker_stop,
                            &worker_progress,
                            &worker_wake,
                        )
                        .into_data()
                        {
                            data!(PackWrite::Done) => {}
                            data!(PackWrite::Stopped) => break,
                            data!(PackWrite::Broken(message)) => {
                                return Err(format!("the pack server write failed: {message}"));
                            }
                        }
                        let mut buf = [0_u8; 64 * 1024];
                        loop {
                            let count =
                                match read_pack_file_chunk(&mut file, &mut buf, &worker_stop)? {
                                    Some(0) => break,
                                    Some(count) => count,
                                    None => break 'accept,
                                };
                            match write_pack_bytes(
                                &mut stream,
                                &buf[..count],
                                &worker_stop,
                                &worker_progress,
                                &worker_wake,
                            )
                            .into_data()
                            {
                                data!(PackWrite::Done) => {}
                                data!(PackWrite::Stopped) => break 'accept,
                                data!(PackWrite::Broken(message)) => {
                                    return Err(format!("the pack server write failed: {message}"));
                                }
                            }
                        }
                    }
                    Ok(())
                },
            ));
            let result = match outcome {
                Ok(result) => result,
                Err(payload) => Err(pack_server_panic_message(payload)),
            };
            publish_pack_worker_result(&worker_progress, &worker_wake, &result);
            result
        });
        Self {
            address,
            progress,
            overrides,
            wake,
            stop,
            worker: Some(worker),
        }
    }

    #[requires(!relative.is_empty())]
    #[ensures(true)]
    fn set_override(&self, relative: &str, reply: PackOverride) {
        self.overrides
            .lock()
            .expect("the pack server overrides are open")
            .insert(relative.to_owned(), reply);
    }

    #[requires(true)]
    #[ensures(true)]
    fn clear_overrides(&self) {
        self.overrides
            .lock()
            .expect("the pack server overrides are open")
            .clear();
    }

    #[requires(true)]
    #[ensures(true)]
    fn take_requests(&self) -> Vec<String> {
        let mut progress = self
            .progress
            .lock()
            .expect("the pack server request list is open");
        std::mem::take(&mut progress.requests)
    }

    /// Stop the worker and return its result.
    /// The listener and each socket read and write return control to the stop flag.
    #[requires(true)]
    #[ensures(self.worker.is_none())]
    fn shutdown(&mut self) -> Result<(), String> {
        self.stop.store(true, AtomicOrdering::Release);
        let Some(worker) = self.worker.take() else {
            return Ok(());
        };
        worker.join().map_err(pack_server_panic_message)?
    }
}

/// The text of a panic payload.
/// The text is not empty.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn panic_payload_text(payload: Box<dyn std::any::Any + Send>) -> String {
    jbotci_interrupt::panic_message(payload.as_ref(), "the worker panicked")
}

/// Publish a worker result and wake every pack wait.
/// The result is stored in the same mutex as the milestones.
#[requires(true)]
#[ensures(true)]
fn publish_pack_worker_result(
    progress: &Mutex<PackProgress>,
    wake: &Condvar,
    result: &Result<(), String>,
) {
    let mut guard = progress
        .lock()
        .expect("the pack server worker result is open");
    guard.worker_result = Some(result.clone());
    wake.notify_all();
}

/// The text for a worker result that ends a wait.
/// An error uses the worker text.
/// A clean finish uses the hang text, which names `what`.
/// The text is not empty.
#[requires(!what.is_empty())]
#[ensures(!ret.is_empty())]
fn pack_wait_failure_text(result: &Result<(), String>, what: &str) -> String {
    match result {
        Err(error) if !error.is_empty() => error.clone(),
        Err(_) | Ok(()) => hang_failure_text(what),
    }
}

/// Wait until a milestone is set.
/// The milestone and the worker result share one mutex.
/// The clock is read before the milestone is tested.
/// A milestone at the limit or later is a hang.
/// A worker error at that limit stays the worker error.
/// The milestone is unset in that case.
/// The hook runs after the predicate and before the sleep.
/// The wait reads the clock and both values again before it sleeps.
/// A worker error fails this wait only while the milestone is unset.
/// The sleep stops at the remaining time.
/// `what` names the milestone in a failure text.
#[requires(!limit.is_zero())]
#[requires(!what.is_empty())]
#[ensures(true)]
fn wait_for_pack_milestone(
    progress: &Mutex<PackProgress>,
    wake: &Condvar,
    limit: std::time::Duration,
    what: &str,
    still_waiting: impl Fn(&PackProgress) -> bool,
    mut before_sleep: impl FnMut(&mut PackProgress),
) {
    let started = std::time::Instant::now();
    let mut guard = progress.lock().expect("the pack server milestone is open");
    let failure = loop {
        if started.elapsed() >= limit {
            if still_waiting(&guard) {
                if let Some(result) = guard.worker_result.clone() {
                    break pack_wait_failure_text(&result, what);
                }
            }
            break hang_failure_text(what);
        }
        if !still_waiting(&guard) {
            return;
        }
        if let Some(result) = guard.worker_result.clone() {
            break pack_wait_failure_text(&result, what);
        }
        before_sleep(&mut guard);
        if started.elapsed() >= limit {
            if still_waiting(&guard) {
                if let Some(result) = guard.worker_result.clone() {
                    break pack_wait_failure_text(&result, what);
                }
            }
            break hang_failure_text(what);
        }
        if !still_waiting(&guard) {
            return;
        }
        if let Some(result) = guard.worker_result.clone() {
            break pack_wait_failure_text(&result, what);
        }
        let remaining = limit.saturating_sub(started.elapsed());
        if remaining.is_zero() {
            break hang_failure_text(what);
        }
        PACK_WAIT_ENTRIES.with(|count| count.set(count.get().saturating_add(1)));
        let (next, waited) = wake
            .wait_timeout(guard, remaining)
            .expect("the pack server milestone is open");
        if waited.timed_out() {
            PACK_WAIT_TIMEOUTS.with(|count| count.set(count.get().saturating_add(1)));
        }
        guard = next;
    };
    // Release the mutex before the worker publishes its result during cleanup.
    drop(guard);
    panic!("{failure}");
}

#[requires(true)]
#[ensures(ret.starts_with("the pack server thread panicked"))]
fn pack_server_panic_message(payload: Box<dyn std::any::Any + Send>) -> String {
    jbotci_test_helpers::stub_io::prefixed_panic_message(
        payload.as_ref(),
        "the pack server thread panicked",
    )
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pack_server_shutdown_joins_without_a_client() {
    // No client connects.
    // The test waits until the accept loop records its first poll.
    // The accept loop reads the stop flag.
    // Shutdown returns without a wakeup connection.
    let root = setup_test_dir();
    let mut server = PackServer::start(root.path().to_owned());
    wait_for_pack_signal(&server, PackSignal::AcceptReady);
    server
        .shutdown()
        .expect("the pack server thread finishes cleanly");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pack_server_joins_during_milestone_timeout() {
    let root = setup_test_dir();
    let server = PackServer::start(root.path().to_owned());
    wait_for_pack_signal(&server, PackSignal::AcceptReady);
    let progress = Arc::clone(&server.progress);

    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let server = server;
        wait_for_pack_milestone(
            &server.progress,
            &server.wake,
            std::time::Duration::from_millis(1),
            PACK_REQUEST_WAIT,
            |state| state.requests.is_empty(),
            |_| {},
        );
    }));

    let message = panic_payload_text(caught.expect_err("the request wait expires"));
    assert_eq!(message, hang_failure_text(PACK_REQUEST_WAIT));
    assert_eq!(progress.lock().unwrap().worker_result, Some(Ok(())));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pack_worker_panic_wakes_a_milestone_wait() {
    // The publisher waits until this wait is about to sleep.
    // It then stores the worker error and wakes the wait.
    // A wake returns before the limit, so the timeout count stays at zero.
    // 30 s only fails a wait that never sees that wake.
    let progress = Arc::new(Mutex::new(fresh_pack_progress()));
    let wake = Arc::new(Condvar::new());
    let entered = Arc::new(AtomicBool::new(false));
    let progress_worker = Arc::clone(&progress);
    let wake_worker = Arc::clone(&wake);
    let entered_worker = Arc::clone(&entered);
    let publisher = std::thread::spawn(move || {
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        while !entered_worker.load(AtomicOrdering::Acquire) {
            if std::time::Instant::now() >= deadline {
                panic!("the milestone wait did not reach its sleep");
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        let payload = std::panic::catch_unwind(|| panic!("pack worker sentinel"))
            .expect_err("the worker panics");
        let result = Err(pack_server_panic_message(payload));
        publish_pack_worker_result(&progress_worker, &wake_worker, &result);
    });
    let _ = take_pack_wait_counts();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        wait_for_pack_milestone(
            &progress,
            &wake,
            std::time::Duration::from_secs(30),
            PACK_ACCEPT_WAIT,
            |state| !state.accept_ready,
            |_| {
                entered.store(true, AtomicOrdering::Release);
            },
        );
    }));
    publisher.join().expect("the publisher finishes");
    let (entries, timeouts) = take_pack_wait_counts();
    assert_eq!(
        timeouts, 0,
        "the wake must arrive before the hang limit. entries={entries}"
    );
    let message = panic_payload_text(caught.expect_err("the wait reports the worker panic"));
    assert!(message.contains("pack worker sentinel"), "{message}");
    assert!(
        !message.contains("this limit only stops a hang"),
        "{message}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pack_wait_sees_a_result_published_before_sleep() {
    // The predicate sees an unset milestone and no worker result.
    // The hook then stores the worker error.
    // The wait reads that error before it sleeps.
    let progress = Mutex::new(fresh_pack_progress());
    let wake = Condvar::new();
    let _ = take_pack_wait_counts();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        wait_for_pack_milestone(
            &progress,
            &wake,
            std::time::Duration::from_secs(5),
            PACK_ACCEPT_WAIT,
            |state| !state.accept_ready,
            |state| {
                state.worker_result = Some(Err("connection reset".to_owned()));
            },
        );
    }));
    let (entries, _timeouts) = take_pack_wait_counts();
    assert_eq!(
        entries, 0,
        "a result stored before sleep must be seen before the wait"
    );
    let message = panic_payload_text(caught.expect_err("the wait reports the worker error"));
    assert!(message.contains("connection reset"), "{message}");
    assert!(
        !message.contains("this limit only stops a hang"),
        "{message}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pack_wait_rejects_a_milestone_after_the_deadline() {
    // The first pass sees no milestone.
    // The hook then sets the milestone after the limit.
    // The next pass reads the clock before it tests the milestone.
    // The milestone is a hang.
    let progress = Mutex::new(fresh_pack_progress());
    let wake = Condvar::new();
    let limit = std::time::Duration::from_millis(40);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        wait_for_pack_milestone(
            &progress,
            &wake,
            limit,
            PACK_ACCEPT_WAIT,
            |state| !state.accept_ready,
            |state| {
                std::thread::sleep(limit + std::time::Duration::from_millis(80));
                state.accept_ready = true;
            },
        );
    }));
    let message = panic_payload_text(caught.expect_err("a late milestone is a hang"));
    assert_eq!(message, hang_failure_text(PACK_ACCEPT_WAIT));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pack_wait_keeps_a_worker_error_at_the_deadline() {
    // The hook sleeps past the limit and then stores the worker error.
    // The milestone stays unset.
    // The wait reports the worker error.
    let progress = Mutex::new(fresh_pack_progress());
    let wake = Condvar::new();
    let limit = std::time::Duration::from_millis(40);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        wait_for_pack_milestone(
            &progress,
            &wake,
            limit,
            PACK_ACCEPT_WAIT,
            |state| !state.accept_ready,
            |state| {
                std::thread::sleep(limit + std::time::Duration::from_millis(80));
                state.worker_result = Some(Err("connection reset".to_owned()));
            },
        );
    }));
    let message = panic_payload_text(caught.expect_err("a late worker error stays that error"));
    assert!(message.contains("connection reset"), "{message}");
    assert!(
        !message.contains("this limit only stops a hang"),
        "{message}"
    );
}

/// Close the socket with a reset.
/// Linux linger of zero sends that reset.
#[cfg(target_os = "linux")]
#[requires(true)]
#[ensures(true)]
fn close_with_reset(stream: &std::net::TcpStream) {
    use std::os::fd::AsRawFd;
    let linger = libc::linger {
        l_onoff: 1,
        l_linger: 0,
    };
    let result = unsafe {
        libc::setsockopt(
            stream.as_raw_fd(),
            libc::SOL_SOCKET,
            libc::SO_LINGER,
            (&linger as *const libc::linger).cast(),
            std::mem::size_of::<libc::linger>() as libc::socklen_t,
        )
    };
    assert_eq!(result, 0, "the pack client sets linger");
}

#[cfg(target_os = "linux")]
#[test]
#[requires(true)]
#[ensures(true)]
fn pack_server_read_error_wakes_the_request_wait() {
    let root = setup_test_dir();
    let server = PackServer::start(root.path().to_owned());
    wait_for_pack_signal(&server, PackSignal::AcceptReady);
    let client = std::net::TcpStream::connect(server.address).expect("the pack client connects");
    std::thread::sleep(std::time::Duration::from_millis(50));
    close_with_reset(&client);
    drop(client);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        wait_for_pack_request(&server);
    }));
    let message = panic_payload_text(caught.expect_err("the worker error reaches the wait"));
    assert!(message.contains("the pack server read failed"), "{message}");
    assert!(
        !message.contains("this limit only stops a hang"),
        "{message}"
    );
}

/// True for the root user.
/// Root can read a file whose mode is 000.
#[cfg(unix)]
#[requires(true)]
#[ensures(true)]
fn pack_test_euid_is_root() -> bool {
    unsafe { libc::geteuid() == 0 }
}

/// One step of the pack client receive loop.
/// `Closed` is end of file or the expected reset.
/// `Bytes` is a nonempty read.
/// `Retry` is an interrupt, a timeout, or a would-block result.
/// `Failed` carries any other socket error.
/// That text is not empty.
#[invariant(::Bytes(count) => *count > 0)]
#[invariant(::Failed(message) => !message.is_empty())]
enum PackReceiveStep {
    Closed,
    Bytes(usize),
    Retry,
    Failed(String),
}

/// Classify one pack client read.
/// End of file and the expected reset are closure.
/// Any other socket error keeps its cause.
#[requires(true)]
#[ensures(true)]
fn pack_receive_step(read: std::io::Result<usize>) -> PackReceiveStep {
    match read {
        Ok(0) => new!(PackReceiveStep::Closed),
        Ok(count) => new!(PackReceiveStep::Bytes(count)),
        Err(error)
            if error.kind() == std::io::ErrorKind::Interrupted
                || jbotci_test_helpers::stub_io::is_poll_stall(&error) =>
        {
            new!(PackReceiveStep::Retry)
        }
        Err(error) if error.kind() == std::io::ErrorKind::ConnectionReset => {
            new!(PackReceiveStep::Closed)
        }
        Err(error) => new!(PackReceiveStep::Failed(socket_error_text(&error))),
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pack_receive_reports_a_socket_error_with_its_cause() {
    match pack_receive_step(Err(std::io::Error::new(
        std::io::ErrorKind::PermissionDenied,
        "injected permission",
    )))
    .into_data()
    {
        data!(PackReceiveStep::Failed(message)) => {
            assert!(message.contains("injected permission"), "{message}");
        }
        _ => panic!("the socket error keeps its cause"),
    }
    match pack_receive_step(Ok(0)).into_data() {
        data!(PackReceiveStep::Closed) => {}
        _ => panic!("end of file is closure"),
    }
    match pack_receive_step(Ok(4)).into_data() {
        data!(PackReceiveStep::Bytes(4)) => {}
        _ => panic!("a nonempty read keeps its count"),
    }
    match pack_receive_step(Err(std::io::Error::new(
        std::io::ErrorKind::ConnectionReset,
        "reset",
    )))
    .into_data()
    {
        data!(PackReceiveStep::Closed) => {}
        _ => panic!("the expected reset is closure"),
    }
    for kind in [
        std::io::ErrorKind::WouldBlock,
        std::io::ErrorKind::TimedOut,
        std::io::ErrorKind::Interrupted,
    ] {
        match pack_receive_step(Err(std::io::Error::new(kind, "again"))).into_data() {
            data!(PackReceiveStep::Retry) => {}
            _ => panic!("the receive loop retries {kind:?}"),
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pack_client_rejects_a_read_after_the_deadline() {
    // The pre-read check passes.
    // The byte arrives after the deadline.
    // End of file after the deadline is the same hang.
    let limit = std::time::Duration::from_millis(40);
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut reader = LatePackBytes {
            delay: limit + std::time::Duration::from_millis(80),
            paused: false,
            payload: b'x',
        };
        let deadline = std::time::Instant::now() + limit;
        let _ = read_pack_client_until_close(&mut reader, deadline, |_stream, _remaining| Ok(()));
    }));
    let message = panic_payload_text(caught.expect_err("late bytes are a hang"));
    assert!(
        message.contains(&hang_failure_text(PACK_CLOSE_WAIT)),
        "{message}"
    );

    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let mut reader = LatePackBytes {
            delay: limit + std::time::Duration::from_millis(80),
            paused: false,
            payload: 0,
        };
        let deadline = std::time::Instant::now() + limit;
        let _ = read_pack_client_until_close(&mut reader, deadline, |_stream, _remaining| Ok(()));
    }));
    let message = panic_payload_text(caught.expect_err("late end of file is a hang"));
    assert!(
        message.contains(&hang_failure_text(PACK_CLOSE_WAIT)),
        "{message}"
    );
}

/// Read until the pack server closes the socket.
/// The clock is read after each read returns.
/// End of file or bytes at the deadline or later are a hang.
/// An interrupt, a timeout, or a would-block result tries again.
/// Any other socket error reports its cause.
#[requires(true)]
#[ensures(true)]
fn read_pack_client_until_close<S, F>(
    stream: &mut S,
    deadline: std::time::Instant,
    mut set_timeout: F,
) -> Vec<u8>
where
    S: std::io::Read,
    F: FnMut(&mut S, std::time::Duration) -> std::io::Result<()>,
{
    let mut buf = [0_u8; 128];
    loop {
        let now = std::time::Instant::now();
        if now >= deadline {
            panic!("{}", hang_failure_text(PACK_CLOSE_WAIT));
        }
        let remaining = deadline.saturating_duration_since(now);
        if remaining.is_zero() {
            panic!("{}", hang_failure_text(PACK_CLOSE_WAIT));
        }
        match set_timeout(stream, remaining) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => panic!(
                "the pack client sets a read timeout: {}",
                socket_error_text(&error)
            ),
        }
        match pack_receive_step(std::io::Read::read(stream, &mut buf)).into_data() {
            data!(PackReceiveStep::Closed) => {
                if std::time::Instant::now() >= deadline {
                    panic!("{}", hang_failure_text(PACK_CLOSE_WAIT));
                }
                return Vec::new();
            }
            data!(PackReceiveStep::Bytes(count)) => {
                if std::time::Instant::now() >= deadline {
                    panic!("{}", hang_failure_text(PACK_CLOSE_WAIT));
                }
                return buf[..count].to_vec();
            }
            data!(PackReceiveStep::Retry) => continue,
            data!(PackReceiveStep::Failed(message)) => {
                panic!("the pack client read failed: {message}");
            }
        }
    }
}

/// Report a file open error that is not a missing file.
/// A normal user gets that error from a mode of 000.
/// Root can read a mode of 000.
/// For root, the path is a child of a regular file.
/// The response is not HTTP 404.
/// The error names the path and the cause.
#[cfg(unix)]
#[test]
#[requires(true)]
#[ensures(true)]
fn pack_server_reports_an_unreadable_file() {
    use std::os::unix::fs::PermissionsExt;
    let root = setup_test_dir();
    let path = root.path().join("big");
    std::fs::write(&path, b"secret").unwrap();
    let (request, cause): (&'static [u8], &'static str) = if pack_test_euid_is_root() {
        (b"GET /big/child HTTP/1.1\r\n\r\n", "directory")
    } else {
        std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o000)).unwrap();
        (b"GET /big HTTP/1.1\r\n\r\n", "permission")
    };
    let mut server = PackServer::start(root.path().to_owned());
    wait_for_pack_signal(&server, PackSignal::AcceptReady);
    let mut client =
        std::net::TcpStream::connect(server.address).expect("the pack client connects");
    client.write_all(request).expect("the pack client writes");
    wait_for_pack_request(&server);
    // The client reads until the worker closes the socket.
    // That close follows the file open.
    // Shutdown starts after the close, so the stop flag does not skip the open.
    // The receive loop stops at its deadline.
    // End of file and the expected reset are closure.
    // Any other socket error reports its cause.
    // A wall clock of 60 seconds waits for that close.
    // When the close arrives, a correct run returns.
    // When the close does not come, the clock fires.
    // The failure text names the wait and says that this limit only stops a hang.
    let deadline = std::time::Instant::now() + PACK_HANG_LIMIT;
    let bytes = read_pack_client_until_close(&mut client, deadline, |stream, remaining| {
        stream.set_read_timeout(Some(remaining))
    });
    let text = String::from_utf8_lossy(&bytes);
    assert!(!text.contains("404"), "{text}");
    // The worker has already failed. Shutdown joins that thread.
    let error = server
        .shutdown()
        .expect_err("the pack server reports the file error");
    assert!(error.contains("big"), "{error}");
    assert!(error.to_lowercase().contains(cause), "{error}");
    drop(client);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pack_server_returns_404_for_a_missing_file() {
    let root = setup_test_dir();
    let mut server = PackServer::start(root.path().to_owned());
    wait_for_pack_signal(&server, PackSignal::AcceptReady);
    let mut client =
        std::net::TcpStream::connect(server.address).expect("the pack client connects");
    client
        .write_all(b"GET /missing HTTP/1.1\r\n\r\n")
        .expect("the pack client writes");
    let header = read_pack_response_header(&mut client);
    assert!(header.starts_with("HTTP/1.1 404"), "{header}");
    server
        .shutdown()
        .expect("the pack server thread finishes cleanly");
}

/// Wait until the worker sets `signal`.
/// A wall clock of 60 seconds waits with the signal flag.
/// When the flag is true, a correct run returns.
/// When the flag stays false, the clock fires.
/// The failure text names the signal and says that this limit only stops a hang.
#[requires(true)]
#[ensures(true)]
fn wait_for_pack_signal(server: &PackServer, signal: PackSignal) {
    wait_for_pack_milestone(
        &server.progress,
        &server.wake,
        PACK_HANG_LIMIT,
        signal.wait_text(),
        |progress| !signal.is_set(progress),
        |_| {},
    );
}

/// Wait until the worker records one request.
/// A wall clock of 60 seconds waits with the request list.
/// When the record is present, a correct run returns.
/// When the record does not come, the clock fires.
/// The failure text names the wait and says that this limit only stops a hang.
#[requires(true)]
#[ensures(true)]
fn wait_for_pack_request(server: &PackServer) {
    wait_for_pack_milestone(
        &server.progress,
        &server.wake,
        PACK_HANG_LIMIT,
        PACK_REQUEST_WAIT,
        |progress| progress.requests.is_empty(),
        |_| {},
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn pack_server_shutdown_returns_during_a_blocked_write() {
    // The file length is 256 MiB.
    // The client sends the request and reads only the response header.
    // The test waits until a write stalls.
    // A missing stall fails after 60 seconds.
    // The failure text names the wait and says that this limit only stops a hang.
    // The client must receive the response header.
    // The short timeout returns.
    // The worker sees the stop flag.
    // Shutdown returns the worker result.
    let root = setup_test_dir();
    let big = File::create(root.path().join("big")).unwrap();
    big.set_len(256 * 1024 * 1024).unwrap();
    drop(big);
    let mut server = PackServer::start(root.path().to_owned());
    let mut client = loop {
        match std::net::TcpStream::connect(server.address) {
            Ok(stream) => break stream,
            Err(error) if error.kind() == std::io::ErrorKind::Interrupted => continue,
            Err(error) => panic!("the pack client connects: {error}"),
        }
    };
    client.write_all(b"GET /big HTTP/1.1\r\n\r\n").unwrap();
    wait_for_pack_request(&server);
    wait_for_pack_signal(&server, PackSignal::ResponseStarted);
    let header = read_pack_response_header(&mut client);
    assert!(
        header.starts_with("HTTP/1.1 200 OK\r\n") && header.ends_with("\r\n\r\n"),
        "the client received the response header"
    );
    wait_for_pack_signal(&server, PackSignal::WriteStalled);
    let result = server.shutdown();
    drop(client);
    result.expect("the pack server thread finishes cleanly");
}

impl Drop for PackServer {
    #[requires(true)]
    #[ensures(self.worker.is_none())]
    fn drop(&mut self) {
        if let Err(error) = self.shutdown() {
            let _ = std::io::Write::write_fmt(
                &mut std::io::stderr(),
                format_args!("the pack server thread failed during drop: {error}\n"),
            );
        }
    }
}

#[requires(rows > 0)]
#[requires([VLACKU_CORPUS_ID, CUKTA_CORPUS_ID].contains(&id))]
#[ensures(true)]
fn write_fixture_items(path: &Path, id: &str, rows: usize, old: bool) {
    let input_hash = sha256_hex_bytes(if old { b"old input" } else { b"current input" });
    if id == VLACKU_CORPUS_ID {
        let items = (0..rows)
            .map(|row| DictionaryEmbeddingItem {
                entry_index: row,
                word: format!("fixture-{row}"),
                definition_id: row as u64,
                input_hash: input_hash.clone(),
                kind: "gismu".to_owned(),
            })
            .collect::<Vec<_>>();
        write_json_file(path, &items).unwrap();
    } else {
        let items = (0..rows)
            .map(|row| CllEmbeddingItem {
                chunk_index: row,
                input_hash: input_hash.clone(),
            })
            .collect::<Vec<_>>();
        write_json_file(path, &items).unwrap();
    }
}

#[requires(root.is_dir())]
#[ensures(ret.model_key == spec.model_key)]
fn current_fixture(root: &Path, spec: &EmbeddingModelSpec) -> EmbeddingPackManifest {
    let identity = current_native_corpus_identity().unwrap();
    let pack_id = deterministic_pack_id(
        &spec.input_format_version,
        &spec.model_revision,
        &spec.native_sha256,
        &identity.dictionary_fingerprint,
        &identity.cll_fingerprint,
    );
    let pack_dir = pack_root(root, &spec.model_key, &pack_id);
    // Real setup selects the compiled model and corpora. Synthetic unit vectors avoid model inference.
    let mut corpora = Vec::new();
    for (id, rows, fingerprint) in [
        (
            VLACKU_CORPUS_ID,
            identity.dictionary_rows,
            &identity.dictionary_fingerprint,
        ),
        (
            CUKTA_CORPUS_ID,
            identity.cll_rows,
            &identity.cll_fingerprint,
        ),
    ] {
        let prefix = format!("corpora/{id}");
        let items_url = format!("{prefix}/items.json");
        write_fixture_items(&pack_dir.join(&items_url), id, rows, false);
        let mut values = vec![0.0; rows * spec.dimensions];
        for row in values.chunks_exact_mut(spec.dimensions) {
            row[0] = 1.0;
        }
        let shard = write_vector_chunk_file(
            &pack_dir.join(&prefix),
            &prefix,
            "vectors.f32",
            &values,
            spec.dimensions,
        )
        .unwrap();
        corpora.push(CorpusManifest {
            corpus_id: id.to_owned(),
            input_format_version: spec.input_format_version.clone(),
            fingerprint: fingerprint.clone(),
            row_count: rows,
            dimensions: spec.dimensions,
            items_sha256: sha256_hex_file(&pack_dir.join(&items_url)).unwrap(),
            items_url,
            shards: vec![shard],
        });
    }
    let manifest = EmbeddingPackManifest {
        vector_space: native_vector_space_key(),
        model_sha256: Some(spec.native_sha256.clone()),
        build_provenance: None,
        legacy_adoption: None,
        vector_parameters: Some(native_vector_parameters()),
        schema_version: INDEX_SCHEMA_VERSION,
        model_key: spec.model_key.clone(),
        model_revision: spec.model_revision.clone(),
        pack_id,
        input_format_version: spec.input_format_version.clone(),
        built_by: EmbeddingRuntime {
            runtime: "fixture".to_owned(),
            version: "test".to_owned(),
        },
        dimensions: spec.dimensions,
        element_type: "f32le".to_owned(),
        normalized: true,
        distance: "dot".to_owned(),
        compatible_query_runtimes: vec![],
        corpora,
    };
    write_json_file(&pack_dir.join("manifest.json"), &manifest).unwrap();
    write_catalog(root, spec, &manifest.pack_id).unwrap();
    manifest
}

#[test]
#[requires(true)]
#[ensures(true)]
fn skip_validation_with_always_installs_a_pack_that_search_accepts() {
    let remote = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec(DEFAULT_MODEL_KEY).unwrap();
    let desired = current_fixture(remote.path(), &spec);
    let old_id = format!("{}-old", desired.pack_id);
    let mut old = serde_json::to_value(&desired).unwrap();
    old["pack_id"] = serde_json::json!(old_id);
    old.as_object_mut().unwrap().remove("vector_space").unwrap();
    let old_manifest_path = pack_root(index.path(), &spec.model_key, &old_id).join("manifest.json");
    ensure_parent_dir(&old_manifest_path).unwrap();
    write_catalog(index.path(), &spec, &old_id).unwrap();

    let model = model_file_path(models.path(), &spec);
    ensure_parent_dir(&model).unwrap();
    File::create(&model)
        .unwrap()
        .set_len(spec.native_size_bytes)
        .unwrap();
    let mut server = PackServer::start(remote.path().join(INDEX_BASE_VERSION));
    let options = SetupOptions {
        force: false,
        use_precomputed: UsePrecomputed::Always,
        skip_validation: true,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        precomputed_base_url: format!("http://{}", server.address),
        ..SetupOptions::default()
    };
    for (contents, diagnostic) in tests::corrupt_historical_manifest_cases(&old) {
        fs::write(&old_manifest_path, &contents).unwrap();
        let before = tests::snapshot_pack_files(index.path());
        let error = native::setup_embeddings(&options).unwrap_err();
        assert!(matches!(error, EmbeddingError::Json { .. }));
        assert!(error.to_string().contains(diagnostic), "{error}");
        assert_eq!(tests::snapshot_pack_files(index.path()), before);
        assert!(server.progress.lock().unwrap().requests.is_empty());
    }
    write_json_file(&old_manifest_path, &old).unwrap();
    let report = native::setup_embeddings(&options).unwrap();
    assert_eq!(report.index_source, SetupIndexSource::DownloadedPrecomputed);
    assert_eq!(report.pack_id, desired.pack_id);
    let (installed, manifest) = read_latest_pack_manifest(index.path(), &spec.model_key).unwrap();
    assert_eq!(manifest, desired);
    validate_pack_dir(&installed).unwrap();
    load_model_pack_for_search(index.path(), &spec).unwrap();
    server
        .shutdown()
        .expect("the pack server thread finishes cleanly");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn auto_setup_does_not_build_after_a_catalog_switch() {
    let remote = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    let desired = current_fixture(remote.path(), &spec);
    let model = model_file_path(models.path(), &spec);
    ensure_parent_dir(&model).unwrap();
    File::create(&model)
        .unwrap()
        .set_len(spec.native_size_bytes)
        .unwrap();
    let catalog = catalog_path(index.path()).unwrap();
    let brotli = sibling_path_with_suffix(&catalog, FileSuffix::Brotli).unwrap();
    fs::create_dir_all(&brotli).unwrap();
    let mut server = PackServer::start(remote.path().join(INDEX_BASE_VERSION));
    let options = SetupOptions {
        model_key: spec.model_key.clone(),
        use_precomputed: UsePrecomputed::Auto,
        skip_validation: true,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        precomputed_base_url: format!("http://{}", server.address),
        ..SetupOptions::default()
    };
    let mut phases = Vec::new();
    let error = native::setup_embeddings_with_progress(&options, &mut |update| {
        phases.push(update.phase);
    })
    .unwrap_err();
    assert!(matches!(error, EmbeddingError::Io { .. }));
    assert!(error.to_string().contains("catalog.json.br"), "{error}");
    assert_terminal_error_without_local_work(&phases);
    let (installed, manifest) = load_model_pack_for_search(index.path(), &spec).unwrap();
    assert_eq!(manifest, desired);
    validate_pack_dir(&installed).unwrap();
    server.shutdown().unwrap();
}

#[requires(models_root.is_dir())]
#[ensures(ret.is_file())]
fn write_sized_dummy_model(models_root: &Path, spec: &EmbeddingModelSpec) -> PathBuf {
    let model = model_file_path(models_root, spec);
    ensure_parent_dir(&model).unwrap();
    File::create(&model)
        .unwrap()
        .set_len(spec.native_size_bytes)
        .unwrap();
    model
}

#[requires(true)]
#[ensures(true)]
fn assert_terminal_error_without_local_work(phases: &[SetupProgressPhase]) {
    assert!(
        !phases.contains(&SetupProgressPhase::Indexing),
        "{phases:?}"
    );
    assert!(
        !phases.contains(&SetupProgressPhase::LoadingModel),
        "{phases:?}"
    );
    assert!(
        !phases.contains(&SetupProgressPhase::Complete),
        "{phases:?}"
    );
    assert_eq!(
        phases
            .iter()
            .filter(|phase| **phase == SetupProgressPhase::Error)
            .count(),
        1,
        "{phases:?}"
    );
    assert_eq!(
        phases.last(),
        Some(&SetupProgressPhase::Error),
        "{phases:?}"
    );
}

#[requires(root.is_dir())]
#[ensures(ret.model_key == spec.model_key)]
fn stale_cll_fixture(root: &Path, spec: &EmbeddingModelSpec) -> EmbeddingPackManifest {
    let identity = current_native_corpus_identity().unwrap();
    let stale_cll_fingerprint = "stale-cll-fingerprint-00000000000000000000000000000000";
    let pack_id = deterministic_pack_id(
        &spec.input_format_version,
        &spec.model_revision,
        &spec.native_sha256,
        &identity.dictionary_fingerprint,
        stale_cll_fingerprint,
    );
    let pack_dir = pack_root(root, &spec.model_key, &pack_id);
    let mut corpora = Vec::new();
    for (id, rows, fingerprint) in [
        (
            VLACKU_CORPUS_ID,
            identity.dictionary_rows,
            identity.dictionary_fingerprint.as_str(),
        ),
        (CUKTA_CORPUS_ID, identity.cll_rows, stale_cll_fingerprint),
    ] {
        let prefix = format!("corpora/{id}");
        let items_url = format!("{prefix}/items.json");
        write_fixture_items(&pack_dir.join(&items_url), id, rows, false);
        // Use a different unit vector from `current_fixture` so shard hashes do not match.
        let mut values = vec![0.0; rows * spec.dimensions];
        for row in values.chunks_exact_mut(spec.dimensions) {
            row[1] = 1.0;
        }
        let shard = write_vector_chunk_file(
            &pack_dir.join(&prefix),
            &prefix,
            "vectors.f32",
            &values,
            spec.dimensions,
        )
        .unwrap();
        corpora.push(CorpusManifest {
            corpus_id: id.to_owned(),
            input_format_version: spec.input_format_version.clone(),
            fingerprint: fingerprint.to_owned(),
            row_count: rows,
            dimensions: spec.dimensions,
            items_sha256: sha256_hex_file(&pack_dir.join(&items_url)).unwrap(),
            items_url,
            shards: vec![shard],
        });
    }
    let manifest = EmbeddingPackManifest {
        vector_space: native_vector_space_key(),
        model_sha256: Some(spec.native_sha256.clone()),
        build_provenance: None,
        legacy_adoption: None,
        vector_parameters: Some(native_vector_parameters()),
        schema_version: INDEX_SCHEMA_VERSION,
        model_key: spec.model_key.clone(),
        model_revision: spec.model_revision.clone(),
        pack_id,
        input_format_version: spec.input_format_version.clone(),
        built_by: EmbeddingRuntime {
            runtime: "fixture".to_owned(),
            version: "test".to_owned(),
        },
        dimensions: spec.dimensions,
        element_type: "f32le".to_owned(),
        normalized: true,
        distance: "dot".to_owned(),
        compatible_query_runtimes: vec![],
        corpora,
    };
    write_json_file(&pack_dir.join("manifest.json"), &manifest).unwrap();
    write_catalog(root, spec, &manifest.pack_id).unwrap();
    manifest
}

#[test]
#[requires(true)]
#[ensures(true)]
fn auto_setup_stops_on_catalog_errors_without_local_fallback() {
    let remote = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    write_sized_dummy_model(models.path(), &spec);
    let mut server = PackServer::start(remote.path().to_owned());
    let options = SetupOptions {
        model_key: spec.model_key,
        use_precomputed: UsePrecomputed::Auto,
        skip_validation: true,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        precomputed_base_url: format!("http://{}", server.address),
        ..SetupOptions::default()
    };

    let cases: [(&str, PackOverride); 4] = [
        (
            "http-503",
            new!(PackOverride::Status {
                code: 503,
                reason: "Service Unavailable".to_owned(),
                body: Vec::new(),
            }),
        ),
        ("dropped-connection", new!(PackOverride::DropConnection)),
        (
            "malformed-json",
            new!(PackOverride::Status {
                code: 200,
                reason: "OK".to_owned(),
                body: b"{".to_vec(),
            }),
        ),
        (
            "schema-2",
            new!(PackOverride::Status {
                code: 200,
                reason: "OK".to_owned(),
                body: br#"{"schema_version":2,"models":[]}"#.to_vec(),
            }),
        ),
    ];

    for (label, reply) in cases {
        server.set_override("catalog.json", reply);
        let mut phases = Vec::new();
        let error = native::setup_embeddings_with_progress(&options, &mut |update| {
            phases.push(update.phase);
        })
        .unwrap_err();
        assert_eq!(server.take_requests(), ["catalog.json"], "{label}");
        assert_terminal_error_without_local_work(&phases);
        assert!(
            tests::snapshot_pack_files(index.path()).is_empty(),
            "{label}"
        );
        match label {
            "http-503" => {
                assert!(
                    matches!(error, EmbeddingError::Http { .. }),
                    "{label}: {error}"
                );
                assert!(error.to_string().contains("503"), "{label}: {error}");
            }
            "dropped-connection" => {
                assert!(
                    matches!(
                        error,
                        EmbeddingError::Http { .. } | EmbeddingError::Io { .. }
                    ),
                    "{label}: {error}"
                );
            }
            "malformed-json" => {
                assert!(
                    matches!(error, EmbeddingError::Json { .. }),
                    "{label}: {error}"
                );
            }
            "schema-2" => {
                assert!(
                    matches!(error, EmbeddingError::InvalidIndex { .. }),
                    "{label}: {error}"
                );
                assert!(
                    error.to_string().contains("schema version 2"),
                    "{label}: {error}"
                );
            }
            _ => unreachable!(),
        }
    }
    server.shutdown().unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn auto_setup_stops_on_downstream_failures_and_keeps_selected_pack() {
    let remote = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    let previous = stale_cll_fixture(index.path(), &spec);
    let desired = current_fixture(remote.path(), &spec);
    write_sized_dummy_model(models.path(), &spec);

    let remote_v1 = remote.path().join(INDEX_BASE_VERSION);
    let manifest_rel = format!(
        "models/{}/packs/{}/manifest.json",
        spec.model_key, desired.pack_id
    );
    let shard_rel = format!(
        "models/{}/packs/{}/{}",
        spec.model_key, desired.pack_id, desired.corpora[0].shards[0].url
    );
    let mut wrong_fp_manifest = desired.clone();
    wrong_fp_manifest.corpora[0].fingerprint = "wrong-remote-fingerprint".to_owned();
    let wrong_fp_body = serde_json::to_vec(&wrong_fp_manifest).unwrap();

    let mut server = PackServer::start(remote_v1);
    let options = SetupOptions {
        model_key: spec.model_key.clone(),
        use_precomputed: UsePrecomputed::Auto,
        skip_validation: true,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        precomputed_base_url: format!("http://{}", server.address),
        ..SetupOptions::default()
    };

    let cases: [(&str, &str, PackOverride); 5] = [
        (
            "manifest-404",
            manifest_rel.as_str(),
            new!(PackOverride::Status {
                code: 404,
                reason: "Not Found".to_owned(),
                body: Vec::new(),
            }),
        ),
        (
            "manifest-bad-json",
            manifest_rel.as_str(),
            new!(PackOverride::Status {
                code: 200,
                reason: "OK".to_owned(),
                body: b"{".to_vec(),
            }),
        ),
        (
            "manifest-wrong-fingerprint",
            manifest_rel.as_str(),
            new!(PackOverride::Status {
                code: 200,
                reason: "OK".to_owned(),
                body: wrong_fp_body,
            }),
        ),
        (
            "shard-missing",
            shard_rel.as_str(),
            new!(PackOverride::Status {
                code: 404,
                reason: "Not Found".to_owned(),
                body: Vec::new(),
            }),
        ),
        (
            "shard-bad-bytes",
            shard_rel.as_str(),
            new!(PackOverride::Status {
                code: 200,
                reason: "OK".to_owned(),
                body: b"corrupt-shard-bytes".to_vec(),
            }),
        ),
    ];

    for (label, target, reply) in cases {
        server.clear_overrides();
        server.set_override(target, reply);
        let mut phases = Vec::new();
        let error = native::setup_embeddings_with_progress(&options, &mut |update| {
            phases.push(update.phase);
        })
        .unwrap_err();
        let requests = server.take_requests();
        assert_terminal_error_without_local_work(&phases);
        match label {
            "manifest-404" => {
                assert_eq!(requests, ["catalog.json", manifest_rel.as_str()], "{label}");
                assert!(
                    matches!(error, EmbeddingError::Http { .. }),
                    "{label}: {error}"
                );
                assert!(error.to_string().contains("404"), "{label}: {error}");
            }
            "manifest-bad-json" => {
                assert_eq!(requests, ["catalog.json", manifest_rel.as_str()], "{label}");
                assert!(
                    matches!(error, EmbeddingError::Json { .. }),
                    "{label}: {error}"
                );
            }
            "manifest-wrong-fingerprint" => {
                assert_eq!(requests, ["catalog.json", manifest_rel.as_str()], "{label}");
                assert!(
                    matches!(error, EmbeddingError::InvalidIndex { .. }),
                    "{label}: {error}"
                );
                assert!(
                    error.to_string().contains("fingerprint"),
                    "{label}: {error}"
                );
            }
            "shard-missing" => {
                assert!(
                    requests.contains(&"catalog.json".to_owned()),
                    "{label}: {requests:?}"
                );
                assert!(requests.contains(&manifest_rel), "{label}: {requests:?}");
                assert!(requests.contains(&shard_rel), "{label}: {requests:?}");
                assert!(
                    matches!(error, EmbeddingError::Http { .. }),
                    "{label}: {error}"
                );
                assert!(error.to_string().contains("404"), "{label}: {error}");
            }
            "shard-bad-bytes" => {
                assert!(
                    requests.contains(&"catalog.json".to_owned()),
                    "{label}: {requests:?}"
                );
                assert!(requests.contains(&manifest_rel), "{label}: {requests:?}");
                assert!(requests.contains(&shard_rel), "{label}: {requests:?}");
                assert!(
                    matches!(error, EmbeddingError::InvalidIndex { .. }),
                    "{label}: {error}"
                );
            }
            _ => unreachable!(),
        }
        let (installed, selected) = load_model_pack_for_search(index.path(), &spec).unwrap();
        assert_eq!(selected, previous, "{label}");
        validate_pack_dir(&installed).unwrap();
        let availability = corpus_availability(index.path(), &spec.model_key).unwrap();
        assert_eq!(
            availability.get(VLACKU_CORPUS_ID),
            Some(&CorpusAvailability::VerifiedCurrent),
            "{label}"
        );
    }
    server.shutdown().unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn definite_remote_catalog_miss_falls_back_in_auto_and_fails_in_always() {
    let remote = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    write_sized_dummy_model(models.path(), &spec);
    let mut server = PackServer::start(remote.path().to_owned());

    let cases: [(&str, PackOverride); 2] = [
        (
            "catalog-404",
            new!(PackOverride::Status {
                code: 404,
                reason: "Not Found".to_owned(),
                body: Vec::new(),
            }),
        ),
        (
            "catalog-schema-1-empty",
            new!(PackOverride::Status {
                code: 200,
                reason: "OK".to_owned(),
                body: br#"{"schema_version":1,"models":[]}"#.to_vec(),
            }),
        ),
    ];

    for (label, reply) in cases {
        server.set_override("catalog.json", reply);

        let auto_options = SetupOptions {
            model_key: spec.model_key.clone(),
            use_precomputed: UsePrecomputed::Auto,
            skip_validation: true,
            index_dir: Some(index.path().to_owned()),
            model_dir: Some(models.path().to_owned()),
            precomputed_base_url: format!("http://{}", server.address),
            ..SetupOptions::default()
        };
        let mut auto_phases = Vec::new();
        let auto_error = native::setup_embeddings_with_progress(&auto_options, &mut |update| {
            auto_phases.push(update.phase);
        })
        .unwrap_err();
        assert_eq!(server.take_requests(), ["catalog.json"], "{label} auto");
        assert!(
            auto_phases.contains(&SetupProgressPhase::Indexing),
            "{label} auto: {auto_phases:?}"
        );
        assert!(
            !auto_phases.contains(&SetupProgressPhase::LoadingModel),
            "{label} auto: {auto_phases:?}"
        );
        assert!(
            !auto_phases.contains(&SetupProgressPhase::Complete),
            "{label} auto: {auto_phases:?}"
        );
        assert_eq!(
            auto_phases.last(),
            Some(&SetupProgressPhase::Error),
            "{label} auto: {auto_phases:?}"
        );
        assert!(
            matches!(auto_error, EmbeddingError::InvalidModel { .. }),
            "{label} auto: {auto_error}"
        );
        assert!(
            auto_error.to_string().contains("SHA-256"),
            "{label} auto: {auto_error}"
        );

        let always_options = SetupOptions {
            use_precomputed: UsePrecomputed::Always,
            ..auto_options
        };
        let mut always_phases = Vec::new();
        let always_error = native::setup_embeddings_with_progress(&always_options, &mut |update| {
            always_phases.push(update.phase);
        })
        .unwrap_err();
        assert_eq!(server.take_requests(), ["catalog.json"], "{label} always");
        assert_terminal_error_without_local_work(&always_phases);
        match label {
            "catalog-404" => {
                assert!(
                    matches!(always_error, EmbeddingError::Http { .. }),
                    "{label} always: {always_error}"
                );
                assert!(
                    always_error.to_string().contains("404"),
                    "{label} always: {always_error}"
                );
            }
            "catalog-schema-1-empty" => {
                assert!(
                    matches!(always_error, EmbeddingError::InvalidIndex { .. }),
                    "{label} always: {always_error}"
                );
                assert_eq!(
                    always_error.to_string(),
                    format!(
                        "no compatible embedding vector pack found for `{}` in remote catalog",
                        spec.model_key
                    )
                );
            }
            _ => unreachable!(),
        }
    }
    server.shutdown().unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn auto_setup_recovers_after_catalog_503_and_then_reuses_without_requests() {
    let remote = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    let desired = current_fixture(remote.path(), &spec);
    let model = write_sized_dummy_model(models.path(), &spec);
    let mut server = PackServer::start(remote.path().join(INDEX_BASE_VERSION));
    server.set_override(
        "catalog.json",
        new!(PackOverride::Status {
            code: 503,
            reason: "Service Unavailable".to_owned(),
            body: Vec::new(),
        }),
    );
    let options = SetupOptions {
        model_key: spec.model_key.clone(),
        use_precomputed: UsePrecomputed::Auto,
        skip_validation: true,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        precomputed_base_url: format!("http://{}", server.address),
        ..SetupOptions::default()
    };

    let mut failed_phases = Vec::new();
    let error = native::setup_embeddings_with_progress(&options, &mut |update| {
        failed_phases.push(update.phase);
    })
    .unwrap_err();
    assert!(matches!(error, EmbeddingError::Http { .. }), "{error}");
    assert!(error.to_string().contains("503"), "{error}");
    assert_terminal_error_without_local_work(&failed_phases);
    assert_eq!(server.take_requests(), ["catalog.json"]);

    server.clear_overrides();
    let mut retry_phases = Vec::new();
    let report = native::setup_embeddings_with_progress(&options, &mut |update| {
        retry_phases.push(update.phase);
    })
    .unwrap();
    assert_eq!(report.index_source, SetupIndexSource::DownloadedPrecomputed);
    assert_eq!(report.pack_id, desired.pack_id);
    assert_eq!(report.model_path.as_deref(), Some(model.as_path()));
    assert_eq!(
        retry_phases
            .iter()
            .filter(|phase| **phase == SetupProgressPhase::Complete)
            .count(),
        1,
        "{retry_phases:?}"
    );
    assert!(!retry_phases.contains(&SetupProgressPhase::Error));
    assert!(!retry_phases.contains(&SetupProgressPhase::Indexing));
    let _ = server.take_requests();

    let mut reuse_phases = Vec::new();
    let reused = native::setup_embeddings_with_progress(&options, &mut |update| {
        reuse_phases.push(update.phase);
    })
    .unwrap();
    assert_eq!(reused.index_source, SetupIndexSource::Reused);
    assert_eq!(reused.pack_id, desired.pack_id);
    assert_eq!(reused.model_path.as_deref(), Some(model.as_path()));
    assert!(server.take_requests().is_empty());
    let (installed, manifest) = load_model_pack_for_search(index.path(), &spec).unwrap();
    assert_eq!(manifest, desired);
    validate_pack_dir(&installed).unwrap();
    server.shutdown().unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn auto_miss_progress_uses_plain_cause_without_local_advice() {
    let remote = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    write_sized_dummy_model(models.path(), &spec);
    let mut server = PackServer::start(remote.path().to_owned());
    server.set_override(
        "catalog.json",
        new!(PackOverride::Status {
            code: 200,
            reason: "OK".to_owned(),
            body: br#"{"schema_version":1,"models":[]}"#.to_vec(),
        }),
    );
    let options = SetupOptions {
        model_key: spec.model_key.clone(),
        use_precomputed: UsePrecomputed::Auto,
        skip_validation: true,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        precomputed_base_url: format!("http://{}", server.address),
        ..SetupOptions::default()
    };
    let mut updates = Vec::new();
    let error = native::setup_embeddings_with_progress(&options, &mut |update| {
        updates.push(update);
    })
    .unwrap_err();
    assert!(
        matches!(error, EmbeddingError::InvalidModel { .. }),
        "{error}"
    );
    let indexing_detail = updates
        .iter()
        .find(|update| update.phase == SetupProgressPhase::Indexing)
        .map(|update| update.detail.as_str())
        .expect("Auto catalog miss emits Indexing progress");
    let expected = format!(
        "Precomputed embedding index unavailable: no compatible embedding vector pack found for `{}` in remote catalog",
        spec.model_key
    );
    assert_eq!(indexing_detail, expected);
    assert!(!indexing_detail.contains("jbotci setup --embedding"));
    assert!(!indexing_detail.contains("--force"));
    server.shutdown().unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn remote_download_omits_local_repair_advice_for_strict_miss_and_outdated_manifests() {
    let remote = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    let desired = current_fixture(remote.path(), &spec);
    write_sized_dummy_model(models.path(), &spec);

    let manifest_rel = format!(
        "models/{}/packs/{}/manifest.json",
        spec.model_key, desired.pack_id
    );
    let mut old_vector_space = desired.clone();
    old_vector_space.vector_space =
        NativeVectorSpaceKey("jbotci-native-f2llm-q4-k-m-windowed-2048-v2".to_owned());
    let mut wrong_model_hash = desired.clone();
    wrong_model_hash.model_sha256 = Some("0".repeat(64));
    let mut wrong_preprocessing = desired.clone();
    wrong_preprocessing.vector_parameters = Some(new!(NativeVectorParameters {
        window_size: NATIVE_MAX_WINDOW_TOKENS,
        window_scheme: "nfc-content-windows-with-eos-single-sequence-v2".to_owned(),
        pooling: "token_weighted_mean_normalized_windows".to_owned(),
    }));
    let mut legacy_missing_hash = desired.clone();
    legacy_missing_hash.model_sha256 = None;
    let mut legacy_missing_params = desired.clone();
    legacy_missing_params.vector_parameters = None;

    let mut server = PackServer::start(remote.path().join(INDEX_BASE_VERSION));
    let base_options = SetupOptions {
        model_key: spec.model_key.clone(),
        use_precomputed: UsePrecomputed::Auto,
        skip_validation: true,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        precomputed_base_url: format!("http://{}", server.address),
        ..SetupOptions::default()
    };

    let cases: [(&str, UsePrecomputed, &str, Vec<u8>, String); 6] = [
        (
            "catalog-missing-model-always",
            UsePrecomputed::Always,
            "catalog.json",
            br#"{"schema_version":1,"models":[]}"#.to_vec(),
            format!(
                "no compatible embedding vector pack found for `{}` in remote catalog",
                spec.model_key
            ),
        ),
        (
            "manifest-vector-space",
            UsePrecomputed::Auto,
            manifest_rel.as_str(),
            serde_json::to_vec(&old_vector_space).unwrap(),
            format!(
                "native vector space `jbotci-native-f2llm-q4-k-m-windowed-2048-v2` differs from `{F2LLM_NATIVE_VECTOR_SPACE_KEY}`"
            ),
        ),
        (
            "manifest-model-hash",
            UsePrecomputed::Auto,
            manifest_rel.as_str(),
            serde_json::to_vec(&wrong_model_hash).unwrap(),
            "embedding pack GGUF SHA-256 mismatch".to_owned(),
        ),
        (
            "manifest-preprocessing",
            UsePrecomputed::Auto,
            manifest_rel.as_str(),
            serde_json::to_vec(&wrong_preprocessing).unwrap(),
            "embedding pack preprocessing, window, or pooling differs".to_owned(),
        ),
        (
            "manifest-legacy-missing-hash",
            UsePrecomputed::Auto,
            manifest_rel.as_str(),
            serde_json::to_vec(&legacy_missing_hash).unwrap(),
            "embedding pack manifest is missing GGUF SHA-256".to_owned(),
        ),
        (
            "manifest-legacy-missing-params",
            UsePrecomputed::Auto,
            manifest_rel.as_str(),
            serde_json::to_vec(&legacy_missing_params).unwrap(),
            "embedding pack manifest is missing preprocessing, window, or pooling parameters"
                .to_owned(),
        ),
    ];

    for (label, policy, target, body, expected_cause) in cases {
        server.clear_overrides();
        server.set_override(
            target,
            new!(PackOverride::Status {
                code: 200,
                reason: "OK".to_owned(),
                body,
            }),
        );
        let options = SetupOptions {
            use_precomputed: policy,
            ..base_options.clone()
        };
        let mut updates = Vec::new();
        let error = native::setup_embeddings_with_progress(&options, &mut |update| {
            updates.push(update);
        })
        .unwrap_err();
        let phases: Vec<SetupProgressPhase> = updates.iter().map(|update| update.phase).collect();
        assert_terminal_error_without_local_work(&phases);
        assert!(
            matches!(error, EmbeddingError::InvalidIndex { .. }),
            "{label}: {error}"
        );
        assert_eq!(error.to_string(), expected_cause, "{label}");
        let terminal_detail = updates
            .last()
            .map(|update| update.detail.as_str())
            .expect("terminal error progress");
        assert_eq!(terminal_detail, expected_cause, "{label}");
        for forbidden in [
            "jbotci setup --embedding",
            "Rebuild with --force",
            "--force",
            "--adopt-legacy-pack",
            "--reuse-index-dir",
        ] {
            assert!(
                !error.to_string().contains(forbidden),
                "{label} error contains `{forbidden}`: {error}"
            );
            for update in &updates {
                assert!(
                    !update.detail.contains(forbidden),
                    "{label} progress contains `{forbidden}`: {}",
                    update.detail
                );
            }
        }
    }
    server.shutdown().unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn local_pack_faults_keep_local_repair_advice_word_for_word() {
    let index = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    let dictionary = jbotci_dictionary_data::english();
    let cll_site = jbotci_cll::embedded_cll_site().unwrap();
    let cll_chunks = jbotci_cll::cll_search_all_chunks(cll_site);

    let missing_search = load_model_pack_for_search(index.path(), &spec).unwrap_err();
    assert!(matches!(
        missing_search,
        EmbeddingError::MissingCompatiblePack { .. }
    ));
    assert_eq!(
        missing_search.to_string(),
        format!(
            "no compatible embedding vector pack found for `{}`; run `jbotci setup --embedding`",
            spec.model_key
        )
    );
    let missing_read = read_latest_pack_manifest(index.path(), &spec.model_key).unwrap_err();
    assert_eq!(missing_read.to_string(), missing_search.to_string());

    let valid = current_fixture(index.path(), &spec);
    let pack_dir = pack_root(index.path(), &spec.model_key, &valid.pack_id);
    let manifest_path = pack_dir.join("manifest.json");

    let mut old_vector_space = valid.clone();
    old_vector_space.vector_space =
        NativeVectorSpaceKey("jbotci-native-f2llm-q4-k-m-windowed-2048-v2".to_owned());
    let mut wrong_model_hash = valid.clone();
    wrong_model_hash.model_sha256 = Some("0".repeat(64));
    let mut wrong_preprocessing = valid.clone();
    wrong_preprocessing.vector_parameters = Some(new!(NativeVectorParameters {
        window_size: NATIVE_MAX_WINDOW_TOKENS,
        window_scheme: "nfc-content-windows-with-eos-single-sequence-v2".to_owned(),
        pooling: "token_weighted_mean_normalized_windows".to_owned(),
    }));
    let mut legacy_missing_hash = valid.clone();
    legacy_missing_hash.model_sha256 = None;
    let mut legacy_missing_params = valid.clone();
    legacy_missing_params.vector_parameters = None;

    for (label, broken, expected) in [
        (
            "local-vector-space",
            old_vector_space,
            format!(
                "native vector space `jbotci-native-f2llm-q4-k-m-windowed-2048-v2` differs from `{F2LLM_NATIVE_VECTOR_SPACE_KEY}`. Rebuild with --force"
            ),
        ),
        (
            "local-model-hash",
            wrong_model_hash,
            "embedding pack GGUF SHA-256 mismatch. Rebuild with --force".to_owned(),
        ),
        (
            "local-preprocessing",
            wrong_preprocessing,
            "embedding pack preprocessing, window, or pooling differs. Rebuild with --force"
                .to_owned(),
        ),
        (
            "local-legacy-missing-hash",
            legacy_missing_hash,
            "legacy pack requires --adopt-legacy-pack with --reuse-index-dir, or rebuild with --force"
                .to_owned(),
        ),
        (
            "local-legacy-missing-params",
            legacy_missing_params,
            "legacy pack requires --adopt-legacy-pack with --reuse-index-dir, or rebuild with --force"
                .to_owned(),
        ),
    ] {
        write_json_file(&manifest_path, &broken).unwrap();
        let search_error = load_model_pack_for_search(index.path(), &spec).unwrap_err();
        assert_eq!(search_error.to_string(), expected, "{label} search");
        let setup_error = reuse_existing_embedding_pack_with_progress(
            dictionary,
            cll_chunks,
            index.path(),
            &spec,
            &mut |_| {},
        )
        .unwrap_err();
        assert_eq!(setup_error.to_string(), expected, "{label} setup");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn skip_validation_without_a_precomputed_pack_is_refused_before_any_write() {
    let index = setup_test_dir();
    let models = setup_test_dir();
    fs::write(index.path().join("keep"), b"index").unwrap();
    fs::write(models.path().join("keep"), b"model").unwrap();
    let before_index = tests::snapshot_pack_files(index.path());
    let before_models = tests::snapshot_pack_files(models.path());
    let mut options = SetupOptions {
        skip_validation: true,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        use_precomputed: UsePrecomputed::Never,
        ..SetupOptions::default()
    };
    let never = native::setup_embeddings(&options).unwrap_err();
    assert!(matches!(
        never,
        EmbeddingError::SkipValidationRequiresPrecomputed
    ));
    assert_eq!(tests::snapshot_pack_files(index.path()), before_index);
    assert_eq!(tests::snapshot_pack_files(models.path()), before_models);

    options.use_precomputed = UsePrecomputed::Auto;
    options.reuse_index_dir = Some(index.path().to_owned());
    let reuse = native::setup_embeddings(&options).unwrap_err();
    assert!(matches!(
        reuse,
        EmbeddingError::SkipValidationRequiresPrecomputed
    ));
    assert_eq!(tests::snapshot_pack_files(index.path()), before_index);
    assert_eq!(tests::snapshot_pack_files(models.path()), before_models);

    options.reuse_index_dir = None;
    let spec = model_spec(&options.model_key).unwrap();
    let mut backend = tests::FakeBackend {
        dimensions: spec.dimensions,
        calls: 0,
    };
    let supplied = setup_embeddings_with_backend(&mut backend, &options).unwrap_err();
    assert!(matches!(
        supplied,
        EmbeddingError::SkipValidationRequiresPrecomputed
    ));
    assert_eq!(backend.calls, 0);
    assert_eq!(tests::snapshot_pack_files(index.path()), before_index);
    assert_eq!(tests::snapshot_pack_files(models.path()), before_models);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn skip_validation_with_auto_compares_the_hash_before_a_local_build() {
    let remote = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    let path = model_file_path(models.path(), &spec);
    ensure_parent_dir(&path).unwrap();
    File::create(&path)
        .unwrap()
        .set_len(spec.native_size_bytes)
        .unwrap();
    let mut server = PackServer::start(remote.path().to_owned());
    let options = SetupOptions {
        model_key: spec.model_key,
        skip_validation: true,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        precomputed_base_url: format!("http://{}", server.address),
        ..SetupOptions::default()
    };
    let mut phases = Vec::new();
    let error = native::setup_embeddings_with_progress(&options, &mut |update| {
        phases.push(update.phase);
    })
    .unwrap_err();
    assert!(!phases.contains(&SetupProgressPhase::LoadingModel));
    assert!(
        matches!(error, EmbeddingError::InvalidModel { .. }),
        "{error}"
    );
    assert!(error.to_string().contains("SHA-256"), "{error}");
    assert_eq!(server.progress.lock().unwrap().requests, ["catalog.json"]);
    assert!(tests::snapshot_pack_files(index.path()).is_empty());
    server.shutdown().unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn bad_model_setup_ends_in_error_with_no_complete_phase() {
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    current_fixture(index.path(), &spec);
    let path = model_file_path(models.path(), &spec);
    ensure_parent_dir(&path).unwrap();
    fs::write(&path, b"x").unwrap();
    let options = SetupOptions {
        model_key: spec.model_key,
        force: false,
        skip_validation: false,
        use_precomputed: UsePrecomputed::Auto,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        ..SetupOptions::default()
    };
    let mut phases = Vec::new();
    let error = native::setup_embeddings_with_progress(&options, &mut |update| {
        phases.push(update.phase);
    })
    .unwrap_err();
    assert_eq!(
        phases
            .iter()
            .filter(|phase| **phase == SetupProgressPhase::Complete)
            .count(),
        0
    );
    assert!(phases.contains(&SetupProgressPhase::Error));
    assert!(
        matches!(error, EmbeddingError::InvalidModel { .. }),
        "{error}"
    );
    assert!(error.to_string().contains(INVALID_MODEL_REMEDY), "{error}");
    assert_eq!(fs::read(&path).unwrap(), b"x");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn skipped_hash_reuses_a_current_pack_after_the_size_check() {
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    current_fixture(index.path(), &spec);
    let path = model_file_path(models.path(), &spec);
    ensure_parent_dir(&path).unwrap();
    File::create(&path)
        .unwrap()
        .set_len(spec.native_size_bytes)
        .unwrap();
    let options = SetupOptions {
        model_key: spec.model_key,
        force: false,
        skip_validation: true,
        use_precomputed: UsePrecomputed::Auto,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        ..SetupOptions::default()
    };
    let mut phases = Vec::new();
    let report = native::setup_embeddings_with_progress(&options, &mut |update| {
        phases.push(update.phase);
    })
    .unwrap();
    assert_eq!(report.index_source, SetupIndexSource::Reused);
    assert_eq!(
        phases
            .iter()
            .filter(|phase| **phase == SetupProgressPhase::Complete)
            .count(),
        1
    );
    assert_eq!(phases.last(), Some(&SetupProgressPhase::Complete));
    let validated = phases
        .iter()
        .position(|phase| *phase == SetupProgressPhase::ValidatingModel)
        .expect("model validation");
    let completed = phases
        .iter()
        .position(|phase| *phase == SetupProgressPhase::Complete)
        .expect("completion");
    assert!(validated < completed);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn explicit_index_reuse_names_the_remedy_for_a_bad_model() {
    let source = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    current_fixture(source.path(), &spec);
    let path = model_file_path(models.path(), &spec);
    ensure_parent_dir(&path).unwrap();
    fs::write(&path, b"x").unwrap();
    let options = SetupOptions {
        model_key: spec.model_key,
        force: true,
        reuse_index_dir: Some(source.path().to_owned()),
        use_precomputed: UsePrecomputed::Never,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        ..SetupOptions::default()
    };
    let error = native::setup_embeddings(&options).unwrap_err();
    assert!(
        matches!(error, EmbeddingError::InvalidModel { .. }),
        "{error}"
    );
    assert!(
        error
            .to_string()
            .contains("Remove the invalid model file and retry."),
        "{error}"
    );
    assert_eq!(fs::read(&path).unwrap(), b"x");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn explicit_setup_reuse_does_not_replace_a_rejected_destination() {
    let source = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    let manifest = current_fixture(source.path(), &spec);
    let path = pack_root(index.path(), &spec.model_key, &manifest.pack_id).join("manifest.json");
    ensure_parent_dir(&path).unwrap();
    fs::write(path.with_file_name("sentinel"), b"destination bytes").unwrap();
    write_catalog(index.path(), &spec, &manifest.pack_id).unwrap();
    let options = SetupOptions {
        model_key: spec.model_key.clone(),
        reuse_index_dir: Some(source.path().to_owned()),
        use_precomputed: UsePrecomputed::Never,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        ..SetupOptions::default()
    };
    let mut backend = tests::FakeBackend {
        dimensions: spec.dimensions,
        calls: 0,
    };
    for historical in [false, true] {
        for field in ["model_key", "pack_id", "dimensions"] {
            let mut corrupt = serde_json::to_value(&manifest).unwrap();
            if historical {
                corrupt.as_object_mut().unwrap().remove("vector_space");
            }
            corrupt[field] = serde_json::json!("broken");
            write_json_file(&path, &corrupt).unwrap();
            let before = tests::snapshot_pack_files(index.path());
            let error = native::setup_embeddings(&options).unwrap_err();
            let backend_error = setup_embeddings_with_backend(&mut backend, &options).unwrap_err();
            assert_eq!(backend_error.to_string(), error.to_string(), "{field}");
            assert_eq!(backend.calls, 0);
            if field == "dimensions" {
                assert!(matches!(error, EmbeddingError::Json { .. }), "{error}");
            } else {
                assert!(
                    matches!(error, EmbeddingError::InvalidIndex { .. }),
                    "{error}"
                );
                assert!(error.to_string().contains("identity differ"), "{error}");
            }
            assert_eq!(tests::snapshot_pack_files(index.path()), before, "{field}");
            assert!(fs::read_dir(models.path()).unwrap().next().is_none());
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn setup_installs_into_empty_catalog_and_keeps_other_models() {
    let remote = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let selected = [
        model_spec("f2llm-v2-80m-q4-k-m-320").unwrap(),
        model_spec("f2llm-v2-160m-q4-k-m-640").unwrap(),
    ];
    for spec in &selected {
        current_fixture(remote.path(), spec);
        let path = model_file_path(models.path(), spec);
        ensure_parent_dir(&path).unwrap();
        File::create(path)
            .unwrap()
            .set_len(spec.native_size_bytes)
            .unwrap();
    }
    let path = catalog_path(index.path()).unwrap();
    write_json_file(
        &path,
        &EmbeddingCatalog {
            schema_version: INDEX_SCHEMA_VERSION,
            models: vec![],
        },
    )
    .unwrap();
    let mut server = PackServer::start(remote.path().join(INDEX_BASE_VERSION));
    let mut options = SetupOptions {
        force: false,
        use_precomputed: UsePrecomputed::Always,
        skip_validation: true,
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        precomputed_base_url: format!("http://{}", server.address),
        ..SetupOptions::default()
    };
    for spec in &selected {
        options.model_key.clone_from(&spec.model_key);
        let error = read_latest_pack_manifest(index.path(), &spec.model_key).unwrap_err();
        assert!(matches!(
            error,
            EmbeddingError::MissingCompatiblePack { .. }
        ));
        assert_eq!(
            native::setup_embeddings(&options).unwrap().index_source,
            SetupIndexSource::DownloadedPrecomputed
        );
    }
    let (first_dir, first) =
        read_latest_pack_manifest(index.path(), &selected[0].model_key).unwrap();
    validate_pack_dir(&first_dir).unwrap();
    remove_cached_embedding_index(index.path(), &selected[1]).unwrap();
    assert_eq!(
        native::setup_embeddings(&options).unwrap().index_source,
        SetupIndexSource::DownloadedPrecomputed
    );
    assert_eq!(
        read_latest_pack_manifest(index.path(), &selected[0].model_key)
            .unwrap()
            .1,
        first
    );
    server.shutdown().unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn public_setup_updates_one_corpus_without_force_and_repairs_damaged_candidates() {
    let remote = setup_test_dir();
    let spec = model_spec(DEFAULT_MODEL_KEY).unwrap();
    let desired = current_fixture(remote.path(), &spec);
    let remote_pack = pack_root(remote.path(), &spec.model_key, &desired.pack_id);
    let mut server = PackServer::start(remote.path().join(INDEX_BASE_VERSION));
    let models = setup_test_dir();
    let model = model_file_path(models.path(), &spec);
    ensure_parent_dir(&model).unwrap();
    // Size-only setup validation accepts a sparse fixture. The precomputed path never opens llama.cpp.
    File::create(&model)
        .unwrap()
        .set_len(spec.native_size_bytes)
        .unwrap();
    for changed in [VLACKU_CORPUS_ID, CUKTA_CORPUS_ID] {
        for damaged in [false, true] {
            let index = setup_test_dir();
            let mut old = desired.clone();
            old.corpora
                .iter_mut()
                .find(|corpus| corpus.corpus_id == changed)
                .unwrap()
                .fingerprint = sha256_hex_bytes(b"older corpus");
            old.pack_id = deterministic_pack_id(
                &spec.input_format_version,
                &spec.model_revision,
                &spec.native_sha256,
                &old.corpora[0].fingerprint,
                &old.corpora[1].fingerprint,
            );
            assert_ne!(old.pack_id, desired.pack_id);
            let old_pack = pack_root(index.path(), &spec.model_key, &old.pack_id);
            for relative in native_pack_remote_paths(&desired).unwrap() {
                ensure_parent_dir(&old_pack.join(&relative)).unwrap();
                fs::copy(remote_pack.join(&relative), old_pack.join(relative)).unwrap();
            }
            let changed_corpus = old
                .corpora
                .iter_mut()
                .find(|corpus| corpus.corpus_id == changed)
                .unwrap();
            let items_path = old_pack.join(&changed_corpus.items_url);
            write_fixture_items(&items_path, changed, changed_corpus.row_count, true);
            changed_corpus.items_sha256 = sha256_hex_file(&items_path).unwrap();
            let vector_path = old_pack.join(&changed_corpus.shards[0].url);
            let mut file = File::options().write(true).open(&vector_path).unwrap();
            file.write_all(&0.0_f32.to_le_bytes()).unwrap();
            file.write_all(&1.0_f32.to_le_bytes()).unwrap();
            drop(file);
            changed_corpus.shards[0].sha256 = sha256_hex_file(&vector_path).unwrap();
            write_json_file(&old_pack.join("manifest.json"), &old).unwrap();
            write_catalog(index.path(), &spec, &old.pack_id).unwrap();
            validate_pack_dir(&old_pack).unwrap();
            let unchanged = old
                .corpora
                .iter()
                .find(|corpus| corpus.corpus_id != changed)
                .unwrap();
            if damaged {
                let mut file = File::options()
                    .write(true)
                    .open(old_pack.join(&unchanged.shards[0].url))
                    .unwrap();
                file.seek(SeekFrom::Start(0)).unwrap();
                // A one-bit, same-size change stays near unit length but fails the SHA-256 proof.
                file.write_all(&[1]).unwrap();
            }
            server.progress.lock().unwrap().requests.clear();
            assert!(!pack_root(index.path(), &spec.model_key, &desired.pack_id).exists());
            let options = SetupOptions {
                force: false,
                use_precomputed: UsePrecomputed::Always,
                skip_validation: true,
                index_dir: Some(index.path().to_owned()),
                model_dir: Some(models.path().to_owned()),
                precomputed_base_url: format!("http://{}", server.address),
                ..SetupOptions::default()
            };
            if changed == VLACKU_CORPUS_ID && !damaged {
                let path = catalog_path(index.path()).unwrap();
                let original: EmbeddingCatalog = read_json_file(&path).unwrap();
                for corruption in ["schema", "path", "missing", "identity"] {
                    let mut catalog = original.clone();
                    let mut manifest = old.clone();
                    match corruption {
                        "schema" => catalog.schema_version += 1,
                        "path" => catalog.models[0].manifest_url = "../manifest.json".to_owned(),
                        "identity" => manifest.pack_id.push_str("-wrong"),
                        "missing" => {}
                        _ => unreachable!(),
                    }
                    write_json_file(&path, &catalog).unwrap();
                    let manifest_path = old_pack.join("manifest.json");
                    write_json_file(&manifest_path, &manifest).unwrap();
                    if corruption == "missing" {
                        fs::remove_file(&manifest_path).unwrap();
                    }
                    assert!(native::setup_embeddings(&options).is_err(), "{corruption}");
                    assert!(
                        server.progress.lock().unwrap().requests.is_empty(),
                        "{corruption}"
                    );
                }
                write_json_file(&path, &original).unwrap();
                write_json_file(&old_pack.join("manifest.json"), &old).unwrap();
            }
            let report = native::setup_embeddings(&options).unwrap();
            assert_eq!(report.pack_id, desired.pack_id);
            assert_eq!(report.index_source, SetupIndexSource::DownloadedPrecomputed);
            let manifest_url = format!(
                "models/{}/packs/{}/manifest.json",
                spec.model_key, desired.pack_id
            );
            let prefix = manifest_url.strip_suffix("manifest.json").unwrap();
            let changed_corpus = desired
                .corpora
                .iter()
                .find(|corpus| corpus.corpus_id == changed)
                .unwrap();
            let mut expected = vec![
                "catalog.json".to_owned(),
                manifest_url.clone(),
                format!("{prefix}{}", changed_corpus.items_url),
                format!("{prefix}{}", changed_corpus.shards[0].url),
            ];
            if damaged {
                expected.push(format!("{prefix}{}", unchanged.shards[0].url));
            }
            let mut fetched = server.progress.lock().unwrap().requests.clone();
            expected.sort();
            fetched.sort();
            assert_eq!(fetched, expected, "{changed}, damaged={damaged}");
            let installed = pack_root(index.path(), &spec.model_key, &desired.pack_id);
            for relative in native_pack_remote_paths(&desired).unwrap() {
                assert_eq!(
                    sha256_hex_file(&installed.join(&relative)).unwrap(),
                    sha256_hex_file(&remote_pack.join(&relative)).unwrap()
                );
            }
            validate_pack_dir(&installed).unwrap();
            assert_eq!(
                read_latest_pack_manifest(index.path(), &spec.model_key)
                    .unwrap()
                    .1
                    .pack_id,
                desired.pack_id
            );
        }
    }
    server
        .shutdown()
        .expect("the pack server thread finishes cleanly");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn every_setup_path_installs_a_pack_that_search_accepts() {
    let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
    let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
    let spec = EmbeddingModelSpec {
        dimensions: 4,
        ..EmbeddingModelSpec::default_f2llm()
    };
    let source_index = setup_test_dir();
    let mut backend = tests::FakeBackend {
        dimensions: spec.dimensions,
        calls: 0,
    };
    build_embedding_pack(
        &mut backend,
        &dictionary,
        chunks,
        source_index.path(),
        &spec,
        false,
    )
    .unwrap();
    let mut remote = PackServer::start(source_index.path().join(INDEX_BASE_VERSION));
    for path in [
        "builder",
        "reuse-builder",
        "download",
        "reuse-installed",
        "seed",
    ] {
        let index = setup_test_dir();
        let mut backend = tests::FakeBackend {
            dimensions: spec.dimensions,
            calls: 0,
        };
        let reuse = validate_native_reuse_source(source_index.path(), &spec).unwrap();
        match path {
            "builder" => {
                build_embedding_pack(
                    &mut backend,
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    false,
                )
                .unwrap();
            }
            "reuse-builder" => {
                build_embedding_pack_with_reuse(
                    &mut backend,
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    false,
                    Some(reuse),
                    &mut |_| {},
                )
                .unwrap();
                assert_eq!(backend.calls, 0);
            }
            "download" => {
                download_precomputed_embedding_pack_with_progress(
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    &format!("http://{}", remote.address),
                    &mut |_| {},
                )
                .unwrap();
            }
            "reuse-installed" => {
                seed_native_reuse_index(&reuse, index.path(), &spec, false, false).unwrap();
                let report = reuse_existing_embedding_pack_with_progress(
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    &mut |_| {},
                )
                .unwrap()
                .unwrap();
                assert_eq!(report.index_source, SetupIndexSource::Reused);
            }
            "seed" => seed_native_reuse_index(&reuse, index.path(), &spec, false, false).unwrap(),
            _ => unreachable!(),
        }
        load_model_pack_for_search(index.path(), &spec).unwrap();
    }
    remote.shutdown().unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn stop_matrix_keeps_a_selected_pack_readable() {
    assert_install_stop_cases(
        &[
            "start",
            "work",
            "first-placed",
            "placed",
            "switched",
            "partly-retired",
            "retired",
        ],
        &["setup", "force", "download", "seed", "remove"],
    );
    for legacy in [false, true] {
        assert_seed_restart_after_placement(legacy, "before-switch");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn same_id_replacement_keeps_the_old_slot_until_the_switch() {
    assert_install_stop_cases(&["placed"], &["setup"]);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn forced_rebuild_stopped_before_the_switch_keeps_the_selected_bytes() {
    assert_install_stop_cases(&["placed"], &["force"]);
}

#[requires(true)]
#[ensures(true)]
fn assert_install_stop_cases(states: &[&str], actions: &[&str]) {
    let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
    let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
    let spec = EmbeddingModelSpec {
        dimensions: 4,
        ..EmbeddingModelSpec::default_f2llm()
    };
    let other = EmbeddingModelSpec {
        dimensions: 4,
        ..model_spec("f2llm-v2-80m-q4-k-m-320").unwrap()
    };
    let source_index = setup_test_dir();
    let mut backend = tests::FakeBackend {
        dimensions: spec.dimensions,
        calls: 0,
    };
    let report = build_embedding_pack(
        &mut backend,
        &dictionary,
        chunks,
        source_index.path(),
        &spec,
        false,
    )
    .unwrap();
    let (source_pack, _) = load_model_pack_for_search(source_index.path(), &spec).unwrap();
    let fixture = tests::snapshot_pack_files(&source_pack);
    let mut remote = PackServer::start(source_index.path().join(INDEX_BASE_VERSION));
    let identity = native_corpus_identity(&dictionary, chunks);
    for &state in states {
        for &next in actions {
            let index = setup_test_dir();
            let mut backend = tests::FakeBackend {
                dimensions: spec.dimensions,
                calls: 0,
            };
            build_embedding_pack(
                &mut backend,
                &dictionary,
                chunks,
                index.path(),
                &other,
                false,
            )
            .unwrap();
            let (other_pack, _) = load_model_pack_for_search(index.path(), &other).unwrap();
            let other_bytes = tests::snapshot_pack_files(&other_pack);
            let old = if state != "first-placed" {
                build_embedding_pack(
                    &mut backend,
                    &dictionary,
                    chunks,
                    index.path(),
                    &spec,
                    false,
                )
                .unwrap();
                let (root, _) = load_model_pack_for_search(index.path(), &spec).unwrap();
                fs::write(root.join("old-marker"), b"old").unwrap();
                Some(root)
            } else {
                None
            };
            let plan = plan_install(
                index.path(),
                &spec,
                &report.pack_id,
                Some(&identity),
                true,
                PackWork::Build,
                &PackFileInventory::default(),
            )
            .unwrap()
            .into_data();
            let before = fs::read(catalog_path(index.path()).unwrap()).unwrap();
            let old_bytes = old.as_deref().map(tests::snapshot_pack_files);
            if state != "start" {
                let stage = native_work_pack_root(&plan.work);
                for (relative, bytes) in &fixture {
                    let path = stage.join(relative);
                    ensure_parent_dir(&path).unwrap();
                    fs::write(path, bytes).unwrap();
                }
                if state != "work" {
                    place_staged_pack(&stage, &plan.target).unwrap();
                    assert_eq!(
                        fs::read(catalog_path(index.path()).unwrap()).unwrap(),
                        before
                    );
                    assert_eq!(old.as_deref().map(tests::snapshot_pack_files), old_bytes);
                }
                if matches!(state, "switched" | "partly-retired" | "retired") {
                    switch_pack_catalog(
                        index.path(),
                        plan.catalog,
                        &spec,
                        &report.pack_id,
                        &plan.target,
                    )
                    .unwrap();
                }
                if state == "partly-retired" {
                    fs::remove_file(old.as_ref().unwrap().join("manifest.json")).unwrap();
                } else if state == "retired" {
                    retire_pack_slot(plan.retire.as_deref()).unwrap();
                }
            }
            if state == "first-placed" {
                assert!(matches!(
                    load_model_pack_for_search(index.path(), &spec),
                    Err(EmbeddingError::MissingCompatiblePack { .. })
                ));
            } else {
                let (path, manifest) = load_model_pack_for_search(index.path(), &spec).unwrap();
                validate_pack_files(&path, &manifest).unwrap();
            }

            match next {
                "setup" | "force" => {
                    backend.calls = 0;
                    build_embedding_pack(
                        &mut backend,
                        &dictionary,
                        chunks,
                        index.path(),
                        &spec,
                        next == "force",
                    )
                    .unwrap();
                    if next == "setup" {
                        assert_eq!(backend.calls, 0);
                    }
                }
                "download" => {
                    download_precomputed_embedding_pack_with_progress(
                        &dictionary,
                        chunks,
                        index.path(),
                        &spec,
                        &format!("http://{}", remote.address),
                        &mut |_| {},
                    )
                    .unwrap();
                }
                "seed" => {
                    let reuse = validate_native_reuse_source(source_index.path(), &spec).unwrap();
                    seed_native_reuse_index(&reuse, index.path(), &spec, false, false).unwrap();
                }
                "remove" => remove_cached_embedding_index(index.path(), &spec).unwrap(),
                _ => unreachable!(),
            }
            assert_eq!(tests::snapshot_pack_files(&other_pack), other_bytes);
            if next == "remove" {
                assert!(matches!(
                    load_model_pack_for_search(index.path(), &spec),
                    Err(EmbeddingError::MissingCompatiblePack { .. })
                ));
                assert!(!model_packs_root(index.path(), &spec.model_key).exists());
            } else {
                let (path, manifest) = load_model_pack_for_search(index.path(), &spec).unwrap();
                validate_pack_files(&path, &manifest).unwrap();
                let primary = pack_root(index.path(), &spec.model_key, &report.pack_id);
                let alternate = primary.with_file_name(format!("{}.alt", report.pack_id));
                assert_ne!(primary.exists(), alternate.exists(), "{state} then {next}");
            }
        }
    }
    remote.shutdown().unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn first_install_stopped_before_the_switch_is_selected_without_a_build() {
    assert_install_stop_cases(&["first-placed"], &["setup"]);

    let source = setup_test_dir();
    let index = setup_test_dir();
    let models = setup_test_dir();
    let spec = model_spec("f2llm-v2-80m-q4-k-m-320").unwrap();
    let fixture = current_fixture(source.path(), &spec);
    let (stage, _) = read_latest_pack_manifest(source.path(), &spec.model_key).unwrap();
    let target = pack_root(index.path(), &spec.model_key, &fixture.pack_id);
    place_staged_pack(&stage, &target).unwrap();
    let model = model_file_path(models.path(), &spec);
    ensure_parent_dir(&model).unwrap();
    File::create(&model)
        .unwrap()
        .set_len(spec.native_size_bytes)
        .unwrap();
    let mut server = PackServer::start(source.path().join(INDEX_BASE_VERSION));
    let options = SetupOptions {
        model_key: spec.model_key.clone(),
        index_dir: Some(index.path().to_owned()),
        model_dir: Some(models.path().to_owned()),
        precomputed_base_url: format!("http://{}", server.address),
        skip_validation: true,
        ..SetupOptions::default()
    };
    assert_eq!(
        native::setup_embeddings(&options).unwrap().index_source,
        SetupIndexSource::Reused
    );
    assert!(server.progress.lock().unwrap().requests.is_empty());
    load_model_pack_for_search(index.path(), &spec).unwrap();
    server.shutdown().unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn stale_catalog_temp_file_does_not_affect_readers() {
    let index = setup_test_dir();
    let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
    let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
    let spec = EmbeddingModelSpec {
        dimensions: 4,
        ..EmbeddingModelSpec::default_f2llm()
    };
    let mut backend = tests::FakeBackend {
        dimensions: 4,
        calls: 0,
    };
    let report = build_embedding_pack(
        &mut backend,
        &dictionary,
        chunks,
        index.path(),
        &spec,
        false,
    )
    .unwrap();
    let catalog = catalog_path(index.path()).unwrap();
    let temp = sibling_path_with_suffix(&catalog, FileSuffix::Temporary).unwrap();
    fs::write(&temp, b"{").unwrap();
    let (_, manifest) = load_model_pack_for_search(index.path(), &spec).unwrap();
    assert_eq!(manifest.pack_id, report.pack_id);
    write_catalog(index.path(), &spec, &report.pack_id).unwrap();
    assert!(!temp.exists());
    load_model_pack_for_search(index.path(), &spec).unwrap();
}

#[test]
#[requires(true)]
#[ensures(true)]
fn removal_updates_the_catalog_before_it_removes_files() {
    let index = setup_test_dir();
    let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
    let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
    let spec = EmbeddingModelSpec {
        dimensions: 4,
        ..EmbeddingModelSpec::default_f2llm()
    };
    let mut backend = tests::FakeBackend {
        dimensions: 4,
        calls: 0,
    };
    build_embedding_pack(
        &mut backend,
        &dictionary,
        chunks,
        index.path(),
        &spec,
        false,
    )
    .unwrap();
    let (root, _) = load_model_pack_for_search(index.path(), &spec).unwrap();
    let before = tests::snapshot_pack_files(&root);
    let mut catalog = read_index_catalog(index.path()).unwrap();
    unselect_model(index.path(), &mut catalog, &spec.model_key).unwrap();
    assert_eq!(tests::snapshot_pack_files(&root), before);
    assert!(matches!(
        load_model_pack_for_search(index.path(), &spec),
        Err(EmbeddingError::MissingCompatiblePack { .. })
    ));
    remove_cached_embedding_index(index.path(), &spec).unwrap();
    assert!(!root.exists());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn removal_accepts_a_damaged_selected_pack() {
    let index = setup_test_dir();
    let spec = model_spec(DEFAULT_MODEL_KEY).unwrap();
    let root = pack_root(index.path(), &spec.model_key, "broken");
    let path = root.join("manifest.json");
    ensure_parent_dir(&path).unwrap();
    fs::write(path, b"{").unwrap();
    write_catalog(index.path(), &spec, "broken").unwrap();
    remove_cached_embedding_index(index.path(), &spec).unwrap();
    assert!(!root.exists());
    assert!(matches!(
        load_model_pack_for_search(index.path(), &spec),
        Err(EmbeddingError::MissingCompatiblePack { .. })
    ));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn target_slot_avoids_files_of_the_selected_pack() {
    let index = setup_test_dir();
    let fixture_index = setup_test_dir();
    let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
    let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
    let spec = EmbeddingModelSpec {
        dimensions: 4,
        ..EmbeddingModelSpec::default_f2llm()
    };
    let mut backend = tests::FakeBackend {
        dimensions: 4,
        calls: 0,
    };
    let report = build_embedding_pack(
        &mut backend,
        &dictionary,
        chunks,
        fixture_index.path(),
        &spec,
        false,
    )
    .unwrap();
    let (fixture, mut manifest) = load_model_pack_for_search(fixture_index.path(), &spec).unwrap();
    let primary = pack_root(index.path(), &spec.model_key, &report.pack_id);
    let model = primary.parent().unwrap().parent().unwrap();
    for remote in native_pack_remote_paths(&manifest).unwrap() {
        let path = primary.join(&remote);
        ensure_parent_dir(&path).unwrap();
        fs::copy(fixture.join(&remote), path).unwrap();
    }
    for corpus in &mut manifest.corpora {
        corpus.items_url = format!("packs/{}/{}", report.pack_id, corpus.items_url);
        for shard in &mut corpus.shards {
            shard.url = format!("packs/{}/{}", report.pack_id, shard.url);
        }
    }
    write_json_file(&model.join("manifest.json"), &manifest).unwrap();
    write_index_catalog_entry_at(
        index.path(),
        read_index_catalog(index.path()).unwrap(),
        &spec,
        &report.pack_id,
        format!("models/{}/manifest.json", spec.model_key),
    )
    .unwrap();
    let items = model.join(&manifest.corpora[0].items_url);
    let valid_items = fs::read(&items).unwrap();
    let before = tests::snapshot_pack_files(index.path());
    fs::write(&items, b"bad hash").unwrap();
    let corrupt = tests::snapshot_pack_files(index.path());
    let error = build_embedding_pack_with_reuse(
        &mut backend,
        &dictionary,
        chunks,
        index.path(),
        &spec,
        false,
        None,
        &mut |_| {},
    )
    .unwrap_err();
    assert!(error.to_string().contains("SHA-256"), "{error}");
    assert_eq!(tests::snapshot_pack_files(index.path()), corrupt);
    fs::write(&items, valid_items).unwrap();
    assert_eq!(tests::snapshot_pack_files(index.path()), before);
    let selected_bytes = tests::snapshot_pack_files(&primary);
    let identity = native_corpus_identity(&dictionary, chunks);
    let plan = plan_install(
        index.path(),
        &spec,
        &report.pack_id,
        Some(&identity),
        true,
        PackWork::Build,
        &PackFileInventory::default(),
    )
    .unwrap()
    .into_data();
    assert_eq!(
        plan.target,
        primary.with_file_name(format!("{}.alt", report.pack_id))
    );
    let stage = plan.work.join("pack");
    for (relative, bytes) in tests::snapshot_pack_files(&fixture) {
        let path = stage.join(relative);
        ensure_parent_dir(&path).unwrap();
        fs::write(path, bytes).unwrap();
    }
    place_staged_pack(&stage, &plan.target).unwrap();
    assert_eq!(tests::snapshot_pack_files(&primary), selected_bytes);
    assert_eq!(
        load_model_pack_for_search(index.path(), &spec).unwrap().0,
        model
    );
    switch_pack_catalog(
        index.path(),
        plan.catalog,
        &spec,
        &report.pack_id,
        &plan.target,
    )
    .unwrap();
    assert_eq!(
        load_model_pack_for_search(index.path(), &spec).unwrap().0,
        plan.target
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn seed_replaces_a_selected_pack_with_the_same_id() {
    let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
    let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
    let spec = EmbeddingModelSpec {
        dimensions: 4,
        ..EmbeddingModelSpec::default_f2llm()
    };
    let mut backend = tests::FakeBackend {
        dimensions: 4,
        calls: 0,
    };
    for legacy in [false, true] {
        let source = setup_test_dir();
        let index = setup_test_dir();
        build_embedding_pack(
            &mut backend,
            &dictionary,
            chunks,
            source.path(),
            &spec,
            false,
        )
        .unwrap();
        build_embedding_pack(
            &mut backend,
            &dictionary,
            chunks,
            index.path(),
            &spec,
            false,
        )
        .unwrap();
        let (root, mut manifest) =
            read_latest_pack_manifest(source.path(), &spec.model_key).unwrap();
        if legacy {
            manifest.model_sha256 = None;
            write_json_file(&root.join("manifest.json"), &manifest).unwrap();
        }
        let reuse =
            validate_native_reuse_source_with_adoption(source.path(), &spec, legacy).unwrap();
        let source_bytes = tests::snapshot_pack_files(source.path());
        seed_native_reuse_index(&reuse, index.path(), &spec, false, legacy).unwrap();
        let (installed, result) = read_latest_pack_manifest(index.path(), &spec.model_key).unwrap();
        assert!(installed.ends_with(format!("{}.alt", manifest.pack_id)));
        assert!(!pack_root(index.path(), &spec.model_key, &manifest.pack_id).exists());
        assert_eq!(result, manifest);
        assert_eq!(tests::snapshot_pack_files(source.path()), source_bytes);
        if legacy {
            // A restart can seed again after the catalog selects the first copy.
            seed_native_reuse_index(&reuse, index.path(), &spec, false, true).unwrap();
            let (selected, _) = read_latest_pack_manifest(index.path(), &spec.model_key).unwrap();
            assert_eq!(
                selected,
                pack_root(index.path(), &spec.model_key, &manifest.pack_id)
            );
            assert!(!installed.exists());
            assert_eq!(tests::snapshot_pack_files(source.path()), source_bytes);
            let reuse =
                validate_native_reuse_source_with_adoption(index.path(), &spec, true).unwrap();
            build_native_pack(
                &mut backend,
                &dictionary,
                chunks,
                index.path(),
                &spec,
                false,
                Some(reuse),
                true,
                PackFileInventory::default(),
                &mut |_| {},
            )
            .unwrap();
            load_model_pack_for_search(index.path(), &spec).unwrap();
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn seed_restarts_in_either_slot_with_or_without_a_catalog_entry() {
    for legacy in [false, true] {
        for state in ["no-catalog", "other-model", "after-switch"] {
            assert_seed_restart_after_placement(legacy, state);
        }
    }
}

#[cfg(unix)]
#[test]
#[requires(true)]
#[ensures(true)]
fn seed_protects_its_named_source_after_the_source_catalog_changes() {
    let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
    let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
    let spec = EmbeddingModelSpec {
        dimensions: 4,
        ..EmbeddingModelSpec::default_f2llm()
    };
    let source = setup_test_dir();
    let index = setup_test_dir();
    build_embedding_pack(
        &mut tests::FakeBackend {
            dimensions: 4,
            calls: 0,
        },
        &dictionary,
        chunks,
        source.path(),
        &spec,
        false,
    )
    .unwrap();
    let reuse = validate_native_reuse_source(source.path(), &spec).unwrap();
    write_catalog_file(
        &catalog_path(source.path()).unwrap(),
        &EmbeddingCatalog {
            schema_version: INDEX_SCHEMA_VERSION,
            models: vec![],
        },
    )
    .unwrap();
    let work = pack_root(index.path(), &spec.model_key, &reuse.manifest.pack_id)
        .with_file_name(format!("{}.downloadInProgress", reuse.manifest.pack_id));
    ensure_parent_dir(&work).unwrap();
    std::os::unix::fs::symlink(&reuse.pack_dir, &work).unwrap();
    let before = tests::snapshot_pack_files(source.path());

    let error = seed_native_reuse_index(&reuse, index.path(), &spec, false, false).unwrap_err();
    assert!(error.to_string().contains("must not overlap"), "{error}");
    assert_eq!(tests::snapshot_pack_files(source.path()), before);
    assert_eq!(fs::read_link(&work).unwrap(), reuse.pack_dir);
    assert!(!catalog_path(index.path()).unwrap().exists());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn export_preflight_accepts_an_unselected_seed_with_the_current_pack_id() {
    let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
    let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
    let spec = EmbeddingModelSpec {
        dimensions: 4,
        ..EmbeddingModelSpec::default_f2llm()
    };
    let input = setup_test_dir();
    build_embedding_pack(
        &mut tests::FakeBackend {
            dimensions: 4,
            calls: 0,
        },
        &dictionary,
        chunks,
        input.path(),
        &spec,
        false,
    )
    .unwrap();
    let (root, mut manifest) = read_latest_pack_manifest(input.path(), &spec.model_key).unwrap();
    manifest.pack_id = native_pack_id(&spec, current_native_corpus_identity().unwrap());
    switch_pack_catalog(
        input.path(),
        read_index_catalog(input.path()).unwrap(),
        &spec,
        &manifest.pack_id,
        &root,
    )
    .unwrap();
    manifest.input_format_version.push_str("-old");
    for corpus in &mut manifest.corpora {
        corpus.input_format_version = manifest.input_format_version.clone();
    }
    write_json_file(&root.join("manifest.json"), &manifest).unwrap();
    let reuse = validate_native_reuse_source(input.path(), &spec).unwrap();
    let dest = setup_test_dir();
    let stage = dest.path().join("stage");
    for (relative, bytes) in tests::snapshot_pack_files(&root) {
        let path = stage.join(relative);
        ensure_parent_dir(&path).unwrap();
        fs::write(path, bytes).unwrap();
    }
    let placed = pack_root(dest.path(), &spec.model_key, &manifest.pack_id);
    place_staged_pack(&stage, &placed).unwrap();
    let before = tests::snapshot_pack_files(dest.path());
    let models = setup_test_dir();
    preflight_native_export_setup(
        dest.path(),
        models.path(),
        &spec,
        Some(&reuse),
        false,
        false,
        &PackFileInventory::default(),
    )
    .unwrap();
    assert_eq!(tests::snapshot_pack_files(dest.path()), before);
    assert!(!catalog_path(dest.path()).unwrap().exists());

    let mut external = PackFileInventory::default();
    let alternate = placed.with_file_name(format!("{}.alt", manifest.pack_id));
    let held = alternate.join("kept-items.json");
    ensure_parent_dir(&held).unwrap();
    fs::write(&held, b"keep items").unwrap();
    external.protect(&held).unwrap();
    let before = tests::snapshot_pack_files(dest.path());
    let error = preflight_native_export_setup(
        dest.path(),
        models.path(),
        &spec,
        Some(&reuse),
        false,
        false,
        &external,
    )
    .unwrap_err();
    assert!(error.to_string().contains("must not overlap"), "{error}");
    assert_eq!(tests::snapshot_pack_files(dest.path()), before);

    manifest
        .input_format_version
        .clone_from(&spec.input_format_version);
    for corpus in &mut manifest.corpora {
        corpus
            .input_format_version
            .clone_from(&spec.input_format_version);
    }
    write_json_file(&root.join("manifest.json"), &manifest).unwrap();
    let reuse = validate_native_reuse_source(input.path(), &spec).unwrap();
    let error = preflight_native_export_setup(
        dest.path(),
        models.path(),
        &spec,
        Some(&reuse),
        false,
        false,
        &PackFileInventory::default(),
    )
    .unwrap_err();
    assert!(error.to_string().contains("fingerprint"), "{error}");
    assert_eq!(tests::snapshot_pack_files(dest.path()), before);
}

#[expensive_requires(["no-catalog", "other-model", "before-switch", "after-switch"].contains(&state))]
#[ensures(true)]
fn assert_seed_restart_after_placement(legacy: bool, state: &str) {
    let dictionary = Dictionary::from_static_slices(&[], &[], &[], &[], &[], &[], &[], 0);
    let chunks = &jbotci_cll::embedded_cll_site().unwrap().search_chunks[..2];
    let spec = EmbeddingModelSpec {
        dimensions: 4,
        ..EmbeddingModelSpec::default_f2llm()
    };
    let other = EmbeddingModelSpec {
        dimensions: 4,
        ..model_spec("f2llm-v2-80m-q4-k-m-320").unwrap()
    };
    let mut backend = tests::FakeBackend {
        dimensions: 4,
        calls: 0,
    };
    let input = setup_test_dir();
    build_embedding_pack(
        &mut backend,
        &dictionary,
        chunks,
        input.path(),
        &spec,
        false,
    )
    .unwrap();
    let (input_pack, mut manifest) =
        read_latest_pack_manifest(input.path(), &spec.model_key).unwrap();
    if legacy {
        manifest.model_sha256 = None;
    } else {
        manifest.input_format_version.push_str("-old");
        for corpus in &mut manifest.corpora {
            corpus.input_format_version = manifest.input_format_version.clone();
        }
    }
    write_json_file(&input_pack.join("manifest.json"), &manifest).unwrap();
    let seed = validate_native_reuse_source_with_adoption(input.path(), &spec, legacy).unwrap();
    let seed_bytes = tests::snapshot_pack_files(&input_pack);
    let source_bytes = tests::snapshot_pack_files(input.path());

    for alternate in [false, true] {
        let index = setup_test_dir();
        let index = index.path();
        let other_pack = if state != "no-catalog" {
            build_embedding_pack(&mut backend, &dictionary, chunks, index, &other, false).unwrap();
            let (path, _) = load_model_pack_for_search(index, &other).unwrap();
            Some(path)
        } else {
            None
        };
        let other_bytes = other_pack.as_deref().map(tests::snapshot_pack_files);
        let primary = pack_root(index, &spec.model_key, &manifest.pack_id);
        let alternate_path = primary.with_file_name(format!("{}.alt", manifest.pack_id));
        let (placed, opposite) = if alternate {
            (&alternate_path, &primary)
        } else {
            (&primary, &alternate_path)
        };
        if state == "before-switch" {
            build_embedding_pack(&mut backend, &dictionary, chunks, index, &spec, false).unwrap();
            if opposite != &primary {
                fs::rename(&primary, opposite).unwrap();
                switch_pack_catalog(
                    index,
                    read_index_catalog(index).unwrap(),
                    &spec,
                    &manifest.pack_id,
                    opposite,
                )
                .unwrap();
            }
        }

        let catalog_before = fs::read(catalog_path(index).unwrap()).ok();
        let selected_before =
            (state == "before-switch").then(|| tests::snapshot_pack_files(opposite));
        let stage = primary.with_file_name(format!("{}.downloadInProgress", manifest.pack_id));
        for (relative, bytes) in &seed_bytes {
            let path = stage.join(relative);
            ensure_parent_dir(&path).unwrap();
            fs::write(path, bytes).unwrap();
        }
        InstallPackReader::Seed {
            adopt_legacy_pack: legacy,
        }
        .require_staged_pack(index, &stage, &spec, &manifest.pack_id)
        .unwrap();
        place_staged_pack(&stage, placed).unwrap();
        assert_eq!(fs::read(catalog_path(index).unwrap()).ok(), catalog_before);
        if let Some(bytes) = selected_before {
            assert_eq!(tests::snapshot_pack_files(opposite), bytes);
            let (path, pack) = load_model_pack_for_search(index, &spec).unwrap();
            assert_eq!(&path, opposite);
            validate_pack_files(&path, &pack).unwrap();
        }
        if state == "after-switch" {
            switch_pack_catalog(
                index,
                read_index_catalog(index).unwrap(),
                &spec,
                &manifest.pack_id,
                placed,
            )
            .unwrap();
        }
        if legacy {
            let before = tests::snapshot_pack_files(index);
            let error = seed_native_reuse_index(&seed, index, &spec, false, false).unwrap_err();
            assert!(error.to_string().contains("--adopt-legacy-pack"), "{error}");
            assert_eq!(tests::snapshot_pack_files(index), before);
        }

        seed_native_reuse_index(&seed, index, &spec, false, legacy).unwrap();
        let installed = validate_native_reuse_source_with_adoption(index, &spec, legacy).unwrap();
        assert_eq!(installed.manifest, manifest);
        if state == "after-switch" {
            assert_eq!(&installed.pack_dir, opposite);
            assert!(!placed.exists());
        }
        assert!(load_model_pack_for_search(index, &spec).is_err());
        assert_eq!(
            other_pack.as_deref().map(tests::snapshot_pack_files),
            other_bytes
        );
        assert_eq!(tests::snapshot_pack_files(input.path()), source_bytes);
        backend.calls = 0;
        build_native_pack(
            &mut backend,
            &dictionary,
            chunks,
            index,
            &spec,
            false,
            Some(installed),
            true,
            PackFileInventory::default(),
            &mut |_| {},
        )
        .unwrap();
        let (path, pack) = load_model_pack_for_search(index, &spec).unwrap();
        validate_pack_files(&path, &pack).unwrap();
        assert_eq!(backend.calls, 0);
        assert_eq!(
            other_pack.as_deref().map(tests::snapshot_pack_files),
            other_bytes
        );
    }
}
