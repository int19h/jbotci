//! Selection tests use real reports and compare their complete contents.

use super::*;
use jbotci_morphology::segment_words_with_modifiers;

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

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_strict_success_keeps_the_strict_report() {
    let source = "mi klama";
    let words = segment_words_with_modifiers(source).expect("words");
    let tokens = syntax_tokens(&words);
    let options = traced_options();
    let strict =
        generated::generated_model::parse_entry_attempt(SyntaxParseEntry::Text, &tokens, &options);
    assert!(strict.result.is_ok());
    let recovered = parse_generated_model_syntax_tree_with_recovery_attempt(
        SyntaxParseEntry::Text,
        &words,
        Some(source),
        &options,
    );
    assert!(matches!(
        recovered.result.as_data(),
        data!(SyntaxRecoveryParse::Valid { .. })
    ));
    assert!(strict.trace.is_some());
    assert_eq!(recovered.trace, strict.trace);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_degraded_tree_keeps_the_tracked_retry_without_trials() {
    let source = "gleki ku klama zei klama";
    let words = segment_words_with_modifiers(source).expect("words");
    let tokens = syntax_tokens(&words);
    let mut options = traced_options();
    options.recovery_error_policy = options.recovery_error_policy.with_global_hard_cap(1);
    let tracked = generated::generated_model::parse_entry_detailed_tracked_attempt(
        SyntaxParseEntry::Text,
        &tokens,
        &options,
    );
    assert!(tracked.result.is_err());
    let recovered = parse_generated_model_syntax_tree_with_recovery_attempt(
        SyntaxParseEntry::Text,
        &words,
        Some(source),
        &options,
    );
    assert!(matches!(
        recovered.result.as_data(),
        data!(SyntaxRecoveryParse::Recovered { .. })
    ));
    assert!(tracked.trace.is_some());
    assert_eq!(recovered.trace, tracked.trace);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_recovery_success_returns_one_successful_attempt() {
    // Existing regression inputs cover ordinary recovery, later fallback,
    // saved natural-stop success, and progress before another error.
    for source in [
        "gleki ku klama zei klama",
        "mi ku .i mi broda ke'e be be'o",
        "lo mi cu",
        "mi viska lo .i mi klama le",
    ] {
        let words = segment_words_with_modifiers(source).expect("words");
        let tokens = syntax_tokens(&words);
        let options = traced_options();
        let strict = generated::generated_model::parse_entry_attempt(
            SyntaxParseEntry::Text,
            &tokens,
            &options,
        );
        assert!(strict.result.is_err());
        let recovered = parse_generated_model_syntax_tree_with_recovery_attempt(
            SyntaxParseEntry::Text,
            &words,
            Some(source),
            &options,
        );
        assert!(matches!(
            recovered.result.as_data(),
            data!(SyntaxRecoveryParse::Recovered { .. })
        ));
        let trace = recovered.trace.expect("selected trial report");
        assert!(!trace.truncated);
        assert_ne!(Some(&trace), strict.trace.as_ref());
        let roots = trace
            .events
            .iter()
            .filter(|event| event.depth == 0)
            .collect::<Vec<_>>();
        assert_eq!(
            roots.len(),
            2,
            "one root entry and one root exit, without merged attempts"
        );
        assert_eq!(roots[0].kind, TraceEventKind::ConstructEnter);
        assert_eq!(roots[1].kind, TraceEventKind::ConstructSuccess);
        assert_eq!(roots[1].label, "text");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_interrupted_strict_parse_keeps_its_report() {
    let source = "mi klama";
    let words = segment_words_with_modifiers(source).expect("words");
    let tokens = syntax_tokens(&words);
    let cancellation = jbotci_interrupt::CancellationSource::new();
    let options = traced_options().with_cancellation(&cancellation.token());
    cancellation.cancel();
    let strict =
        generated::generated_model::parse_entry_attempt(SyntaxParseEntry::Text, &tokens, &options);
    let recovered = parse_generated_model_syntax_tree_with_recovery_attempt(
        SyntaxParseEntry::Text,
        &words,
        Some(source),
        &options,
    );
    assert!(matches!(
        recovered.result.as_data(),
        data!(SyntaxRecoveryParse::Interrupted)
    ));
    assert!(strict.trace.is_some());
    assert_eq!(recovered.trace, strict.trace);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_selection_interrupted_recovery_keeps_the_retained_report() {
    let source = "gleki ku klama zei klama";
    let words = segment_words_with_modifiers(source).expect("words");
    let tokens = syntax_tokens(&words);
    let options = traced_options();
    let tracked = generated::generated_model::parse_entry_detailed_tracked_attempt(
        SyntaxParseEntry::Text,
        &tokens,
        &options,
    )
    .into_data();
    let Err(failure) = tracked.result else {
        panic!("expected strict failure");
    };
    let retained = tracked.trace.expect("tracked report");
    assert!(!retained.events.is_empty());
    let cancellation = jbotci_interrupt::CancellationSource::new();
    let options = options.with_cancellation(&cancellation.token());
    cancellation.cancel();
    let outcome = recover_after_strict_failure(
        SyntaxParseEntry::Text,
        tokens,
        Some(source),
        &options,
        failure,
        Some(retained.clone()),
        None,
        None,
    );
    let data!(RecoveryParseOutcome::Interrupted { trace }) = outcome.into_data() else {
        panic!("recovery must stop before another trial");
    };
    assert_eq!(trace, Some(retained));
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
        Some(source),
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
