//! Stage-trigger and exit-check cancellation tests across syntax entry points.
//!
//! Morphology of repeated `lo` is ordinary cmavo and finishes quickly. Through
//! the recovery parse root, that word list fails the strict attempt, runs the
//! tracked retry, and enters the error-recovery loop (`syntax.recovery`). Each
//! syntax stage (`syntax.plain-parse`, `syntax.continuations`, `syntax.parse`,
//! `syntax.tracked-parse`, and `syntax.recovery`) must observe the caller's
//! flag both at its first work poll and after its first clear work poll,
//! returning the interrupted outcome instead of a syntax error.

use std::thread;

#[allow(unused_imports)]
use bityzba::{ensures, requires};
use jbotci_interrupt::assert_exit_check;

use super::{
    ContinuationError, ParseOptions, SyntaxError, SyntaxRecoveryParseData, expected_continuations,
    parse_syntax_entry_with_recovery_indexed, parse_syntax_tree_with_options,
};

/// Copies of unspaced `lo` in the stage-trigger test. Small enough that
/// an uncancelled control finishes its recovery trials quickly and fails
/// on the stage assertion instead of timing out.
const SLOW_LO_COPIES: usize = 24;

#[test]
#[requires(true)]
#[ensures(true)]
fn a_late_trip_stops_after_a_successful_parse() {
    let words = jbotci_morphology::segment_words_with_modifiers("mi klama").expect("morphology");
    assert_exit_check(
        |token| {
            parse_syntax_tree_with_options(
                &words,
                &ParseOptions::default().with_cancellation(token),
            )
        },
        |error| matches!(error, SyntaxError::Interrupted),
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
        |error| matches!(error, SyntaxError::Interrupted),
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
            let clear = parse_syntax_entry_with_recovery_indexed(
                crate::SyntaxParseEntry::Text,
                &words,
                &jbotci_source::IndexedSource::borrowed(&text),
                &ParseOptions::default(),
            );
            assert!(
                matches!(
                    clear.result.as_data(),
                    SyntaxRecoveryParseData::Recovered { parse } if !parse.errors.is_empty()
                ),
                "unspaced lo must fail strict parsing and traverse syntax recovery"
            );
            // The observer is thread-local, so the worker installs its own.
            for stage_name in ["syntax.parse", "syntax.tracked-parse", "syntax.recovery"] {
                for after_first_clear in [false, true] {
                    let stage = jbotci_interrupt::CancellationStage::new(stage_name);
                    let source = jbotci_interrupt::CancellationSource::new();
                    let token = source.token();
                    let observer = jbotci_interrupt::StageObserver::begin();
                    if after_first_clear {
                        observer.arm_after_first_clear(&source, stage);
                    } else {
                        observer.arm_at_first_work(&source, stage);
                    }
                    let attempt = parse_syntax_entry_with_recovery_indexed(
                        crate::SyntaxParseEntry::Text,
                        &words,
                        &jbotci_source::IndexedSource::borrowed(&text),
                        &ParseOptions::default().with_cancellation(&token),
                    );
                    let interrupted = matches!(
                        attempt.result.as_data(),
                        SyntaxRecoveryParseData::Interrupted
                    );
                    assert!(observer.trigger_fired(), "{stage_name} trigger must fire");
                    assert!(
                        observer.work_saw(stage, &token),
                        "{stage_name} work must see the root flag"
                    );
                    assert!(
                        interrupted,
                        "{stage_name} trip must be an interrupt, not a recovered or failed tree"
                    );
                }
            }
        })
        .expect("syntax stage-trigger worker");
    worker.join().expect("syntax stage-trigger worker");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn a_stage_trigger_stops_plain_parse_and_continuations() {
    let text = "lo prenu cu broda .i ".repeat(24);
    let words = jbotci_morphology::segment_words_with_modifiers(&text)
        .expect("repeated valid clause segments cleanly");
    let worker = thread::Builder::new()
        .name("syntax-plain-and-continuations-trigger".to_owned())
        .stack_size(64 * 1024 * 1024)
        .spawn(move || {
            let plain_stage = jbotci_interrupt::CancellationStage::new("syntax.plain-parse");
            for after_first_clear in [false, true] {
                let source = jbotci_interrupt::CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, plain_stage);
                } else {
                    observer.arm_at_first_work(&source, plain_stage);
                }
                let result = parse_syntax_tree_with_options(
                    &words,
                    &ParseOptions::default().with_cancellation(&token),
                );
                assert!(
                    observer.trigger_fired(),
                    "syntax.plain-parse trigger must fire"
                );
                assert!(
                    observer.work_saw(plain_stage, &token),
                    "syntax.plain-parse work must see the root flag"
                );
                assert!(
                    matches!(result, Err(SyntaxError::Interrupted)),
                    "syntax.plain-parse must return SyntaxError::Interrupted"
                );
            }

            let cont_stage = jbotci_interrupt::CancellationStage::new("syntax.continuations");
            for after_first_clear in [false, true] {
                let source = jbotci_interrupt::CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, cont_stage);
                } else {
                    observer.arm_at_first_work(&source, cont_stage);
                }
                let result = expected_continuations(
                    &words,
                    &ParseOptions::default().with_cancellation(&token),
                );
                assert!(
                    observer.trigger_fired(),
                    "syntax.continuations trigger must fire"
                );
                assert!(
                    observer.work_saw(cont_stage, &token),
                    "syntax.continuations work must see the root flag"
                );
                assert!(
                    matches!(result, Err(ContinuationError::Interrupted)),
                    "syntax.continuations must return ContinuationError::Interrupted"
                );
            }
        })
        .expect("syntax plain/continuations stage-trigger worker");
    worker
        .join()
        .expect("syntax plain/continuations stage-trigger worker");
}
