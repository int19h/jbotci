//! Monotonic time for native deadline owners.

use std::time::{Duration, Instant};

use bityzba::{contract_trait, ensures, invariant, requires};

/// Every sample from one clock must use the same timeline.
#[contract_trait]
pub trait Clock: Send + Sync {
    /// Samples never move backward.
    #[requires(true)]
    #[ensures(true)]
    fn now(&self) -> Instant;
}

#[invariant(true)]
#[derive(Clone, Copy, Debug)]
pub struct SystemClock;

#[contract_trait]
impl Clock for SystemClock {
    fn now(&self) -> Instant {
        Instant::now()
    }
}

/// The positive time left at this sample. Equality means expiry.
#[requires(true)]
#[ensures(ret == (now < deadline).then(|| deadline.duration_since(now)))]
pub fn remaining_before(now: Instant, deadline: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(now)
        .filter(|remaining| !remaining.is_zero())
}
