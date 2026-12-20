//! Selection tests use real reports and compare their complete contents.

use super::*;
use jbotci_morphology::segment_words_with_modifiers;
use std::sync::atomic::Ordering;

#[requires(true)]
#[ensures(ret.trace.includes(TracePhase::Syntax))]
fn traced_options() -> ParseOptions {
    ParseOptions::default().with_trace_options(crate::TraceOptions::enabled(
        TraceLevel::Top,
        None,
        TracePhase::Syntax,
        100_000,
    ))
}

#[invariant(tracked_trace.phase == TracePhase::Syntax)]
struct RecoveryTraceFixture<'a> {
    source: IndexedSource<'a>,
    tokens: Vec<Token>,
    options: ParseOptions,
    failure: generated::generated_model::GeneratedParseFailure,
    tracked_trace: TraceReport,
}

impl<'a> RecoveryTraceFixture<'a> {
    #[requires(cap > 0)]
    #[ensures(std::ptr::eq(ret.source.text(), source))]
    fn new(source: &'a str, cap: usize) -> Self {
        let words = segment_words_with_modifiers(source).expect("words");
        let tokens = syntax_tokens(&words);
        let options = traced_options().with_max_recovery_errors(cap);
        let tracked = generated::generated_model::parse_entry_detailed_tracked_attempt(
            SyntaxParseEntry::Text,
            &tokens,
            &options,
        )
        .into_data();
        let Err(failure) = tracked.result else {
            panic!("expected strict failure in {source:?}");
        };
        new!(RecoveryTraceFixture {
            source: IndexedSource::borrowed(source),
            tokens,
            options,
            failure,
            tracked_trace: tracked.trace.expect("tracked strict report"),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn candidates(
        &self,
        failure: &generated::generated_model::GeneratedParseFailure,
        error_index: usize,
    ) -> Vec<RecoveryDirective> {
        select_recovery_directives(
            &self.tokens,
            &RecoveryTokenScan::new(&self.tokens),
            failure,
            &self.options,
            error_index,
        )
    }

    #[requires(!directives.is_empty())]
    #[ensures(true)]
    fn trial(
        &self,
        directives: &[RecoveryDirective],
        failure: &generated::generated_model::GeneratedParseFailure,
        options: &ParseOptions,
    ) -> RecoveryTrialClassification {
        let parser_tokens = tokens::spanned_tokens(&self.tokens);
        let mut session =
            generated::generated_model::GeneratedRecoveryParseSession::new_with_continuation_time_limit(
                SyntaxParseEntry::Text, None,
            );
        // With tracing on, a trial cannot use memo entries from earlier trials.
        // Replay only the specified skips in a fresh session to get its report.
        let directive = directives.last().expect("at least one skip");
        run_recovery_trial(
            &self.tokens,
            &parser_tokens,
            Some(&self.source),
            options,
            directives,
            directive,
            &mut session,
            directives.len(),
            options.recovery_error_policy.global_hard_cap().get(),
            failure.reported_location,
            true,
        )
    }

    #[requires(!directives.is_empty())]
    #[ensures(ret.1 > 0)]
    fn counted_trial(
        &self,
        directives: &[RecoveryDirective],
        failure: &generated::generated_model::GeneratedParseFailure,
    ) -> (RecoveryTrialClassification, usize) {
        let (token, seen) = crate::CancellationToken::counting();
        let result = self.trial(
            directives,
            failure,
            &self.options.clone().with_cancellation(&token),
        );
        // The token constructor performs the first clear load.
        (result, seen.load(Ordering::Relaxed) - 1)
    }

    #[requires(!directives.is_empty())]
    #[ensures(true)]
    fn assert_interruption_inside_trial(
        &self,
        directives: &[RecoveryDirective],
        failure: &generated::generated_model::GeneratedParseFailure,
        preceding_checks: usize,
        retained: &TraceReport,
    ) {
        let (_, trial_checks) = self.counted_trial(directives, failure);
        assert!(trial_checks > 2);
        // Stop partway through the parser call, before the driver's post-trial
        // stop check. Include the clear load in each trip token constructor.
        let checks_inside_trial = trial_checks / 2 + 1;
        let trial_token = crate::CancellationToken::trip_after_checks(checks_inside_trial);
        let RecoveryTrialClassification::Rejected { trace } = self.trial(
            directives,
            failure,
            &self.options.clone().with_cancellation(&trial_token),
        ) else {
            panic!("the interrupted trial must not succeed or make progress");
        };
        assert!(trial_token.is_cancelled());
        let partial = trace.expect("interrupted trial report");
        assert!(!partial.events.is_empty());
        assert!(
            &partial != retained,
            "the partial report must be distinguishable"
        );

        let driver_token =
            crate::CancellationToken::trip_after_checks(preceding_checks + checks_inside_trial);
        let data!(RecoveryParseOutcome::Interrupted { trace }) = self
            .recover(&self.options.clone().with_cancellation(&driver_token))
            .into_data()
        else {
            panic!("the driver must return an interruption");
        };
        assert!(
            trace.as_ref() == Some(retained),
            "interruption returned a different report for {:?}",
            self.source.text(),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn recover(&self, options: &ParseOptions) -> RecoveryParseOutcome {
        recover_after_strict_failure(
            SyntaxParseEntry::Text,
            self.tokens.clone(),
            Some(&self.source),
            options,
            self.failure.clone(),
            Some(self.tracked_trace.clone()),
            None,
            None,
        )
    }

    #[requires(true)]
    #[ensures(!ret.errors.is_empty())]
    fn assert_report(&self, expected: &TraceReport) -> RecoveredSyntaxParse {
        let data!(RecoveryParseOutcome::Recovered { parse, trace, .. }) =
            self.recover(&self.options).into_data()
        else {
            panic!("expected a recovered result from {:?}", self.source.text());
        };
        assert!(
            trace.as_ref() == Some(expected),
            "recovery returned a different report for {:?}",
            self.source.text(),
        );
        parse
    }

    #[requires(error_count > 0)]
    #[ensures(true)]
    fn assert_degraded_report(&self, expected: &TraceReport, error_count: usize) {
        let parse = self.assert_report(expected);
        assert_eq!(parse.errors.len(), error_count);
        assert_eq!(
            parse.parse_tree.as_ref(),
            &degraded_recovered_text(&self.tokens, Some(&self.source), &parse.errors),
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_strict_success_keeps_the_strict_report() {
    use generated::generated_model::{parse_entry_attempt, parse_entry_detailed_tracked_attempt};

    let source = "mi klama";
    let words = segment_words_with_modifiers(source).expect("words");
    let tokens = syntax_tokens(&words);
    let options = traced_options();
    let (counting, seen) = crate::CancellationToken::counting();
    let strict = parse_entry_attempt(
        SyntaxParseEntry::Text,
        &tokens,
        &options.clone().with_cancellation(&counting),
    );
    assert!(strict.result.is_ok());

    // The driver sees a clear flag after strict parsing. That read sets
    // the flag, so an erroneous retry starts with cancellation already set.
    let tripped = crate::CancellationToken::trip_after_checks(seen.load(Ordering::Relaxed) + 1);
    let cancelled = jbotci_interrupt::CancellationSource::new();
    cancelled.cancel();
    let retry = parse_entry_detailed_tracked_attempt(
        SyntaxParseEntry::Text,
        &tokens,
        &options.clone().with_cancellation(&cancelled.token()),
    );
    assert!(strict.trace.is_some());
    assert!(retry.trace.is_some());
    assert_ne!(strict.trace, retry.trace);

    let recovered = parse_generated_model_syntax_tree_with_recovery_attempt(
        SyntaxParseEntry::Text,
        &words,
        Some(&IndexedSource::borrowed(source)),
        &options.with_cancellation(&tripped),
    );
    assert_eq!(recovered.trace, strict.trace);
    assert!(matches!(
        recovered.result.as_data(),
        data!(SyntaxRecoveryParse::Valid { .. })
    ));
    assert!(tripped.is_cancelled());
}

/// Checks the degraded tree and report when the error limit prevents trials.
/// The completed strict parse and tracked retry give equal reports on this input.
#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_degraded_tree_reports_failure_without_trials() {
    let source = "gleki ku klama zei klama";
    let words = segment_words_with_modifiers(source).expect("words");
    let tokens = syntax_tokens(&words);
    let options = traced_options()
        .with_trace_options(crate::TraceOptions::enabled(
            TraceLevel::Primitives,
            None,
            TracePhase::Syntax,
            100_000,
        ))
        .with_max_recovery_errors(1);
    let tracked = generated::generated_model::parse_entry_detailed_tracked_attempt(
        SyntaxParseEntry::Text,
        &tokens,
        &options,
    )
    .into_data();
    let Err(failure) = tracked.result else {
        panic!("the tracked retry must fail");
    };
    let recovered = parse_generated_model_syntax_tree_with_recovery_attempt(
        SyntaxParseEntry::Text,
        &words,
        Some(&IndexedSource::borrowed(source)),
        &options,
    );
    let data!(SyntaxRecoveryParse::Recovered { parse }) = recovered.result.as_data() else {
        panic!("the driver must return a degraded tree");
    };
    assert_eq!(
        parse.errors.as_slice(),
        std::slice::from_ref(&failure.public_error),
    );
    assert_eq!(
        parse.parse_tree.as_ref(),
        &degraded_recovered_text(
            &tokens,
            Some(&IndexedSource::borrowed(source)),
            &parse.errors
        ),
    );
    assert!(tracked.trace.is_some());
    // The two completed reports match even at the most detailed trace level.
    // This assertion cannot tell which attempt supplied the report.
    assert_eq!(recovered.trace, tracked.trace);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_returns_the_immediate_success_report() {
    let ordinary = RecoveryTraceFixture::new("mi jai ke ko'a ke'e", 128);
    let local = ordinary.candidates(&ordinary.failure, 0);
    let fallback = RecoveryTraceFixture::new("gleki ku klama zei klama", 128);
    assert!(fallback.candidates(&fallback.failure, 0).is_empty());
    let skip_to_end = select_final_recovery_directives(&fallback.tokens, &fallback.failure, 0);

    for (fixture, candidate) in [(&ordinary, &local[0]), (&fallback, &skip_to_end[0])] {
        let RecoveryTrialClassification::AcceptedSuccess { trial, .. } = fixture.trial(
            std::slice::from_ref(candidate),
            &fixture.failure,
            &fixture.options,
        ) else {
            panic!(
                "the first trial must succeed for {:?}",
                fixture.source.text()
            );
        };
        let expected = trial.trace.as_ref().expect("successful trial report");
        assert!(expected != &fixture.tracked_trace);
        fixture.assert_report(expected);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_returns_the_resume_to_end_success_after_other_errors() {
    let fixture = RecoveryTraceFixture::new("mi ku .i mi broda ke'e be be'o", 128);
    let first = fixture.candidates(&fixture.failure, 0).remove(0);
    let RecoveryTrialClassification::AcceptedProgress { trial: first } =
        fixture.trial(&[first], &fixture.failure, &fixture.options)
    else {
        panic!("the first skip must reach a later error");
    };
    let second = fixture.candidates(&first.failure, 1).remove(0);
    let RecoveryTrialClassification::AcceptedProgress { trial: second } = fixture.trial(
        &[first.directives[0].clone(), second],
        &first.failure,
        &fixture.options,
    ) else {
        panic!("the second skip must reach a later error");
    };
    let candidates = select_final_recovery_directives(&fixture.tokens, &second.failure, 2);
    let mut chain = second.directives.clone();
    // At the third error this natural-stop trial can use a prefix that the
    // preceding exact-site trials could not finish.
    chain.push(candidates[10].clone().with_natural_stop_enabled());
    let RecoveryTrialClassification::Rejected { trace: rejected } =
        fixture.trial(&chain, &second.failure, &fixture.options)
    else {
        panic!("expected a rejection before the successful trial");
    };
    *chain.last_mut().expect("last recovery step") =
        candidates[11].clone().with_natural_stop_enabled();
    let RecoveryTrialClassification::AcceptedSuccess {
        trial,
        fired_left_of_declared_failure: true,
    } = fixture.trial(&chain, &second.failure, &fixture.options)
    else {
        panic!("the third skip must complete the parse");
    };
    let expected = trial.trace.as_ref().expect("successful trial report");
    assert!(Some(expected) != second.trace.as_ref());
    assert_ne!(expected, rejected.as_ref().expect("rejected trial report"));
    fixture.assert_report(expected);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_returns_the_saved_success_report() {
    let fixture = RecoveryTraceFixture::new("lo mi cu", 128);
    let candidates = select_final_recovery_directives(&fixture.tokens, &fixture.failure, 0);
    // The parser saves the first success that skips from the reported error.
    // It keeps trying other skips that can start to the left of that location.
    let saved = candidates[10].clone().with_natural_stop_enabled();
    let RecoveryTrialClassification::AcceptedSuccess {
        trial,
        fired_left_of_declared_failure: false,
    } = fixture.trial(&[saved], &fixture.failure, &fixture.options)
    else {
        panic!("expected a success that the parser can save for later");
    };
    let last = candidates[MAX_NATURAL_STOP_DIRECTIVE_TRIALS_PER_ERROR - 1]
        .clone()
        .with_natural_stop_enabled();
    let RecoveryTrialClassification::Rejected { trace } =
        fixture.trial(&[last], &fixture.failure, &fixture.options)
    else {
        panic!("expected a rejection after the saved success");
    };
    let expected = trial.trace.as_ref().expect("saved trial report");
    assert!(
        Some(expected) != trace.as_ref(),
        "the later trial has its own report"
    );
    fixture.assert_report(expected);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_returns_the_last_pass_success_report() {
    let fixture = RecoveryTraceFixture::new("mi ku .i do ku .i mi tavla", 2);
    let first = fixture.candidates(&fixture.failure, 0).remove(0);
    let RecoveryTrialClassification::AcceptedProgress { trial: progress } =
        fixture.trial(&[first], &fixture.failure, &fixture.options)
    else {
        panic!("the first skip must reach the second error");
    };
    let restart = select_final_recovery_directives(&fixture.tokens, &progress.failure, 1).remove(0);
    let chain = [progress.directives[0].clone(), restart];
    let RecoveryTrialClassification::AcceptedSuccess { trial, .. } =
        fixture.trial(&chain, &progress.failure, &fixture.options)
    else {
        panic!("the first trial in the last pass must complete the parse");
    };
    assert_eq!(trial.directives, chain);
    let expected = trial.trace.as_ref().expect("last-pass trial report");
    assert!(Some(expected) != progress.trace.as_ref());
    fixture.assert_report(expected);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_discards_a_saved_success_when_interrupted() {
    let fixture = RecoveryTraceFixture::new("lo mi cu", 128);
    let ordinary = fixture.candidates(&fixture.failure, 0);
    assert_eq!(ordinary.len(), 4);
    let fallback = select_final_recovery_directives(&fixture.tokens, &fixture.failure, 0);

    // Each of these attempts finishes and is rejected before the first
    // complete parse is saved. Count its parser loads and both driver checks.
    let rejected = ordinary
        .iter()
        .cloned()
        .chain(
            ordinary
                .iter()
                .cloned()
                .map(RecoveryDirective::with_natural_stop_enabled),
        )
        .chain(
            fallback
                .iter()
                .take(LEGACY_RECOVERY_DIRECTIVE_TRIALS_PER_ERROR)
                .cloned(),
        )
        .chain(
            fallback[..10]
                .iter()
                .cloned()
                .map(RecoveryDirective::with_natural_stop_enabled),
        );
    let mut retained = None;
    let mut preceding_checks = 2;
    for candidate in rejected {
        let (result, checks) = fixture.counted_trial(&[candidate], &fixture.failure);
        let RecoveryTrialClassification::Rejected { trace } = result else {
            panic!("only rejected trials run before the saved success");
        };
        retained = trace;
        preceding_checks += checks + 2;
    }
    let retained = retained.expect("last rejected trial report");

    let saved = fallback[10].clone().with_natural_stop_enabled();
    let (result, checks) = fixture.counted_trial(&[saved], &fixture.failure);
    let RecoveryTrialClassification::AcceptedSuccess {
        trial,
        fired_left_of_declared_failure: false,
    } = result
    else {
        panic!("the parser must save this success and keep searching");
    };
    assert!(trial.trace.as_ref() != Some(&retained));

    let interrupted = fallback[11].clone().with_natural_stop_enabled();
    fixture.assert_interruption_inside_trial(
        &[interrupted],
        &fixture.failure,
        preceding_checks + checks + 2,
        &retained,
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_degraded_tree_keeps_the_rejected_resume_to_end_report() {
    let fixture = RecoveryTraceFixture::new("mi be", 128);
    let fallback = select_final_recovery_directives(&fixture.tokens, &fixture.failure, 0);
    let last_index = fallback
        .len()
        .min(MAX_NATURAL_STOP_DIRECTIVE_TRIALS_PER_ERROR)
        - 1;
    let candidate = fallback[last_index].clone().with_natural_stop_enabled();
    let RecoveryTrialClassification::Rejected { trace } =
        fixture.trial(&[candidate], &fixture.failure, &fixture.options)
    else {
        panic!("the last skip-to-end trial must fail");
    };
    let expected = trace.expect("rejected trial report");

    // Use a one-event limit to distinguish the tracked report from the
    // rejected trial. Both attempts can record the same parser events.
    assert!(expected.events.len() > 1);
    let limited = fixture
        .options
        .clone()
        .with_trace_options(crate::TraceOptions::enabled(
            TraceLevel::Top,
            None,
            TracePhase::Syntax,
            1,
        ));
    let tracked = generated::generated_model::parse_entry_detailed_tracked_attempt(
        SyntaxParseEntry::Text,
        &fixture.tokens,
        &limited,
    );
    assert!(tracked.result.is_err());
    let retained = tracked.trace.as_ref().expect("tracked strict report");
    assert!(retained.truncated);
    assert!(retained != &expected);
    fixture
        .with_data(data! { tracked_trace: retained.clone() })
        .assert_degraded_report(&expected, 1);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_keeps_progress_after_the_last_pass_fails() {
    let fixture = RecoveryTraceFixture::new("mi ku .i mi be", 2);
    let first = fixture.candidates(&fixture.failure, 0).remove(0);
    let RecoveryTrialClassification::AcceptedProgress { trial: progress } =
        fixture.trial(&[first], &fixture.failure, &fixture.options)
    else {
        panic!("the first skip must reach the second error");
    };
    // This case distinguishes the progress report from the tracked report.
    // The next test distinguishes the report of a rejected last-pass trial.
    let retained = progress.trace.as_ref().expect("committed progress report");
    assert!(retained != &fixture.tracked_trace);
    let candidates = select_final_recovery_directives(&fixture.tokens, &progress.failure, 1);
    assert!(!candidates.is_empty());
    for candidate in candidates {
        assert!(matches!(
            fixture.trial(
                &[progress.directives[0].clone(), candidate],
                &progress.failure,
                &fixture.options
            ),
            RecoveryTrialClassification::Rejected { .. }
        ));
    }
    fixture.assert_degraded_report(retained, 2);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_discards_a_rejected_last_pass_report() {
    let fixture = RecoveryTraceFixture::new("mi ku .i mi poi mi be ku'o", 2);
    let first = fixture.candidates(&fixture.failure, 0).remove(0);
    let (result, progress_checks) = fixture.counted_trial(&[first], &fixture.failure);
    let RecoveryTrialClassification::AcceptedProgress { trial: progress } = result else {
        panic!("the first skip must reach the second error");
    };
    let retained = progress.trace.as_ref().expect("committed progress report");

    let candidates = select_final_recovery_directives(&fixture.tokens, &progress.failure, 1);
    let mut chain = progress.directives.clone();
    chain.push(candidates[0].clone());
    let (result, rejected_checks) = fixture.counted_trial(&chain, &progress.failure);
    let RecoveryTrialClassification::Rejected { trace } = result else {
        panic!("the first trial in the last pass must fail");
    };
    let rejected = trace.expect("rejected last-pass report");
    assert!(&rejected != retained);

    // Stop in the next trial before it can hide a report from the first.
    // Count the start of recovery, both checks around each finished trial,
    // and the check before the interrupted trial.
    *chain.last_mut().expect("last-pass skip") = candidates[1].clone();
    fixture.assert_interruption_inside_trial(
        &chain,
        &progress.failure,
        progress_checks + rejected_checks + 6,
        retained,
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_discards_progress_when_its_completion_replay_stops() {
    let source = "mi ku .i do";
    let words = segment_words_with_modifiers(source).expect("words");
    // The sentinel marks the point where the completion query asks which
    // words can follow. The parser stops at that point to collect answers.
    let (tokens, cut) = prepare_continuation_tokens(&words);
    let options = traced_options();
    let tracked =
        generated::generated_model::parse_text_detailed_tracked_attempt_for_expected_continuations(
            &tokens, &options, cut, None,
        )
        .into_data();
    let Err(failure) = tracked.result else {
        panic!("the tracked parse must fail");
    };
    let fixture = new!(RecoveryTraceFixture {
        source: IndexedSource::borrowed(source),
        tokens,
        options,
        failure,
        tracked_trace: tracked.trace.expect("tracked report"),
    });

    let candidate = fixture.candidates(&fixture.failure, 0).remove(0);
    let (result, checks) = fixture.counted_trial(&[candidate], &fixture.failure);
    let RecoveryTrialClassification::AcceptedProgress { trial } = result else {
        panic!("the first skip must reach the completion point");
    };
    assert_eq!(trial.failure.reported_location, cut.sentinel());
    assert!(trial.trace.as_ref() != Some(&fixture.tracked_trace));

    // Allow one load in the token constructor, one at the start of the
    // error, and one before and after the trial. Replay then sees the flag.
    let token = crate::CancellationToken::trip_after_checks(checks + 4);
    let data!(RecoveryParseOutcome::Interrupted { trace }) = recover_after_strict_failure(
        SyntaxParseEntry::Text,
        fixture.tokens.clone(),
        Some(&fixture.source),
        &fixture.options.clone().with_cancellation(&token),
        fixture.failure.clone(),
        Some(fixture.tracked_trace.clone()),
        Some(cut),
        None,
    )
    .into_data() else {
        panic!("the driver must stop during the replay and before it accepts progress");
    };
    assert!(trace.as_ref() == Some(&fixture.tracked_trace));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_discards_an_interrupted_per_error_trial() {
    let fixture = RecoveryTraceFixture::new("mi jai ke ko'a ke'e", 128);
    let candidate = fixture.candidates(&fixture.failure, 0).remove(0);
    // The driver checks once at the start of the error and once before the trial.
    fixture.assert_interruption_inside_trial(
        &[candidate],
        &fixture.failure,
        2,
        &fixture.tracked_trace,
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_discards_an_interrupted_last_pass_trial() {
    let fixture = RecoveryTraceFixture::new("mi ku .i do ku .i mi tavla", 2);
    let candidate = fixture.candidates(&fixture.failure, 0).remove(0);
    let (result, checks) = fixture.counted_trial(&[candidate], &fixture.failure);
    let RecoveryTrialClassification::AcceptedProgress { trial: progress } = result else {
        panic!("the first skip must reach the second error");
    };
    let last = select_final_recovery_directives(&fixture.tokens, &progress.failure, 1).remove(0);
    let retained = progress.trace.as_ref().expect("committed progress report");
    assert!(retained != &fixture.tracked_trace);
    // Count the start of the error, both sides of the progress trial, and
    // the check before the last-pass trial.
    fixture.assert_interruption_inside_trial(
        &[progress.directives[0].clone(), last],
        &progress.failure,
        checks + 4,
        retained,
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_interrupted_strict_parse_keeps_its_report() {
    use generated::generated_model::{parse_entry_attempt, parse_entry_detailed_tracked_attempt};

    let source = "mi klama";
    let words = segment_words_with_modifiers(source).expect("words");
    let tokens = syntax_tokens(&words);
    let (counting, seen) = crate::CancellationToken::counting();
    let complete = parse_entry_attempt(
        SyntaxParseEntry::Text,
        &tokens,
        &traced_options().with_cancellation(&counting),
    );
    assert!(complete.result.is_ok());
    let checks = seen.load(Ordering::Relaxed) / 2;
    assert!(checks > 1);

    // The strict attempt records part of the parse before it stops.
    // An erroneous retry starts with the flag already set.
    let tripped = crate::CancellationToken::trip_after_checks(checks);
    let options = traced_options().with_cancellation(&tripped);
    let strict = parse_entry_attempt(SyntaxParseEntry::Text, &tokens, &options);
    assert!(strict.result.is_err());
    assert!(tripped.is_cancelled());
    let retry = parse_entry_detailed_tracked_attempt(SyntaxParseEntry::Text, &tokens, &options);
    assert!(strict.trace.is_some());
    assert!(retry.trace.is_some());
    assert_ne!(strict.trace, retry.trace);

    let tripped = crate::CancellationToken::trip_after_checks(checks);
    let recovered = parse_generated_model_syntax_tree_with_recovery_attempt(
        SyntaxParseEntry::Text,
        &words,
        Some(&IndexedSource::borrowed(source)),
        &traced_options().with_cancellation(&tripped),
    );
    assert!(matches!(
        recovered.result.as_data(),
        data!(SyntaxRecoveryParse::Interrupted)
    ));
    assert_eq!(recovered.trace, strict.trace);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_interrupted_recovery_keeps_the_retained_report() {
    let fixture = RecoveryTraceFixture::new("mi jai ke ko'a ke'e", 128);
    let cancellation = jbotci_interrupt::CancellationSource::new();
    cancellation.cancel();
    let options = fixture
        .options
        .clone()
        .with_cancellation(&cancellation.token());

    let first = fixture.candidates(&fixture.failure, 0).remove(0);
    let RecoveryTrialClassification::Rejected { trace } =
        fixture.trial(&[first], &fixture.failure, &options)
    else {
        panic!("the cancelled trial must fail");
    };
    assert_ne!(
        trace.as_ref().expect("cancelled trial report"),
        &fixture.tracked_trace,
    );
    let data!(RecoveryParseOutcome::Interrupted { trace }) = fixture.recover(&options).into_data()
    else {
        panic!("recovery must stop before another trial");
    };
    assert_eq!(trace.as_ref(), Some(&fixture.tracked_trace));
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_interrupted_tracked_retry_replaces_the_strict_report() {
    let source = "gleki ku klama zei klama";
    let words = segment_words_with_modifiers(source).expect("words");
    let tokens = syntax_tokens(&words);
    let (counting, seen) = crate::CancellationToken::counting();
    let strict = generated::generated_model::parse_entry_attempt(
        SyntaxParseEntry::Text,
        &tokens,
        &traced_options().with_cancellation(&counting),
    );
    assert!(strict.result.is_err());
    let checks = seen.load(std::sync::atomic::Ordering::Relaxed);
    // Both token constructors perform one clear load. Allow the driver's
    // post-strict load too, then stop at the tracked retry's first load.
    let tripped = crate::CancellationToken::trip_after_checks(checks + 1);
    let recovered = parse_generated_model_syntax_tree_with_recovery_attempt(
        SyntaxParseEntry::Text,
        &words,
        Some(&IndexedSource::borrowed(source)),
        &traced_options().with_cancellation(&tripped),
    );
    assert!(matches!(
        recovered.result.as_data(),
        data!(SyntaxRecoveryParse::Interrupted)
    ));
    let cancellation = jbotci_interrupt::CancellationSource::new();
    cancellation.cancel();
    let tracked = generated::generated_model::parse_entry_detailed_tracked_attempt(
        SyntaxParseEntry::Text,
        &tokens,
        &traced_options().with_cancellation(&cancellation.token()),
    );
    assert!(tracked.trace.is_some());
    assert_ne!(
        tracked.trace, strict.trace,
        "the retry report must be distinguishable"
    );
    assert_eq!(recovered.trace, tracked.trace);
}
