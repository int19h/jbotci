//! The unspaced `lo` text, stopped by the one parser check.
//!
//! Morphology of repeated `lo` is ordinary cmavo and finishes quickly. The
//! syntax error handling of that word list is the long walk. The only
//! interruption check in the parser must observe the flag. The outcome is
//! [`SyntaxRecoveryParse::Interrupted`], not a syntax error.

use std::thread;

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_interrupt::assert_exit_check;

use super::{
    ParseOptions, SyntaxRecoveryParseData,
    parse_syntax_tree_with_recovery_with_source_and_options_attempt,
};

/// Copies of unspaced `lo` in the mid-loop test.
///
/// The recovered parse of this text performs more than `SLOW_LOOP_TRIP`
/// continuation checks. The only parser cancellation poll is that check.
/// A missing poll continues past the check budget.
const SLOW_LO_COPIES: usize = 320;
const SLOW_LOOP_TRIP: usize = 1_000;

#[test]
#[requires(true)]
#[ensures(true)]
fn a_late_trip_stops_after_a_successful_parse() {
    let words = jbotci_morphology::segment_words_with_modifiers("mi klama").expect("morphology");
    assert_exit_check(
        |token| {
            super::parse_syntax_tree_with_options(
                &words,
                &ParseOptions::default().with_cancellation(token),
            )
        },
        |error| matches!(error, super::SyntaxError::Interrupted),
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_late_trip_stops_a_recovered_parse_that_has_errors() {
    let bad = "mi klama le ???";
    let words = jbotci_morphology::segment_words_with_modifiers(bad).expect("bad morphology");
    let finished = assert_exit_check(
        |token| {
            super::parse_syntax_tree_recovered_with_source_and_options(
                &words,
                bad,
                &ParseOptions::default().with_cancellation(token),
            )
        },
        |error| matches!(error, super::SyntaxError::Interrupted),
    );
    assert!(
        !finished.errors.is_empty(),
        "this path is the error path, where the second post-parse load runs"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_stage_trigger_stops_unspaced_lo() {
    let text = "lo".repeat(SLOW_LO_COPIES);
    let words = jbotci_morphology::segment_words_with_modifiers(&text)
        .expect("repeated lo is a run of cmavo, not an invalid word");
    let worker = thread::Builder::new()
        .name("syntax-stage-trigger".to_owned())
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            // The observer is thread-local, so the worker installs its own.
            let stage = jbotci_interrupt::CancellationStage::new("syntax.parse");
            let source = jbotci_interrupt::CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            observer.arm_at_first_work(&source, stage);
            let attempt = parse_syntax_tree_with_recovery_with_source_and_options_attempt(
                &words,
                &text,
                &ParseOptions::default().with_cancellation(&token),
            );
            let interrupted = matches!(
                attempt.result.as_data(),
                SyntaxRecoveryParseData::Interrupted
            );
            (
                observer.trigger_fired(),
                observer.work_saw(stage, &token),
                interrupted,
            )
        })
        .expect("syntax stage-trigger worker");
    let (fired, saw, interrupted) = worker.join().expect("syntax stage-trigger worker");
    assert!(fired, "the parse trigger must fire");
    assert!(saw, "parse work must see the root flag");
    assert!(
        interrupted,
        "the stage trip must be an interrupt, not a recovered or failed tree"
    );
}
