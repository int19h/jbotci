use std::io;
use std::process::{Child, ExitStatus};
use std::time::{Duration, Instant};

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_interrupt::{SystemClock, WaitStepData, wait_until};

/// Wait for one test child. On failure, stop and reap it before returning.
#[requires(true)]
#[ensures(true)]
pub(crate) fn wait_for_test_child(child: &mut Child, timeout: Duration) -> io::Result<ExitStatus> {
    let timeout_error = || io::Error::new(io::ErrorKind::TimedOut, "the test child timed out");
    let error = match wait_until(child, Instant::now() + timeout, &SystemClock).into_data() {
        WaitStepData::Finished(status) => return Ok(status),
        WaitStepData::TimedOutAfterExit => return Err(timeout_error()),
        WaitStepData::TimedOut => timeout_error(),
        WaitStepData::Failed(error) => error,
        WaitStepData::Continue { .. } => unreachable!("wait_until returns a final step"),
    };
    let killed = child.kill();
    let reaped = child.wait();
    killed.and(reaped)?;
    Err(error)
}
