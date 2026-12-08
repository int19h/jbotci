//! Test-only capped thread-local work counter shared by budget tests.
//!
//! Each counter holds a thread-local count and an optional in-flight cap.
//! Charging work checks the cap immediately so a runaway loop fails inside the
//! loop rather than after it finishes. Every active cap is installed through
//! [`WorkCounterGuard`], which restores the previous count and cap on drop,
//! including during stack unwinding.

use std::cell::Cell;
use std::thread::LocalKey;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};

/// Validated `(count, limit)` pair for a [`WorkCounter`].
#[invariant(
    limit.is_none_or(|cap| *count <= cap),
    "work count must not exceed active cap"
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CounterState {
    count: u64,
    limit: Option<u64>,
}

impl CounterState {
    const ZERO: Self = Self(data!(CounterState {
        count: 0,
        limit: None,
    }));

    #[requires(true)]
    #[ensures(ret.count == 0 && ret.limit == limit)]
    fn fresh(limit: Option<u64>) -> Self {
        new!(CounterState { count: 0, limit })
    }
}

/// Thread-local work counter with an optional in-flight cap.
///
/// The count never exceeds the active cap while the cap is set. Crossing the
/// cap panics immediately with the counter name, the attempted count, and the
/// cap.
#[invariant(!name.is_empty(), "work counter must have a non-empty name")]
#[derive(Debug)]
pub struct WorkCounter {
    name: &'static str,
    state: Cell<CounterState>,
}

impl WorkCounter {
    /// Create a named work counter starting at zero with no active cap.
    #[requires(!name.is_empty())]
    #[ensures(true)]
    pub const fn new(name: &'static str) -> Self {
        assert!(!name.is_empty(), "work counter must have a non-empty name");
        Self(data!(WorkCounter {
            name,
            state: Cell::new(CounterState::ZERO),
        }))
    }

    /// Name used in budget-exceeded panic messages.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn name(&self) -> &'static str {
        self.name
    }

    /// Current recorded work count.
    #[requires(true)]
    #[ensures(self.limit().is_none_or(|cap| ret <= cap))]
    pub fn count(&self) -> u64 {
        self.state.get().count
    }

    /// Currently active cap, or `None` when uncapped.
    #[requires(true)]
    #[ensures(true)]
    pub fn limit(&self) -> Option<u64> {
        self.state.get().limit
    }

    /// Charge one unit of work.
    ///
    /// Panics immediately when an active cap would be exceeded, naming the
    /// counter, the attempted count, and the cap.
    #[requires(true)]
    #[ensures(self.limit() == old(self.limit()))]
    #[ensures(self.count() == old(self.count()).saturating_add(1))]
    #[ensures(self.limit().is_none_or(|cap| self.count() <= cap))]
    pub fn charge(&self) {
        let state = self.state.get();
        if let Some(cap) = state.limit
            && state.count >= cap
        {
            let attempted = u128::from(state.count) + 1;
            panic!(
                "{name} budget exceeded: {attempted} > {cap}",
                name = self.name
            );
        }
        let next = new!(CounterState {
            count: state.count.saturating_add(1),
            limit: state.limit,
        });
        self.state.set(next);
    }

    /// Return the current count and reset it to zero, keeping any active cap.
    #[requires(true)]
    #[ensures(ret == old(self.count()))]
    #[ensures(self.count() == 0)]
    #[ensures(self.limit() == old(self.limit()))]
    pub fn take(&self) -> u64 {
        let state = self.state.get();
        self.state.set(CounterState::fresh(state.limit));
        state.count
    }

    /// Run `run` with a fresh zero count and `limit` installed on `counter`.
    ///
    /// Restores the previous count and cap before returning or unwinding.
    /// Returns the closure result and the count recorded during `run`.
    #[requires(true)]
    #[ensures(limit.is_none_or(|cap| ret.1 <= cap))]
    #[ensures(counter.with(WorkCounter::count) == old(counter.with(WorkCounter::count)))]
    #[ensures(counter.with(WorkCounter::limit) == old(counter.with(WorkCounter::limit)))]
    pub fn with_budget<R>(
        counter: &'static LocalKey<Self>,
        limit: Option<u64>,
        run: impl FnOnce() -> R,
    ) -> (R, u64) {
        let guard = WorkCounterGuard::begin(counter, limit);
        let result = run();
        let used = guard.count();
        drop(guard);
        (result, used)
    }

    /// Run `run` with a mandatory `usize` cap on `counter`.
    ///
    /// Convenience wrapper for tests whose budgets are expressed in `usize`.
    #[requires(true)]
    #[ensures(ret.1 <= limit)]
    #[ensures(counter.with(WorkCounter::count) == old(counter.with(WorkCounter::count)))]
    #[ensures(counter.with(WorkCounter::limit) == old(counter.with(WorkCounter::limit)))]
    pub fn with_usize_budget<R>(
        counter: &'static LocalKey<Self>,
        limit: usize,
        run: impl FnOnce() -> R,
    ) -> (R, usize) {
        let cap = u64::try_from(limit).expect("usize budget fits in u64");
        let (result, used) = Self::with_budget(counter, Some(cap), run);
        let used = usize::try_from(used).expect("used work fits within usize cap");
        (result, used)
    }
}

/// RAII guard that installs a fresh count and optional cap on a [`WorkCounter`]
/// and restores the previous state when dropped.
#[invariant(true)]
#[derive(Debug)]
pub struct WorkCounterGuard {
    counter: &'static LocalKey<WorkCounter>,
    previous: CounterState,
}

impl WorkCounterGuard {
    /// Start a guarded budget scope on `counter`, resetting its count to zero
    /// and installing `limit`.
    #[requires(true)]
    #[ensures(ret.count() == 0)]
    #[ensures(counter.with(WorkCounter::limit) == limit)]
    pub fn begin(counter: &'static LocalKey<WorkCounter>, limit: Option<u64>) -> Self {
        let previous = counter.with(|counter| counter.state.replace(CounterState::fresh(limit)));
        Self { counter, previous }
    }

    /// Work recorded since this guard began (or since the last [`Self::take`]).
    #[requires(true)]
    #[ensures(self.counter.with(WorkCounter::limit).is_none_or(|cap| ret <= cap))]
    pub fn count(&self) -> u64 {
        self.counter.with(WorkCounter::count)
    }

    /// Return recorded work and reset the counter to zero while keeping the
    /// active cap.
    #[requires(true)]
    #[ensures(ret == old(self.count()))]
    #[ensures(self.count() == 0)]
    pub fn take(&self) -> u64 {
        self.counter.with(WorkCounter::take)
    }
}

impl Drop for WorkCounterGuard {
    #[requires(true)]
    #[ensures(self.counter.with(WorkCounter::count) == self.previous.count)]
    #[ensures(self.counter.with(WorkCounter::limit) == self.previous.limit)]
    fn drop(&mut self) {
        let previous = self.previous;
        self.counter.with(|counter| counter.state.set(previous));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        static TEST_COUNTER: WorkCounter = const { WorkCounter::new("sample work") };
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn charge_counts_up_to_cap_and_restores_previous_state() {
        TEST_COUNTER.with(WorkCounter::take);
        TEST_COUNTER.with(WorkCounter::charge);
        TEST_COUNTER.with(WorkCounter::charge);
        assert_eq!(TEST_COUNTER.with(WorkCounter::count), 2);
        assert_eq!(TEST_COUNTER.with(WorkCounter::limit), None);

        let (value, used) = WorkCounter::with_budget(&TEST_COUNTER, Some(3), || {
            TEST_COUNTER.with(WorkCounter::charge);
            TEST_COUNTER.with(WorkCounter::charge);
            TEST_COUNTER.with(WorkCounter::charge);
            42
        });
        assert_eq!(value, 42);
        assert_eq!(used, 3);
        assert_eq!(TEST_COUNTER.with(WorkCounter::count), 2);
        assert_eq!(TEST_COUNTER.with(WorkCounter::limit), None);
        assert_eq!(TEST_COUNTER.with(WorkCounter::take), 2);
        assert_eq!(TEST_COUNTER.with(WorkCounter::count), 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn crossing_cap_panics_in_flight_with_name_count_and_cap_and_restores_state() {
        TEST_COUNTER.with(WorkCounter::take);
        let outer = WorkCounterGuard::begin(&TEST_COUNTER, Some(5));
        TEST_COUNTER.with(WorkCounter::charge);
        assert_eq!(outer.count(), 1);

        let mut reached_after_excess = false;
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            let _ = WorkCounter::with_budget(&TEST_COUNTER, Some(2), || {
                TEST_COUNTER.with(WorkCounter::charge);
                TEST_COUNTER.with(WorkCounter::charge);
                TEST_COUNTER.with(WorkCounter::charge);
                reached_after_excess = true;
            });
        }));
        assert!(
            !reached_after_excess,
            "the cap must fire during the charge, not after the closure finishes"
        );
        let payload = caught.expect_err("third charge must exceed cap of 2");
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .expect("panic payload is text");
        assert_eq!(message, "sample work budget exceeded: 3 > 2");

        // Outer state was restored across the unwind.
        assert_eq!(outer.count(), 1);
        assert_eq!(TEST_COUNTER.with(WorkCounter::limit), Some(5));
        drop(outer);
        assert_eq!(TEST_COUNTER.with(WorkCounter::count), 0);
        assert_eq!(TEST_COUNTER.with(WorkCounter::limit), None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zero_cap_panics_on_first_charge() {
        let caught = std::panic::catch_unwind(|| {
            let _ = WorkCounter::with_usize_budget(&TEST_COUNTER, 0, || {
                TEST_COUNTER.with(WorkCounter::charge);
            });
        });
        let payload = caught.expect_err("first charge must exceed cap of 0");
        let message = payload
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| payload.downcast_ref::<&str>().copied())
            .expect("panic payload is text");
        assert_eq!(message, "sample work budget exceeded: 1 > 0");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn uncapped_budget_counts_without_panicking() {
        let ((), used) = WorkCounter::with_budget(&TEST_COUNTER, None, || {
            for _ in 0..10 {
                TEST_COUNTER.with(WorkCounter::charge);
            }
        });
        assert_eq!(used, 10);
    }
}
