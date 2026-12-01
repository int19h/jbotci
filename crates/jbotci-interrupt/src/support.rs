//! Interrupt-retrying reads and panic payload text.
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
