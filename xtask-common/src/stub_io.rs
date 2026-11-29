//! Shared byte-oriented read and write loops for test stubs.
//!
//! Callers supply their own stop, hang-limit, progress, and error policies.
//! This module owns only the interrupt retry and byte-offset progress mechanics.

use std::io;
use std::ops::ControlFlow;

#[allow(unused_imports)]
use bityzba::{ensures, requires};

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
    loop {
        if let ControlFlow::Break(outcome) = before_read(&mut bytes) {
            return outcome;
        }
        match reader.read(&mut byte) {
            Ok(0) => return on_eof(bytes),
            Ok(_) => {
                bytes.push(byte[0]);
                if let ControlFlow::Break(outcome) = on_byte(&mut bytes) {
                    return outcome;
                }
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                if let ControlFlow::Break(outcome) = on_error(error) {
                    return outcome;
                }
            }
        }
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
        match writer.write(&bytes[offset..]) {
            Ok(0) => return on_write_zero(),
            Ok(count) => {
                if let ControlFlow::Break(outcome) = on_progress(count) {
                    return outcome;
                }
                offset += count;
            }
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => {
                if let ControlFlow::Break(outcome) = on_error(error) {
                    return outcome;
                }
            }
        }
    }
    on_done()
}

#[cfg(test)]
mod tests {
    use std::io;
    use std::ops::ControlFlow;

    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, new, requires};

    use super::{is_poll_stall, read_bytes_loop, write_bytes_loop};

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

    #[invariant(*cursor <= steps.len())]
    struct ScriptedWrite {
        steps: Vec<Result<usize, io::ErrorKind>>,
        cursor: usize,
        written: Vec<u8>,
    }

    impl io::Write for ScriptedWrite {
        #[requires(true)]
        #[ensures(true)]
        fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
            let mut data = std::mem::replace(
                self,
                new!(ScriptedWrite {
                    steps: Vec::new(),
                    cursor: 0,
                    written: Vec::new(),
                }),
            )
            .into_data();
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
            *self = ScriptedWrite::from_data(data);
            result
        }

        #[requires(true)]
        #[ensures(true)]
        fn flush(&mut self) -> io::Result<()> {
            Ok(())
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
        let mut writer = new!(ScriptedWrite {
            steps: vec![
                Err(io::ErrorKind::Interrupted),
                Ok(2),
                Err(io::ErrorKind::TimedOut),
                Ok(3),
            ],
            cursor: 0,
            written: Vec::new(),
        });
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
        assert_eq!(writer.written, b"hello");
        assert_eq!(progress, vec![2, 3]);
        assert_eq!(stalls, 1);
    }
}
