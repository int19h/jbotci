//! The long brivla candidate, stopped by the shared flag.
//!
//! 700 copies of `zbasu` closed by `y` are 3,501 letters, and each letter is
//! one word end. The cmevla scan visits only the end of the run (claims A0
//! and A1 of #1253), so a scan of every end would exceed the visit budget.
//! Each test first counts the polls of a run that is not stopped. Then it
//! trips the flag at half of that count, inside the word search, and checks
//! that the result is an interrupt and not an invalid word.

use std::sync::atomic::Ordering;

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_interrupt::{CancellationToken, assert_exit_check};

use super::{
    MorphologyError, MorphologyOptions,
    segment_words_with_modifiers_recovered_with_options_and_source_id,
};

/// Copies of `zbasu` before the closing `y`.
const SLOW_ZBASU_COPIES: usize = 700;

/// The cmevla scan visits one end for each word start that it reads, and
/// this input has few word starts. A scan of every end visits 3,501 ends.
const SLOW_LOOP_VISIT_BUDGET: usize = 8;

/// The input of the long brivla tests.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn slow_brivla_input() -> String {
    format!("{}y", "zbasu".repeat(SLOW_ZBASU_COPIES))
}

/// Half of the polls of `run` when nothing stops it, so that a trip at this
/// count lands inside the search.
#[requires(true)]
#[ensures(ret > 0)]
fn half_of_the_polls(run: impl FnOnce(&MorphologyOptions)) -> usize {
    let (token, seen) = CancellationToken::counting();
    run(&MorphologyOptions::default().with_cancellation(&token));
    let polls = seen.load(Ordering::Relaxed);
    assert!(polls > 1, "the search must poll the flag");
    polls / 2
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cancellation_stops_a_long_brivla_and_is_not_an_invalid_word() {
    let input = slow_brivla_input();
    let trip = half_of_the_polls(|options| {
        segment_words_with_modifiers_recovered_with_options_and_source_id(&input, options, None);
    });
    let token = CancellationToken::trip_after_checks(trip);
    let options = MorphologyOptions::default().with_cancellation(&token);
    let (segmentation, visits) = super::with_cmevla_boundary_budget(SLOW_LOOP_VISIT_BUDGET, || {
        segment_words_with_modifiers_recovered_with_options_and_source_id(&input, &options, None)
    });
    assert!(visits > 0, "the query must reach the boundary scan");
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
    let input = slow_brivla_input();
    let trip = half_of_the_polls(|options| {
        let _ =
            super::segment_words_with_modifiers_with_options_and_source_id(&input, options, None);
    });
    let token = CancellationToken::trip_after_checks(trip);
    let options = MorphologyOptions::default().with_cancellation(&token);
    let (segmentation, visits) = super::with_cmevla_boundary_budget(SLOW_LOOP_VISIT_BUDGET, || {
        super::segment_words_with_modifiers_with_options_and_source_id(&input, &options, None)
    });
    assert!(visits > 0, "the query must reach the boundary scan");
    assert!(
        segmentation.is_err_and(|error| error.is_interrupted()),
        "the early trip must be an interrupt, not an invalid word"
    );
}
