use std::io;
use std::process::{Child, ExitStatus};
use std::time::{Duration, Instant};

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_interrupt::{SystemClock, WaitStepData, wait_until};

#[path = "wait_after_interrupt.rs"]
mod wait_after_interrupt;

/// Exit code that a test child uses to prove that the child branch ran.
/// The parent test must require this exact code. A filter that matches no
/// test exits with code 0, so a plain success check cannot prove a run.
pub(crate) const TEST_CHILD_PASSED: i32 = 42;

/// Collect one test child and retain the first error.
#[requires(true)]
#[ensures(true)]
pub(crate) fn wait_for_test_child(child: &mut Child, timeout: Duration) -> io::Result<ExitStatus> {
    let timeout_error = || io::Error::new(io::ErrorKind::TimedOut, "the test child timed out");
    let (error, kill_error) =
        match wait_until(child, Instant::now() + timeout, &SystemClock).into_data() {
            WaitStepData::Finished(status) => return Ok(status),
            WaitStepData::TimedOutAfterExit => return Err(timeout_error()),
            WaitStepData::TimedOut => (timeout_error(), child.kill().err()),
            // The process ID can belong to a different child after a terminal poll error.
            WaitStepData::Failed(error) => (error, None),
            WaitStepData::Continue { .. } => unreachable!("wait_until returns a final step"),
        };
    let reaped = wait_after_interrupt::wait_after_interrupt(|| child.wait());
    use io::Write;
    if let Some(kill_error) = kill_error {
        let _ = writeln!(io::stderr(), "the test child kill failed: {kill_error}");
    }
    if let Err(wait_error) = reaped {
        let _ = writeln!(
            io::stderr(),
            "the final test child wait failed: {wait_error}"
        );
    }
    Err(error)
}
