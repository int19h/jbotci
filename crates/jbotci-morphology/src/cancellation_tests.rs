//! The long brivla candidate, stopped by the shared flag.
//!
//! 700 copies of `zbasu` closed by `y` are 3,501 letters, and each letter is
//! one word end. The cmevla scan visits only the end of the run (claims A0
//! and A1 of #1253). Each test trips the flag at the first poll after the
//! first boundary visit, with `trip_after_the_first_cmevla_boundary_visit`,
//! and checks that the run visits one boundary and gives an interrupt, not
//! an invalid word.

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_interrupt::assert_exit_check;

use super::{
    MorphologyError, MorphologyOptions,
    segment_words_with_modifiers_recovered_with_options_and_source_id,
    trip_after_the_first_cmevla_boundary_visit,
};

/// Copies of `zbasu` before the closing `y`.
const SLOW_ZBASU_COPIES: usize = 700;

/// The input of the long brivla tests.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn slow_brivla_input() -> String {
    format!("{}y", "zbasu".repeat(SLOW_ZBASU_COPIES))
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cancellation_stops_a_long_brivla_and_is_not_an_invalid_word() {
    let input = slow_brivla_input();
    let token = trip_after_the_first_cmevla_boundary_visit(|token| {
        let options = MorphologyOptions::default().with_cancellation(token);
        segment_words_with_modifiers_recovered_with_options_and_source_id(&input, &options, None);
    });
    let options = MorphologyOptions::default().with_cancellation(&token);
    let (segmentation, visits) = super::with_cmevla_boundary_budget(1, || {
        segment_words_with_modifiers_recovered_with_options_and_source_id(&input, &options, None)
    });
    assert_eq!(
        visits, 1,
        "the trip must land after the first boundary visit"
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
    let token = trip_after_the_first_cmevla_boundary_visit(|token| {
        let options = MorphologyOptions::default().with_cancellation(token);
        let _ =
            super::segment_words_with_modifiers_with_options_and_source_id(&input, &options, None);
    });
    let options = MorphologyOptions::default().with_cancellation(&token);
    let (segmentation, visits) = super::with_cmevla_boundary_budget(1, || {
        super::segment_words_with_modifiers_with_options_and_source_id(&input, &options, None)
    });
    assert_eq!(
        visits, 1,
        "the trip must land after the first boundary visit"
    );
    assert!(
        segmentation.is_err_and(|error| error.is_interrupted()),
        "the early trip must be an interrupt, not an invalid word"
    );
}
