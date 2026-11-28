//! Reads, panic text, and local port scans.
//! These helpers do not use a clock, so `wasm32-unknown-unknown` can call them.

use std::io::{self, Read};

#[allow(unused_imports)]
use bityzba::{ensures, requires};

/// Read one chunk.
/// An interrupt retries the same buffer.
/// A local file does not use this helper.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|count| *count <= buffer.len()) || ret.is_err())]
pub fn read_retrying_interrupt<R: Read>(reader: &mut R, buffer: &mut [u8]) -> io::Result<usize> {
    loop {
        match reader.read(buffer) {
            Ok(count) => return Ok(count),
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            Err(error) => return Err(error),
        }
    }
}

/// The text of a panic payload.
/// A non-empty `String` or `&str` is that text.
/// Any other payload uses `fallback`.
#[requires(!fallback.is_empty())]
#[ensures(!ret.is_empty())]
pub fn panic_message(payload: &(dyn std::any::Any + Send), fallback: &str) -> String {
    if let Some(message) = payload.downcast_ref::<String>()
        && !message.is_empty()
    {
        return message.clone();
    }
    if let Some(message) = payload.downcast_ref::<&str>()
        && !message.is_empty()
    {
        return (*message).to_owned();
    }
    fallback.to_owned()
}

/// Panic text with a label.
/// A payload that has no text is the label alone.
/// Any other payload is the label, a colon, and the text.
#[requires(!label.is_empty())]
#[ensures(ret.starts_with(label))]
#[ensures(!ret.is_empty())]
pub fn prefixed_panic_message(payload: &(dyn std::any::Any + Send), label: &str) -> String {
    let message = panic_message(payload, label);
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

/// Bind one local port.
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
        if port > end {
            return Err(format!("no free port in {start}..={end}"));
        }
        match bind_port(port) {
            Ok(value) => return Ok(value),
            Err(error) => port = bind_scan_step(port, start, end, &error)?,
        }
    }
}
