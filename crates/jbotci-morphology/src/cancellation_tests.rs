//! The long brivla candidate, stopped by the shared flag.
//!
//! 700 copies of `zbasu` closed by `y` are 3,501 letters. Each letter is
//! one word end. The cmevla scan visits one end after each cancellation
//! poll. A missing poll visits every end. 3,501 ends exceed the visit
//! budget, so the budget fails.

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_interrupt::{CancellationToken, assert_exit_check};

use super::{
    MorphologyError, MorphologyOptions,
    segment_words_with_modifiers_recovered_with_options_and_source_id,
};

/// Copies of `zbasu` before the closing `y`.
const SLOW_ZBASU_COPIES: usize = 700;

/// Clear loads the trip allows before the next load reports cancellation.
const SLOW_LOOP_TRIP: usize = 1_000;

/// The budget leaves room for changes to the poll count before the scan.
/// The scan without its poll visits all 3,501 ends.
const SLOW_LOOP_VISIT_BUDGET: usize = 2 * SLOW_LOOP_TRIP;

#[test]
#[requires(true)]
#[ensures(true)]
fn cancellation_stops_a_long_brivla_and_is_not_an_invalid_word() {
    let input = format!("{}y", "zbasu".repeat(SLOW_ZBASU_COPIES));
    let token = CancellationToken::trip_after_checks(SLOW_LOOP_TRIP);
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

/// Copies of `zbasu` for the stage-trigger tests, sized so an uncancelled
/// control finishes and fails on the stage assertion without timing out.
const STAGE_ZBASU_COPIES: usize = 64;

#[test]
#[requires(true)]
#[ensures(true)]
fn a_stage_trigger_stops_a_long_brivla() {
    let input = format!("{}y", "zbasu".repeat(STAGE_ZBASU_COPIES));
    let stage = jbotci_interrupt::CancellationStage::new("morphology.segment");
    for after_first_clear in [false, true] {
        let source = jbotci_interrupt::CancellationSource::new();
        let token = source.token();
        let options = MorphologyOptions::default().with_cancellation(&token);
        let observer = jbotci_interrupt::StageObserver::begin();
        if after_first_clear {
            observer.arm_after_first_clear(&source, stage);
        } else {
            observer.arm_at_first_work(&source, stage);
        }
        let segmentation =
            super::segment_words_with_modifiers_with_options_and_source_id(&input, &options, None);
        assert!(observer.trigger_fired(), "the segment trigger must fire");
        assert!(
            observer.work_saw(stage, &token),
            "segment work must see the root flag"
        );
        assert!(
            segmentation.is_err_and(|error| error.is_interrupted()),
            "the stage trip must be an interrupt, not an invalid word"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_stage_trigger_stops_recovered_and_display_segmentation() {
    let recovered_input = format!("qqq {}y", "zbasu".repeat(STAGE_ZBASU_COPIES));
    let clear_recovered = segment_words_with_modifiers_recovered_with_options_and_source_id(
        &recovered_input,
        &MorphologyOptions::default(),
        None,
    );
    assert!(
        !clear_recovered.was_interrupted() && !clear_recovered.errors.is_empty(),
        "an early invalid word forces the recovered segmentation walk"
    );
    let recover_stage = jbotci_interrupt::CancellationStage::new("morphology.recover");
    for after_first_clear in [false, true] {
        let source = jbotci_interrupt::CancellationSource::new();
        let token = source.token();
        let options = MorphologyOptions::default().with_cancellation(&token);
        let observer = jbotci_interrupt::StageObserver::begin();
        if after_first_clear {
            observer.arm_after_first_clear(&source, recover_stage);
        } else {
            observer.arm_at_first_work(&source, recover_stage);
        }
        let segmentation = segment_words_with_modifiers_recovered_with_options_and_source_id(
            &recovered_input,
            &options,
            None,
        );
        assert!(observer.trigger_fired(), "the recover trigger must fire");
        assert!(
            observer.work_saw(recover_stage, &token),
            "recover work must see the root flag"
        );
        assert!(
            segmentation.was_interrupted()
                && segmentation.words.is_empty()
                && segmentation
                    .errors
                    .iter()
                    .all(MorphologyError::is_interrupted),
            "the recovered stage trip must be an interrupt without partial words"
        );
    }

    let display_input = format!("{}y", "zbasu".repeat(STAGE_ZBASU_COPIES));
    let display_stage = jbotci_interrupt::CancellationStage::new("morphology.display");
    for after_first_clear in [false, true] {
        let source = jbotci_interrupt::CancellationSource::new();
        let token = source.token();
        let options = MorphologyOptions::default().with_cancellation(&token);
        let observer = jbotci_interrupt::StageObserver::begin();
        if after_first_clear {
            observer.arm_after_first_clear(&source, display_stage);
        } else {
            observer.arm_at_first_work(&source, display_stage);
        }
        let display = super::segment_words_for_display_with_options_and_source_id(
            &display_input,
            &options,
            None,
        );
        assert!(observer.trigger_fired(), "the display trigger must fire");
        assert!(
            observer.work_saw(display_stage, &token),
            "display work must see the root flag"
        );
        assert!(
            display.is_err_and(|error| error.is_interrupted()),
            "the display stage trip must be an interrupt, not an invalid word"
        );
    }
}
