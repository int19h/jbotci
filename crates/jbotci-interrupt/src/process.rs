//! Stop and reap a child process on a native target.
//! `wasm32-unknown-unknown` does not compile this module.
//! A group signal names one process group.
//! The argument is never `0` and never `-1`.
//! The time after a kill is at most [`DRAIN_AFTER_DEADLINE`].

use std::io::{self, ErrorKind};
use std::process::ExitStatus;
use std::time::{Duration, Instant};

#[allow(unused_imports)]
use bityzba::{contract_trait, ensures, invariant, new, requires};

use crate::{Clock, remaining_before};

/// Time after a kill.
/// The reap and a pipe that stays open share this bound.
/// The owner set the length at one second.
pub const DRAIN_AFTER_DEADLINE: Duration = Duration::from_secs(1);

/// Pause between child polls.
const POLL_PAUSE: Duration = Duration::from_millis(20);

/// The earlier of `deadline` and one drain after `now`.
/// A deadline that is already due stays due.
#[requires(true)]
#[ensures(ret <= deadline)]
pub fn deadline_after_kill(deadline: Instant, now: Instant) -> Instant {
    match now.checked_add(DRAIN_AFTER_DEADLINE) {
        Some(cap) => deadline.min(cap),
        None => deadline,
    }
}

/// The shared drain deadline `start + timeout + DRAIN_AFTER_DEADLINE`.
/// A clock that cannot add that span uses one drain from now.
#[requires(true)]
#[ensures(true)]
pub fn shared_drain_deadline(clock: &dyn Clock, start: Instant, timeout: Duration) -> Instant {
    let span = timeout.saturating_add(DRAIN_AFTER_DEADLINE);
    start.checked_add(span).unwrap_or_else(|| {
        let now = clock.now();
        now.checked_add(DRAIN_AFTER_DEADLINE).unwrap_or(now)
    })
}

/// The `kill` argument for one process group.
/// The argument is negative and less than `-1`.
/// A pid of 0, a pid of 1, and a pid that does not fit in `i32` are errors.
/// This function does not send a signal.
#[requires(true)]
#[ensures(match &ret {
    Ok(argument) => *argument < -1,
    Err(_) => true,
})]
pub fn group_kill_argument(pid: u32) -> io::Result<i32> {
    let Ok(pid) = i32::try_from(pid) else {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "the process id does not fit in a group signal",
        ));
    };
    if pid <= 1 {
        return Err(io::Error::new(
            ErrorKind::InvalidInput,
            "the process id is not a process group",
        ));
    }
    // `pid` is at least 2 and at most `i32::MAX`, so the negation is at most -2.
    Ok(-pid)
}

/// Send `SIGKILL` to the process group of `pid`.
/// The signal argument comes from [`group_kill_argument`].
/// A missing group is success.
/// This function exists only on Unix.
#[cfg(unix)]
#[requires(true)]
#[ensures(true)]
pub fn kill_process_group(pid: u32) -> io::Result<()> {
    let argument = group_kill_argument(pid)?;
    let rc = unsafe { libc::kill(argument, libc::SIGKILL) };
    if rc == 0 {
        return Ok(());
    }
    let error = io::Error::last_os_error();
    if is_absent_group_error(&error) {
        return Ok(());
    }
    Err(error)
}

/// A child the caller can kill and poll.
/// `try_wait` does not block.
#[contract_trait]
pub trait PollableChild {
    type Status;

    /// Signal the process group.
    /// On Unix the argument is less than `-1`.
    /// A missing group is success.
    /// A pid of 0, a pid of 1, and a pid that does not fit in `i32` are errors.
    /// A host without process groups returns [`ErrorKind::Unsupported`].
    #[requires(true)]
    #[ensures(true)]
    fn kill_group(&mut self) -> io::Result<()>;

    #[requires(true)]
    #[ensures(true)]
    fn kill(&mut self) -> io::Result<()>;

    #[requires(true)]
    #[ensures(true)]
    fn try_wait(&mut self) -> io::Result<Option<Self::Status>>;
}

#[contract_trait]
impl PollableChild for std::process::Child {
    type Status = ExitStatus;

    #[requires(true)]
    #[ensures(true)]
    fn kill_group(&mut self) -> io::Result<()> {
        #[cfg(unix)]
        {
            kill_process_group(std::process::Child::id(self))
        }
        #[cfg(not(unix))]
        {
            let _ = self;
            Err(io::Error::new(
                ErrorKind::Unsupported,
                "this host has no process-group signal",
            ))
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn kill(&mut self) -> io::Result<()> {
        std::process::Child::kill(self)
    }

    #[requires(true)]
    #[ensures(true)]
    fn try_wait(&mut self) -> io::Result<Option<Self::Status>> {
        std::process::Child::try_wait(self)
    }
}

/// One observation from a non-blocking child poll.
/// `Failed` is never an interrupt.
/// `Exited` carries the child's own status.
#[invariant(::Exited(_) => true)]
#[invariant(::Failed(error) => error.kind() != ErrorKind::Interrupted)]
#[derive(Debug)]
pub enum ChildPoll<S> {
    Exited(S),
    Running,
    Interrupted,
    Failed(io::Error),
}

/// The next step for a bounded child wait.
/// The deadline is checked before a result is accepted.
/// An exit first observed at the deadline or later is `TimedOutAfterExit`
/// so the caller knows the leader is already reaped and must not be killed again.
/// A failed wait stays a failure.
/// `Continue` carries a non-zero pause.
#[invariant(::Continue { pause } => !pause.is_zero())]
#[invariant(::Finished(_) => true)]
#[invariant(::Failed(error) => error.kind() != ErrorKind::Interrupted)]
#[derive(Debug)]
pub enum WaitStep<S> {
    Continue { pause: Duration },
    Finished(S),
    TimedOut,
    TimedOutAfterExit,
    Failed(io::Error),
}

/// The result of a bounded reap.
/// `Reaped` keeps the leader status and any group-kill error.
/// Signal errors are never an absent process or group.
/// `Unreaped` is a leader that is still running at the deadline.
/// `PollFailed` is one poll error other than an interrupt, with any signal errors.
#[invariant(::Reaped { group_error, .. } => is_retained_signal_error(group_error))]
#[invariant(::Unreaped { kill_error, group_error } => is_retained_signal_error(kill_error) && is_retained_signal_error(group_error))]
#[invariant(::PollFailed { error, kill_error, group_error } => error.kind() != ErrorKind::Interrupted && is_retained_signal_error(kill_error) && is_retained_signal_error(group_error))]
#[derive(Debug)]
pub enum ReapAfterKill<S> {
    Reaped {
        status: S,
        group_error: Option<io::Error>,
    },
    Unreaped {
        kill_error: Option<io::Error>,
        group_error: Option<io::Error>,
    },
    PollFailed {
        error: io::Error,
        kill_error: Option<io::Error>,
        group_error: Option<io::Error>,
    },
}

impl<S> ReapAfterKill<S> {
    /// True when the leader was reaped.
    #[requires(true)]
    #[ensures(true)]
    pub fn is_reaped(&self) -> bool {
        matches!(self.as_data(), ReapAfterKillData::Reaped { .. })
    }

    /// Text for any failure recorded during the stop.
    /// A group-kill error, a process-kill error, and one poll error stay in the text.
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|text| !text.is_empty()))]
    pub fn failure_text(&self) -> Option<String> {
        let (group_error, kill_error, poll_error) = match self.as_data() {
            ReapAfterKillData::Reaped { group_error, .. } => (group_error.as_ref(), None, None),
            ReapAfterKillData::Unreaped {
                kill_error,
                group_error,
            } => (group_error.as_ref(), kill_error.as_ref(), None),
            ReapAfterKillData::PollFailed {
                error,
                kill_error,
                group_error,
            } => (group_error.as_ref(), kill_error.as_ref(), Some(error)),
        };
        let mut parts = Vec::new();
        if let Some(error) = group_error {
            parts.push(format!("the group kill failed: {error}"));
        }
        if let Some(error) = kill_error {
            parts.push(format!("the process kill failed: {error}"));
        }
        if let Some(error) = poll_error {
            parts.push(format!("the poll failed: {error}"));
        }
        if parts.is_empty() {
            None
        } else {
            Some(parts.join(". "))
        }
    }
}

/// True when a stored signal error is a real failure.
/// An absent process or group is not stored.
#[requires(true)]
#[ensures(true)]
fn is_retained_signal_error(error: &Option<io::Error>) -> bool {
    error
        .as_ref()
        .is_none_or(|error| !is_absent_group_error(error))
}

/// True when the process or the group is already gone.
/// `ESRCH` is that absence on Unix.
/// [`ErrorKind::NotFound`] is the same absence for a caller that has no raw code.
#[requires(true)]
#[ensures(true)]
fn is_absent_group_error(error: &io::Error) -> bool {
    if error.kind() == ErrorKind::NotFound {
        return true;
    }
    #[cfg(unix)]
    {
        error.raw_os_error() == Some(libc::ESRCH)
    }
    #[cfg(not(unix))]
    {
        false
    }
}

#[requires(true)]
#[ensures(true)]
fn retain_error(result: io::Result<()>) -> Option<io::Error> {
    match result {
        Ok(()) => None,
        Err(error) if is_absent_group_error(&error) => None,
        Err(error) => Some(error),
    }
}

/// One non-blocking poll.
/// An interrupt is its own observation.
/// Any other poll error is `Failed`.
#[requires(true)]
#[ensures(true)]
pub fn poll_child<C: PollableChild>(child: &mut C) -> ChildPoll<C::Status> {
    match child.try_wait() {
        Ok(Some(status)) => new!(ChildPoll::Exited(status)),
        Ok(None) => new!(ChildPoll::Running),
        Err(error) if error.kind() == ErrorKind::Interrupted => new!(ChildPoll::Interrupted),
        Err(error) => new!(ChildPoll::Failed(error)),
    }
}

/// The pause before the next poll.
/// `None` means the deadline is due.
/// The pause stops at the time that remains.
#[requires(true)]
#[ensures(ret.is_none_or(|pause| !pause.is_zero() && pause <= POLL_PAUSE))]
#[ensures(ret.is_none_or(|pause| now < deadline && pause <= deadline.saturating_duration_since(now)))]
pub fn poll_pause(now: Instant, deadline: Instant) -> Option<Duration> {
    remaining_before(now, deadline).map(|remaining| POLL_PAUSE.min(remaining))
}

/// Choose the next step for a bounded wait.
/// The deadline is checked before a result is accepted.
/// An exit first observed at the deadline or later is `TimedOutAfterExit`.
/// A failed wait stays a failure.
#[requires(true)]
#[ensures(true)]
pub fn wait_step<S>(poll: ChildPoll<S>, now: Instant, deadline: Instant) -> WaitStep<S> {
    let late = now >= deadline;
    match poll.into_data() {
        ChildPollData::Failed(error) => new!(WaitStep::Failed(error)),
        ChildPollData::Exited(status) if !late => new!(WaitStep::Finished(status)),
        ChildPollData::Exited(_) => new!(WaitStep::TimedOutAfterExit),
        ChildPollData::Running | ChildPollData::Interrupted if late => new!(WaitStep::TimedOut),
        ChildPollData::Running | ChildPollData::Interrupted => match poll_pause(now, deadline) {
            Some(pause) => new!(WaitStep::Continue { pause }),
            None => new!(WaitStep::TimedOut),
        },
    }
}

/// Poll until `deadline`.
/// The clock is read after each poll returns.
/// The deadline is checked before that result is accepted.
/// Never returns [`WaitStepData::Continue`].
#[requires(true)]
#[ensures(!matches!(ret.as_data(), WaitStepData::Continue { .. }))]
pub fn wait_until<C: PollableChild>(
    child: &mut C,
    deadline: Instant,
    clock: &dyn Clock,
) -> WaitStep<C::Status> {
    loop {
        let poll = poll_child(child);
        let now = clock.now();
        let step = wait_step(poll, now, deadline);
        if let WaitStepData::Continue { pause } = step.as_data() {
            let pause = *pause;
            std::thread::sleep(pause);
            continue;
        }
        return step;
    }
}

/// Kill `child`, then poll until the capped deadline.
/// The cap is one drain after the call, and it is never later than `deadline`.
/// A leader that is already reaped keeps that status.
/// The process kill does not run again for that leader.
/// A group kill still runs when `kill_group` is set.
/// That group-kill error stays with the reaped status.
/// A poll error other than an interrupt ends the reap at once.
/// An initial poll error does not kill the leader, because its pid may be reused.
/// That error is stored once, along with any signal errors already observed.
/// The caller leaves an unreaped child unreaped.
#[requires(true)]
#[ensures(true)]
pub fn reap_after_kill<C: PollableChild>(
    child: &mut C,
    deadline: Instant,
    kill_group: bool,
    clock: &dyn Clock,
) -> ReapAfterKill<C::Status> {
    let limit = deadline_after_kill(deadline, clock.now());
    match poll_child(child).into_data() {
        ChildPollData::Exited(status) => {
            let group_error = signal_group(child, kill_group);
            new!(ReapAfterKill::Reaped {
                status,
                group_error
            })
        }
        ChildPollData::Failed(error) => {
            // A non-interrupt poll error means the leader may already be reaped
            // (for example, auto-reaped under an ignored SIGCHLD). Do not send a
            // process kill that could hit a reused pid; still signal the group if
            // requested so surviving grandchildren stop.
            let group_error = signal_group(child, kill_group);
            new!(ReapAfterKill::PollFailed {
                error,
                kill_error: None,
                group_error,
            })
        }
        ChildPollData::Running | ChildPollData::Interrupted => {
            let group_error = signal_group(child, kill_group);
            let kill_error = retain_error(child.kill());
            match poll_child(child).into_data() {
                ChildPollData::Exited(status) => {
                    new!(ReapAfterKill::Reaped {
                        status,
                        group_error
                    })
                }
                ChildPollData::Failed(error) => {
                    new!(ReapAfterKill::PollFailed {
                        error,
                        kill_error,
                        group_error,
                    })
                }
                ChildPollData::Running | ChildPollData::Interrupted => {
                    reap_until(child, limit, kill_error, group_error, clock)
                }
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn signal_group<C: PollableChild>(child: &mut C, kill_group: bool) -> Option<io::Error> {
    if kill_group {
        retain_error(child.kill_group())
    } else {
        None
    }
}

#[requires(true)]
#[ensures(true)]
fn reap_until<C: PollableChild>(
    child: &mut C,
    limit: Instant,
    kill_error: Option<io::Error>,
    group_error: Option<io::Error>,
    clock: &dyn Clock,
) -> ReapAfterKill<C::Status> {
    loop {
        let now = clock.now();
        let Some(pause) = poll_pause(now, limit) else {
            return new!(ReapAfterKill::Unreaped {
                kill_error,
                group_error,
            });
        };
        std::thread::sleep(pause);
        match poll_child(child).into_data() {
            ChildPollData::Exited(status) => {
                return new!(ReapAfterKill::Reaped {
                    status,
                    group_error
                });
            }
            ChildPollData::Failed(error) => {
                return new!(ReapAfterKill::PollFailed {
                    error,
                    kill_error,
                    group_error,
                });
            }
            ChildPollData::Running | ChildPollData::Interrupted => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;
    use crate::SystemClock;

    #[invariant(start < cutoff)]
    struct ReapClock {
        start: Instant,
        cutoff: Instant,
        reads: std::sync::atomic::AtomicUsize,
    }

    impl ReapClock {
        #[requires(after >= Duration::from_millis(1))]
        #[ensures(ret.cutoff == ret.start + after)]
        fn new(after: Duration) -> Self {
            let start = Instant::now();
            new!(ReapClock {
                start,
                cutoff: start + after,
                reads: std::sync::atomic::AtomicUsize::new(0),
            })
        }

        #[requires(true)]
        #[ensures(true)]
        fn assert_cutoff_sampled(&self) {
            assert_eq!(self.reads.load(std::sync::atomic::Ordering::Relaxed), 3);
        }
    }

    #[contract_trait]
    impl Clock for ReapClock {
        fn now(&self) -> Instant {
            match self
                .reads
                .fetch_add(1, std::sync::atomic::Ordering::Relaxed)
            {
                0 => self.start,
                1 => self.cutoff - Duration::from_millis(1),
                2 => self.cutoff,
                _ => panic!("the reap polled after the cutoff"),
            }
        }
    }

    /// A child whose poll never returns a status unless the test sets one.
    /// Any field combination is a valid test control.
    #[invariant(true)]
    struct StuckChild {
        kill_error: Option<ErrorKind>,
        kills: u32,
        polls: u32,
        status: Option<u8>,
        status_after_kill: Option<u8>,
        poll_error: Option<ErrorKind>,
        poll_error_after_kill: Option<ErrorKind>,
        group_id: u32,
        group_signals: u32,
        group_argument: Option<i32>,
    }

    impl StuckChild {
        #[requires(true)]
        #[ensures(true)]
        fn stuck() -> Self {
            Self {
                kill_error: None,
                kills: 0,
                polls: 0,
                status: None,
                status_after_kill: None,
                poll_error: None,
                poll_error_after_kill: None,
                group_id: 1,
                group_signals: 0,
                group_argument: None,
            }
        }

        #[requires(true)]
        #[ensures(true)]
        fn refused() -> Self {
            Self {
                kill_error: Some(ErrorKind::PermissionDenied),
                kills: 0,
                polls: 0,
                status: None,
                status_after_kill: None,
                poll_error: None,
                poll_error_after_kill: None,
                group_id: 1,
                group_signals: 0,
                group_argument: None,
            }
        }
    }

    #[contract_trait]
    impl PollableChild for StuckChild {
        type Status = u8;

        fn kill_group(&mut self) -> io::Result<()> {
            // The model records the argument.
            // It does not call `kill`.
            // A pid of 1 must not become `-1`.
            self.group_signals += 1;
            match group_kill_argument(self.group_id) {
                Ok(argument) => {
                    self.group_argument = Some(argument);
                    Ok(())
                }
                Err(error) => {
                    self.group_argument = None;
                    Err(error)
                }
            }
        }

        fn kill(&mut self) -> io::Result<()> {
            self.kills += 1;
            if let Some(kind) = self.poll_error_after_kill {
                self.poll_error = Some(kind);
            }
            if let Some(kind) = self.kill_error {
                return Err(io::Error::new(kind, "kill failed"));
            }
            if let Some(status) = self.status_after_kill {
                self.status = Some(status);
            }
            Ok(())
        }

        fn try_wait(&mut self) -> io::Result<Option<u8>> {
            self.polls += 1;
            if let Some(kind) = self.poll_error {
                return Err(io::Error::new(kind, "no child processes"));
            }
            Ok(self.status)
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reap_returns_while_a_child_never_reaps() {
        let mut child = StuckChild::stuck();
        let clock = ReapClock::new(Duration::from_millis(100));
        let reap = reap_after_kill(&mut child, clock.cutoff, false, &clock);
        clock.assert_cutoff_sampled();
        let ReapAfterKillData::Unreaped {
            kill_error,
            group_error,
        } = reap.into_data()
        else {
            panic!("the stuck child stays unreaped");
        };
        assert!(kill_error.is_none(), "the kill was accepted");
        assert!(group_error.is_none());
        assert!(child.kills == 1, "the kill ran once");
        assert!(child.polls > 1, "the reap polled after the kill");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reap_reports_a_kill_error_inside_the_bound() {
        let mut child = StuckChild::refused();
        let clock = ReapClock::new(Duration::from_millis(100));
        let reap = reap_after_kill(&mut child, clock.cutoff, false, &clock);
        clock.assert_cutoff_sampled();
        let ReapAfterKillData::Unreaped {
            kill_error,
            group_error,
        } = reap.into_data()
        else {
            panic!("a refused kill does not reap");
        };
        let error = kill_error.expect("the kill error is kept");
        assert!(error.to_string().contains("kill failed"), "{error}");
        assert!(group_error.is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reap_keeps_a_status_without_killing_again() {
        let mut child = StuckChild::stuck();
        child.status = Some(7);
        let reap = reap_after_kill(
            &mut child,
            Instant::now() + Duration::from_secs(5),
            false,
            &SystemClock,
        );
        let ReapAfterKillData::Reaped {
            status,
            group_error,
        } = reap.into_data()
        else {
            panic!("an exited child stays reaped");
        };
        assert_eq!(status, 7);
        assert!(group_error.is_none());
        assert_eq!(child.kills, 0, "an exited child is not killed");
        assert_eq!(child.group_signals, 0, "the group kill is off");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_group_id_of_one_does_not_form_a_signal_for_every_process() {
        let mut child = StuckChild::stuck();
        child.status = Some(7);
        let reap = reap_after_kill(
            &mut child,
            Instant::now() + Duration::from_secs(5),
            true,
            &SystemClock,
        );
        let ReapAfterKillData::Reaped {
            status,
            group_error,
        } = reap.into_data()
        else {
            panic!("an exited child stays reaped");
        };
        assert_eq!(status, 7);
        let error = group_error.expect("the group id is refused");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert!(error.to_string().contains("not a process group"), "{error}");
        assert_eq!(child.kills, 0, "an exited child is not killed");
        assert_eq!(child.group_signals, 1);
        assert_eq!(child.group_argument, None);
        assert_ne!(child.group_argument, Some(-1));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_live_leader_keeps_a_group_kill_error_when_the_process_kill_reaps_it() {
        let mut child = StuckChild::stuck();
        child.group_id = 1;
        child.status_after_kill = Some(9);
        let reap = reap_after_kill(
            &mut child,
            Instant::now() + Duration::from_secs(5),
            true,
            &SystemClock,
        );
        let ReapAfterKillData::Reaped {
            status,
            group_error,
        } = reap.into_data()
        else {
            panic!("the process kill reaped the leader");
        };
        assert_eq!(status, 9);
        let error = group_error.expect("the group kill stays with the status");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(child.kills, 1);
        assert_eq!(child.group_signals, 1);
        assert_eq!(child.group_argument, None);
        assert_ne!(child.group_argument, Some(-1));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_reaped_leader_still_signals_its_group() {
        let mut child = StuckChild::stuck();
        child.group_id = 2;
        child.status = Some(7);
        let reap = reap_after_kill(
            &mut child,
            Instant::now() + Duration::from_secs(5),
            true,
            &SystemClock,
        );
        let ReapAfterKillData::Reaped {
            status,
            group_error,
        } = reap.into_data()
        else {
            panic!("an exited child stays reaped");
        };
        assert_eq!(status, 7);
        assert!(group_error.is_none());
        assert_eq!(child.kills, 0, "an exited child is not killed");
        assert_eq!(child.group_signals, 1);
        assert_eq!(child.group_argument, Some(-2));
        assert!(child.group_argument.is_some_and(|argument| argument < -1));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_group_id_that_does_not_fit_is_refused() {
        for pid in [0_u32, 1, 0x8000_0000, u32::MAX] {
            let error = group_kill_argument(pid).expect_err("the id is refused");
            assert_eq!(error.kind(), ErrorKind::InvalidInput, "{pid}");
        }
        let argument = group_kill_argument(2).expect("pid 2 is a group");
        assert_eq!(argument, -2);
        let wide = group_kill_argument(i32::MAX as u32).expect("i32::MAX fits");
        assert_eq!(wide, -i32::MAX);
        assert!(wide < -1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_unreaped_bad_group_id_still_kills_the_process() {
        let mut child = StuckChild::stuck();
        let clock = ReapClock::new(Duration::from_millis(40));
        let reap = reap_after_kill(&mut child, clock.cutoff, true, &clock);
        clock.assert_cutoff_sampled();
        let ReapAfterKillData::Unreaped {
            kill_error,
            group_error,
        } = reap.into_data()
        else {
            panic!("the child stays unreaped");
        };
        assert!(kill_error.is_none(), "the process kill was accepted");
        let error = group_error.expect("the group id is refused");
        assert_eq!(error.kind(), ErrorKind::InvalidInput);
        assert_eq!(child.kills, 1, "the process kill still runs");
        assert_eq!(child.group_argument, None);
        assert_ne!(child.group_argument, Some(-1));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_poll_error_ends_the_reap_once() {
        let mut child = StuckChild::stuck();
        child.poll_error = Some(ErrorKind::Other);
        let started = Instant::now();
        let reap = reap_after_kill(
            &mut child,
            Instant::now() + Duration::from_secs(30),
            false,
            &SystemClock,
        );
        let elapsed = started.elapsed();
        assert!(!reap.is_reaped());
        let failure_text = reap
            .failure_text()
            .expect("a poll error produces failure text");
        assert!(
            failure_text.contains("no child processes"),
            "{failure_text}"
        );
        let ReapAfterKillData::PollFailed {
            error,
            kill_error,
            group_error,
        } = reap.into_data()
        else {
            panic!("the poll error ends the reap");
        };
        assert!(kill_error.is_none());
        assert!(group_error.is_none());
        let text = error.to_string();
        assert_ne!(error.kind(), ErrorKind::Interrupted);
        assert_eq!(text.matches("no child processes").count(), 1, "{text}");
        assert_eq!(child.polls, 1, "the reap polls once");
        assert_eq!(
            child.kills, 0,
            "an initial poll error must not kill a possibly reused pid"
        );
        assert!(
            elapsed < Duration::from_millis(200),
            "the reap ran for {elapsed:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_post_kill_poll_error_keeps_both_signal_errors() {
        let mut child = StuckChild::refused();
        child.group_id = 1;
        child.poll_error_after_kill = Some(ErrorKind::Other);
        let reap = reap_after_kill(
            &mut child,
            Instant::now() + Duration::from_secs(30),
            true,
            &SystemClock,
        );
        assert!(!reap.is_reaped());
        let text = reap
            .failure_text()
            .expect("all three errors stay in failure text");
        assert!(text.contains("the group kill failed:"), "{text}");
        assert!(
            text.contains("the process kill failed: kill failed"),
            "{text}"
        );
        assert!(
            text.contains("the poll failed: no child processes"),
            "{text}"
        );
        let ReapAfterKillData::PollFailed {
            error,
            kill_error,
            group_error,
        } = reap.into_data()
        else {
            panic!("the post-kill poll error ends the reap");
        };
        assert_eq!(error.kind(), ErrorKind::Other);
        assert_eq!(
            kill_error.expect("kill error is retained").kind(),
            ErrorKind::PermissionDenied
        );
        assert_eq!(
            group_error.expect("group error is retained").kind(),
            ErrorKind::InvalidInput
        );
        assert_eq!(child.kills, 1);
        assert_eq!(child.polls, 2);
        assert_eq!(child.group_signals, 1);
        assert_eq!(child.group_argument, None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_far_deadline_still_stops_one_second_after_the_kill() {
        let mut child = StuckChild::stuck();
        let clock = ReapClock::new(DRAIN_AFTER_DEADLINE);
        let reap = reap_after_kill(
            &mut child,
            clock.start + Duration::from_secs(30),
            false,
            &clock,
        );
        clock.assert_cutoff_sampled();
        let ReapAfterKillData::Unreaped {
            kill_error,
            group_error,
        } = reap.into_data()
        else {
            panic!("the child stays unreaped");
        };
        assert!(kill_error.is_none());
        assert!(group_error.is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_stop_deadline_is_at_most_one_drain_after_the_kill() {
        let start = Instant::now();
        let timeout = Duration::from_millis(50);
        let shared = shared_drain_deadline(&SystemClock, start, timeout);
        let near = start + timeout - Duration::from_micros(20);
        assert_eq!(
            deadline_after_kill(shared, near),
            near + DRAIN_AFTER_DEADLINE
        );
        let at_deadline = start + timeout;
        assert_eq!(
            deadline_after_kill(shared, at_deadline),
            at_deadline + DRAIN_AFTER_DEADLINE
        );
        let during_drain = at_deadline + Duration::from_millis(200);
        assert_eq!(deadline_after_kill(shared, during_drain), shared);
        assert_eq!(deadline_after_kill(shared, shared), shared);
        assert_eq!(
            deadline_after_kill(shared, shared + Duration::from_secs(5)),
            shared
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wait_step_rejects_success_after_the_deadline() {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(100);
        for stamp in [0_u64, 20, 41, 62, 84] {
            let now = start + Duration::from_millis(stamp);
            let step = wait_step(new!(ChildPoll::<u8>::Interrupted), now, deadline);
            let WaitStepData::Continue { pause } = step.into_data() else {
                panic!("stamp={stamp} is still inside the deadline");
            };
            assert!(pause <= POLL_PAUSE);
            assert!(now + pause <= deadline);
        }
        let near = start + Duration::from_millis(84);
        let WaitStepData::Continue { pause } =
            wait_step(new!(ChildPoll::<u8>::Interrupted), near, deadline).into_data()
        else {
            panic!("84 ms is still inside the deadline");
        };
        assert_eq!(pause, Duration::from_millis(16));
        let late = start + Duration::from_millis(105);
        assert!(matches!(
            wait_step(new!(ChildPoll::Exited(7_u8)), late, deadline).into_data(),
            WaitStepData::TimedOutAfterExit
        ));
        assert!(matches!(
            wait_step(new!(ChildPoll::Exited(7_u8)), deadline, deadline).into_data(),
            WaitStepData::TimedOutAfterExit
        ));
        assert!(matches!(
            wait_step(new!(ChildPoll::<u8>::Running), late, deadline).into_data(),
            WaitStepData::TimedOut
        ));
        assert!(matches!(
            wait_step(new!(ChildPoll::Exited(7_u8)), near, deadline).into_data(),
            WaitStepData::Finished(7)
        ));
        let failed = wait_step(
            new!(ChildPoll::<u8>::Failed(io::Error::new(
                ErrorKind::Other,
                "no child processes",
            ))),
            late,
            deadline,
        );
        let WaitStepData::Failed(error) = failed.into_data() else {
            panic!("a late poll error stays a failure");
        };
        assert_ne!(error.kind(), ErrorKind::Interrupted);
        assert_eq!(error.to_string().matches("no child processes").count(), 1);
        let early_gap = deadline
            .checked_sub(Duration::from_millis(4))
            .expect("the clock has a past instant");
        assert_eq!(
            poll_pause(early_gap, deadline),
            Some(Duration::from_millis(4))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wait_step_times_out_on_persistent_interrupts() {
        let start = Instant::now();
        let deadline = start + Duration::from_millis(100);
        let mut now = start;
        let outcome = loop {
            match wait_step(new!(ChildPoll::<u8>::Interrupted), now, deadline).into_data() {
                WaitStepData::Continue { pause } => {
                    now += pause;
                    assert!(now.saturating_duration_since(start) < Duration::from_secs(1));
                }
                outcome => break outcome,
            }
        };
        assert!(matches!(outcome, WaitStepData::TimedOut));
        assert!(now >= deadline);
    }
}
