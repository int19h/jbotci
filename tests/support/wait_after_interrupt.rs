use std::io;

/// Retry a blocking child wait if a signal interrupts it.
#[bityzba::requires(true)]
#[bityzba::ensures(ret.as_ref().err().is_none_or(|error| error.kind() != io::ErrorKind::Interrupted))]
pub(crate) fn wait_after_interrupt<S>(mut wait: impl FnMut() -> io::Result<S>) -> io::Result<S> {
    loop {
        match wait() {
            Err(error) if error.kind() == io::ErrorKind::Interrupted => continue,
            result => return result,
        }
    }
}
