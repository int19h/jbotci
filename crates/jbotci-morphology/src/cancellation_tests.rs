//! The long brivla candidate the server measured, stopped by the shared flag.
//!
//! A few hundred copies of `zbasu` closed by `y` are one token. On a release
//! build that token keeps the memoized recognizers and the word-start search
//! busy for seconds. The flag is set only after that search has started, so
//! the test fails when those loops no longer load it.

use std::thread;
use std::time::{Duration, Instant};

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_interrupt::{CancellationSource, assert_exit_check};

use super::{
    MorphologyError, MorphologyOptions,
    segment_words_with_modifiers_recovered_with_options_and_source_id,
};

/// Large enough that an uninterrupted release run takes seconds, small enough
/// that a missing check fails this test in a few seconds rather than minutes.
const ZBASU_COPIES: usize = 220;
const CANCEL_AFTER: Duration = Duration::from_millis(200);
const MUST_STOP_WITHIN: Duration = Duration::from_secs(3);

#[test]
#[requires(true)]
#[ensures(true)]
fn cancellation_stops_a_long_brivla_and_is_not_an_invalid_word() {
    let input = format!("{}y", "zbasu".repeat(ZBASU_COPIES));
    let source = CancellationSource::new();
    let token = source.token();
    let canceller = thread::spawn(move || {
        thread::sleep(CANCEL_AFTER);
        source.cancel();
    });
    let started = Instant::now();
    let options = MorphologyOptions::default().with_cancellation(&token);
    let segmentation =
        segment_words_with_modifiers_recovered_with_options_and_source_id(&input, &options, None);
    let elapsed = started.elapsed();
    canceller.join().expect("canceller");
    assert!(
        elapsed < MUST_STOP_WITHIN,
        "morphology kept running for {elapsed:?} after the flag was set; elapsed includes the {CANCEL_AFTER:?} delay"
    );
    assert!(
        segmentation.was_interrupted(),
        "a stopped segmentation must not look like a finished invalid word"
    );
    assert!(
        segmentation.words.is_empty(),
        "a stopped segmentation must not keep a partial word list"
    );
    assert!(
        segmentation
            .errors
            .iter()
            .all(MorphologyError::is_interrupted)
    );
}

/// Copies of `zbasu` before the closing `y` in the mid-loop test.
///
/// 700 copies plus `y` are 3,501 letters. Each letter is one word end.
/// The cmevla scan visits one end after each cancellation poll. A missing
/// poll visits every end. 3,501 ends exceed `SLOW_LOOP_TRIP`, so the
/// visit budget fails.
const SLOW_ZBASU_COPIES: usize = 700;
const SLOW_LOOP_TRIP: usize = 1_000;

#[test]
#[requires(true)]
#[ensures(true)]
fn a_late_trip_stops_strict_segmentation_after_the_last_word() {
    assert_exit_check(
        |token| {
            let options = MorphologyOptions::default().with_cancellation(token);
            super::segment_words_with_modifiers_with_options_and_source_id(
                "mi klama", &options, None,
            )
        },
        MorphologyError::is_interrupted,
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_late_trip_stops_display_segmentation_after_the_last_word() {
    assert_exit_check(
        |token| {
            let options = MorphologyOptions::default().with_cancellation(token);
            super::segment_words_for_display_with_options_and_source_id("mi klama", &options, None)
        },
        MorphologyError::is_interrupted,
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_late_trip_stops_one_lexical_word_after_recognition() {
    assert_exit_check(
        |token| {
            let options = MorphologyOptions::default().with_cancellation(token);
            super::lex_single_word_shape("klama", &options)
        },
        MorphologyError::is_interrupted,
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_mid_loop_trip_stops_a_long_brivla() {
    let input = format!("{}y", "zbasu".repeat(SLOW_ZBASU_COPIES));
    let token = jbotci_interrupt::CancellationToken::trip_after_checks(SLOW_LOOP_TRIP);
    let options = MorphologyOptions::default().with_cancellation(&token);
    let (segmentation, visits) = super::with_cmevla_boundary_budget(SLOW_LOOP_TRIP, || {
        super::segment_words_with_modifiers_with_options_and_source_id(&input, &options, None)
    });
    assert!(visits > 0, "the query must reach the boundary scan");
    assert!(
        segmentation.is_err_and(|error| error.is_interrupted()),
        "the early trip must be an interrupt, not an invalid word"
    );
}
