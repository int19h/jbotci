//! Cooperative cancellation, and native process stops.
//!
//! The value those crates load is an atomic flag. It does not read a clock:
//! `std::time::Instant` panics on `wasm32-unknown-unknown`. The owner sets the
//! flag when a deadline passes. A check in a hot loop is one acquire load.
//! Callers that have no deadline hold [`CancellationToken::never`], whose flag
//! stays clear for the life of the process.
//!
//! Native targets also stop a child process. The stop can signal one process
//! group, then reap the leader until a deadline. `wasm32-unknown-unknown` does
//! not see those types.

use std::fmt;
use std::sync::Arc;
#[cfg(feature = "cancellation_test_hook")]
use std::sync::atomic::AtomicUsize;
use std::sync::atomic::{AtomicBool, Ordering};

#[allow(unused_imports)]
use bityzba::{contract_trait, ensures, expensive_ensures, invariant, new, requires};

/// Flag shared by one computation and the owner that may stop it.
///
/// Equality is pointer equality. Two tokens are the same admission only when
/// they share one flag. Every [`CancellationToken::never`] value shares one
/// static flag, so default options stay equal.
#[invariant(true)]
#[derive(Debug, Clone)]
pub struct CancellationToken {
    flag: Arc<AtomicBool>,
    /// After this many clear loads, store the flag. The load that stores it
    /// still returns clear, so the following load is the one that stops.
    /// Absent on a production token. The field itself is absent unless the
    /// test feature is on, so a production load does not branch.
    #[cfg(feature = "cancellation_test_hook")]
    trip_after: Option<Arc<AtomicUsize>>,
    /// Counts clear loads. Tests read it to learn which load is last.
    #[cfg(feature = "cancellation_test_hook")]
    seen: Option<Arc<AtomicUsize>>,
}

impl PartialEq for CancellationToken {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.flag, &other.flag)
    }
}

impl Eq for CancellationToken {}

impl Default for CancellationToken {
    #[requires(true)]
    #[ensures(!ret.is_cancelled_uninstrumented())]
    fn default() -> Self {
        Self::never()
    }
}

impl CancellationToken {
    /// A token that no owner can set.
    ///
    /// The CLI, the browser compute worker, and tests pass this value. Their
    /// results stay the results of an uninterrupted computation.
    #[requires(true)]
    #[ensures(!ret.is_cancelled_uninstrumented())]
    pub fn never() -> Self {
        static FLAG: jbotci_process_table::ProcessTable<Arc<AtomicBool>> =
            jbotci_process_table::ProcessTable::new(|| Arc::new(AtomicBool::new(false)));
        Self {
            flag: Arc::clone(&FLAG),
            #[cfg(feature = "cancellation_test_hook")]
            trip_after: None,
            #[cfg(feature = "cancellation_test_hook")]
            seen: None,
        }
    }

    /// A token whose Nth clear load stores the flag after returning clear.
    ///
    /// The next load then reports cancellation. A test picks N so that load is
    /// the checkpoint under test. Removing that load leaves the flag clear for
    /// the return, and the test stops seeing an interrupted result. The
    /// constructor performs the first counted load so `checks == 1` starts
    /// already tripped, matching [`assert_exit_check`].
    #[cfg(feature = "cancellation_test_hook")]
    #[requires(checks > 0)]
    #[ensures(ret.is_cancelled_uninstrumented() == (checks == 1))]
    pub fn trip_after_checks(checks: usize) -> Self {
        let mut token = CancellationSource::new().token();
        token.trip_after = Some(Arc::new(AtomicUsize::new(checks)));
        let _ = token.load_counted();
        token
    }

    /// A clear token and a counter of its clear `is_cancelled` loads.
    ///
    /// The constructor performs one initial counted load so `N` starts at `1`,
    /// matching [`Self::trip_after_checks`] and [`assert_exit_check`].
    #[cfg(feature = "cancellation_test_hook")]
    #[requires(true)]
    #[ensures(!ret.0.is_cancelled_uninstrumented())]
    pub fn counting() -> (Self, Arc<AtomicUsize>) {
        let seen = Arc::new(AtomicUsize::new(0));
        let mut token = CancellationSource::new().token();
        token.seen = Some(Arc::clone(&seen));
        let _ = token.load_counted();
        (token, seen)
    }

    /// Read the shared flag directly without stage, counting, or trip
    /// instrumentation. Contracts call this so postconditions never fire
    /// triggers, record checkpoints, or consume trip budgets.
    #[inline]
    #[requires(true)]
    #[ensures(true)]
    pub fn is_cancelled_uninstrumented(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }

    /// One acquire load of the shared flag.
    ///
    /// Hot loops call this and nothing else. The load is acquire so it sees a
    /// release store from [`CancellationSource::cancel`]. With the test
    /// feature off, this function is that load and nothing more.
    #[inline]
    #[requires(true)]
    #[ensures(true)]
    pub fn is_cancelled(&self) -> bool {
        #[cfg(feature = "cancellation_test_hook")]
        stage::on_work(self);
        let cancelled = self.load_counted();
        #[cfg(feature = "cancellation_test_hook")]
        stage::record_work(self, cancelled);
        cancelled
    }

    /// The interrupted outcome when the flag is set, otherwise success.
    ///
    /// A hot loop that only needs the load calls [`Self::is_cancelled`]. This
    /// helper is for a checkpoint that leaves the function.
    #[inline]
    #[requires(true)]
    #[ensures(ret.is_ok() || self.is_cancelled_uninstrumented())]
    pub fn check(&self) -> Result<(), Interrupted> {
        if self.is_cancelled() {
            Err(Interrupted)
        } else {
            Ok(())
        }
    }

    /// One load for a stage's entry poll. Entry polls never fire a work
    /// trigger and never record work; they only report the flag. They
    /// still count for the counting and trip test hooks, so a final
    /// check after them sees the same load total as any other load.
    #[inline]
    #[requires(true)]
    #[ensures(true)]
    pub fn is_cancelled_entry(&self) -> bool {
        #[cfg(feature = "cancellation_test_hook")]
        stage::record_boundary(stage::CheckpointPurpose::Entry, self);
        self.load_counted()
    }

    /// One load for a stage's exit poll. Exit polls never fire a work
    /// trigger and never record work; they only report the flag. They
    /// still count for the counting and trip test hooks, so a final
    /// check after them sees the same load total as any other load.
    #[inline]
    #[requires(true)]
    #[ensures(true)]
    pub fn is_cancelled_exit(&self) -> bool {
        #[cfg(feature = "cancellation_test_hook")]
        stage::record_boundary(stage::CheckpointPurpose::Exit, self);
        self.load_counted()
    }

    /// The flag load with its counting and trip bookkeeping, shared by
    /// the work load and the boundary loads.
    #[inline]
    #[requires(true)]
    #[ensures(true)]
    fn load_counted(&self) -> bool {
        let cancelled = self.flag.load(Ordering::Acquire);
        #[cfg(feature = "cancellation_test_hook")]
        if !cancelled {
            if let Some(seen) = &self.seen {
                seen.fetch_add(1, Ordering::Relaxed);
            }
            if let Some(remaining) = &self.trip_after {
                let previous = remaining.fetch_sub(1, Ordering::Relaxed);
                if previous == 1 {
                    self.flag.store(true, Ordering::Release);
                }
            }
        }
        cancelled
    }

    /// The interrupted outcome of an entry poll.
    #[inline]
    #[requires(true)]
    #[ensures(ret.is_ok() || self.is_cancelled_uninstrumented())]
    pub fn check_entry(&self) -> Result<(), Interrupted> {
        if self.is_cancelled_entry() {
            Err(Interrupted)
        } else {
            Ok(())
        }
    }

    /// The interrupted outcome of an exit poll.
    #[inline]
    #[requires(true)]
    #[ensures(ret.is_ok() || self.is_cancelled_uninstrumented())]
    pub fn check_exit(&self) -> Result<(), Interrupted> {
        if self.is_cancelled_exit() {
            Err(Interrupted)
        } else {
            Ok(())
        }
    }
}

/// Owner of a cancellation flag.
///
/// The server creates one source for each admitted computation and sets it
/// when that computation's deadline passes. Clones share the flag. Dropping a
/// source does not set the flag: a finished owner must not cancel a token that
/// a caller still holds from an earlier clone that outlived this value.
#[invariant(true)]
#[derive(Debug, Clone)]
pub struct CancellationSource {
    flag: Arc<AtomicBool>,
}

impl CancellationSource {
    #[requires(true)]
    #[ensures(!ret.is_cancelled())]
    pub fn new() -> Self {
        Self {
            flag: Arc::new(AtomicBool::new(false)),
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_cancelled_uninstrumented() || self.is_cancelled())]
    pub fn token(&self) -> CancellationToken {
        CancellationToken {
            flag: Arc::clone(&self.flag),
            #[cfg(feature = "cancellation_test_hook")]
            trip_after: None,
            #[cfg(feature = "cancellation_test_hook")]
            seen: None,
        }
    }

    #[requires(true)]
    #[ensures(self.is_cancelled())]
    pub fn cancel(&self) {
        self.flag.store(true, Ordering::Release);
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn is_cancelled(&self) -> bool {
        self.flag.load(Ordering::Acquire)
    }
}

impl Default for CancellationSource {
    #[requires(true)]
    #[ensures(!ret.is_cancelled())]
    fn default() -> Self {
        Self::new()
    }
}

/// A computation stopped because its cancellation flag was set.
///
/// This is not a morphology error and not a syntax error. Callers match it by
/// type. Layers that were cancelled return this value instead of a partial
/// word, parse, or rendering.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Interrupted;

impl fmt::Display for Interrupted {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str("computation interrupted")
    }
}

impl std::error::Error for Interrupted {}

/// Chunked work counter for cooperative cancellation in bounded loops.
///
/// Accumulates consumed input or step units and polls a [`CancellationToken`]
/// once every [`Self::CHUNK`] units.
#[invariant(*pending < WorkCounter::CHUNK)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct WorkCounter {
    pending: usize,
}

impl Default for WorkCounter {
    #[requires(true)]
    #[ensures(ret.pending() == 0)]
    fn default() -> Self {
        Self::new()
    }
}

impl WorkCounter {
    /// Units of consumed work between cancellation polls.
    pub const CHUNK: usize = 256;

    /// A zeroed work counter.
    #[inline]
    #[requires(true)]
    #[ensures(ret.pending() == 0)]
    pub fn new() -> Self {
        new!(Self { pending: 0 })
    }

    /// Units accumulated since the last chunk boundary.
    #[inline]
    #[requires(true)]
    #[ensures(ret < Self::CHUNK)]
    pub fn pending(&self) -> usize {
        self.pending
    }

    /// Add `delta` work units and poll `cancellation` if a [`Self::CHUNK`]
    /// boundary was crossed. Returns `Ok(true)` when a poll occurred.
    #[inline]
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    pub fn poll(
        &mut self,
        delta: usize,
        cancellation: &CancellationToken,
    ) -> Result<bool, Interrupted> {
        let total = self.pending.saturating_add(delta);
        if total >= Self::CHUNK {
            *self = new!(Self {
                pending: total % Self::CHUNK
            });
            cancellation.check()?;
            Ok(true)
        } else {
            *self = new!(Self { pending: total });
            Ok(false)
        }
    }

    /// Cooperatively cancellable `str::trim`, polling one unit per scanned
    /// leading or trailing whitespace character.
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    #[expensive_ensures(
        ret.as_ref().is_ok_and(|trimmed| *trimmed == source.trim())
            || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
    )]
    pub fn trim_str<'a>(
        &mut self,
        source: &'a str,
        cancellation: &CancellationToken,
    ) -> Result<&'a str, Interrupted> {
        let mut start = None;
        for (index, ch) in source.char_indices() {
            let _ = self.poll(1, cancellation)?;
            if !ch.is_whitespace() {
                start = Some(index);
                break;
            }
        }
        let Some(first) = start else {
            return Ok("");
        };
        let tail = &source[first..];
        for (offset, ch) in tail.char_indices().rev() {
            let _ = self.poll(1, cancellation)?;
            if !ch.is_whitespace() {
                return Ok(&tail[..offset + ch.len_utf8()]);
            }
        }
        Ok("")
    }

    /// Append `source` onto `target` in UTF-8 character-boundary slices of up
    /// to [`Self::CHUNK`] + 3 (259) bytes — rounding a proposed [`Self::CHUNK`]
    /// split forward by at most three UTF-8 continuation bytes to reach the
    /// next `char` boundary — and charge each copied slice's full byte length
    /// to [`Self::poll`]. A short final slice whose accumulated
    /// [`Self::pending`] total stays below [`Self::CHUNK`] finishes without
    /// polling `cancellation` here; callers rely on their surrounding loop or
    /// exit polls.
    #[requires(true)]
    #[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
    pub fn push_str(
        &mut self,
        target: &mut String,
        source: &str,
        cancellation: &CancellationToken,
    ) -> Result<(), Interrupted> {
        let mut start = 0usize;
        while start < source.len() {
            let remaining = Self::CHUNK.saturating_sub(self.pending).max(1);
            let mut end = start.saturating_add(remaining).min(source.len());
            while end < source.len() && !source.is_char_boundary(end) {
                end += 1;
            }
            let _ = self.poll(end - start, cancellation)?;
            target.push_str(&source[start..end]);
            start = end;
        }
        Ok(())
    }

    /// Copy `source` into an owned `String` by charging its byte length (at
    /// least 1 unit when empty) to [`Self::poll`], delegating to
    /// [`Self::push_str`] in UTF-8 character-boundary slices of at most
    /// [`Self::CHUNK`] + 3 (259) bytes when `source.len() > Self::CHUNK`. A
    /// short `source` or short final slice whose accumulated [`Self::pending`]
    /// total stays below [`Self::CHUNK`] finishes without polling
    /// `cancellation` here; callers rely on their surrounding loop or exit
    /// polls.
    #[requires(true)]
    #[ensures(
        ret.as_ref().is_ok_and(|copied| copied.len() == source.len())
            || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
    )]
    #[expensive_ensures(
        ret.as_ref().is_ok_and(|copied| copied == source)
            || (ret.is_err() && cancellation.is_cancelled_uninstrumented())
    )]
    pub fn clone_str(
        &mut self,
        source: &str,
        cancellation: &CancellationToken,
    ) -> Result<String, Interrupted> {
        if source.len() <= Self::CHUNK {
            let _ = self.poll(source.len().max(1), cancellation)?;
            return Ok(source.to_owned());
        }
        let mut output = String::new();
        self.push_str(&mut output, source, cancellation)?;
        Ok(output)
    }
}

/// Prove that the last clear load turns a late flag into an interrupt.
///
/// `counting` records N on a clear run. `trip_after_checks(N - 1)` must
/// return the interrupted error. `trip_after_checks(N)` must succeed.
/// N includes the constructor load, so a call that never loads the token
/// fails the `N >= 2` assert.
#[cfg(feature = "cancellation_test_hook")]
#[requires(true)]
#[ensures(true)]
pub fn assert_exit_check<T: fmt::Debug, E: fmt::Debug>(
    run: impl Fn(&CancellationToken) -> Result<T, E>,
    interrupted: impl Fn(&E) -> bool,
) -> T {
    let (token, seen) = CancellationToken::counting();
    run(&token).expect("an untripped token finishes");
    let n = seen.load(Ordering::Relaxed);
    assert!(n >= 2, "the call never loaded the token");
    let error = run(&CancellationToken::trip_after_checks(n - 1))
        .expect_err("the last load stops the call");
    assert!(interrupted(&error));
    run(&CancellationToken::trip_after_checks(n)).expect("one more clear load finishes the call")
}

mod stage;
#[cfg(feature = "cancellation_test_hook")]
pub use stage::StageObserver;
pub use stage::{CancellationStage, StageGuard, enter_stage};

mod support;
pub use support::{panic_message, read_retrying_interrupt};

#[cfg(not(target_arch = "wasm32"))]
mod clock;
#[cfg(not(target_arch = "wasm32"))]
pub use clock::{Clock, SystemClock, remaining_before};

#[cfg(not(target_arch = "wasm32"))]
mod process;
#[cfg(not(target_arch = "wasm32"))]
pub use process::*;

#[cfg(test)]
mod tests {
    use std::thread;
    use std::time::Duration;

    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn never_stays_clear_and_a_source_sets_only_its_own_flag() {
        let never = CancellationToken::never();
        assert!(!never.is_cancelled());
        let source = CancellationSource::new();
        let token = source.token();
        assert!(!token.is_cancelled());
        assert_ne!(token, never);
        source.cancel();
        assert!(token.is_cancelled());
        assert!(source.token().is_cancelled());
        assert!(!CancellationToken::never().is_cancelled());
        assert_eq!(CancellationToken::never(), CancellationToken::default());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_flag_set_on_another_thread_is_visible_to_the_token() {
        let source = CancellationSource::new();
        let token = source.token();
        thread::scope(|scope| {
            let handle = scope.spawn(move || {
                thread::sleep(Duration::from_millis(50));
                source.cancel();
            });
            // The other thread sleeps 50 ms, then stores the flag.
            // This ceiling only fails a test whose flag never becomes visible.
            // A loaded debug run still finishes well inside 30 s.
            let started = std::time::Instant::now();
            while !token.is_cancelled() {
                assert!(
                    started.elapsed() < Duration::from_secs(30),
                    "the token did not observe the other thread"
                );
                thread::sleep(Duration::from_millis(5));
            }
            handle.join().expect("canceller thread");
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn work_counter_polls_at_chunk_boundaries_and_copies_utf8_text() {
        let never = CancellationToken::never();
        let mut work = WorkCounter::new();
        assert!(!work.poll(WorkCounter::CHUNK - 1, &never).unwrap());
        assert_eq!(work.pending(), WorkCounter::CHUNK - 1);
        assert!(work.poll(1, &never).unwrap());
        assert_eq!(work.pending(), 0);

        let padded = format!(
            "{}klama — ☃{}",
            " ".repeat(WorkCounter::CHUNK + 5),
            "\t".repeat(WorkCounter::CHUNK + 7)
        );
        assert_eq!(work.trim_str(&padded, &never).unwrap(), "klama — ☃");

        let long_utf8 = "é☃𐍈a".repeat(200);
        assert_eq!(work.clone_str(&long_utf8, &never).unwrap(), long_utf8);

        let source = CancellationSource::new();
        source.cancel();
        let cancelled = source.token();
        let mut stopped = WorkCounter::new();
        assert_eq!(stopped.trim_str(&padded, &cancelled), Err(Interrupted));
        assert_eq!(stopped.clone_str(&long_utf8, &cancelled), Err(Interrupted));

        // 255 ASCII bytes followed by 4-byte U+1F600 rounds the first slice to
        // 259 (`CHUNK + 3`) bytes, charges all 259 bytes (`pending == 3`), and
        // finishes a 4-byte trailing slice with `pending == 7` without polling
        // a second time.
        let boundary_259 = format!("{}\u{1F600}tail", "a".repeat(WorkCounter::CHUNK - 1));
        let mut boundary_work = WorkCounter::new();
        let mut out = String::new();
        boundary_work
            .push_str(&mut out, &boundary_259, &never)
            .unwrap();
        assert_eq!(out, boundary_259);
        assert_eq!(boundary_work.pending(), 7);
    }
}
