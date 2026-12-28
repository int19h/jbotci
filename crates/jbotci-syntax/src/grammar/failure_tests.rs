//! Compare both representations on the same parser, including private warning probes.
//!
//! Prediction is a separate switch from the report switch. Off keeps every rule event.
//! On is the normal parser. Audit records a rejection it does not take.

use std::cell::Cell;

use super::*;
use generated::generated_model::{parse_entry_recognition_attempt, strict_start_atoms};
use generated_runtime::StartAtom;
use jbotci_diagnostics::{TraceLevel, TraceOptions, TracePhase};
use jbotci_dialect::parse_dialect_definition;
use jbotci_morphology::{
    Cmavo, MorphologyOptions, Selmaho, segment_words_with_modifiers,
    segment_words_with_modifiers_with_options_and_source_id,
};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(super) enum PredictionMode {
    Off,
    #[default]
    On,
    Audit,
}

#[invariant(::StoreFailure(_) => true)]
#[invariant(::ReplayFailure(_) => true)]
#[derive(Debug, PartialEq, Eq)]
pub(super) enum Decision {
    Enter,
    InProgress,
    StoreSuccess,
    StoreFailure(MemoSite),
    ReplaySuccess,
    ReplayFailure(MemoSite),
}

#[invariant(instance.start <= *exit)]
#[derive(Debug, PartialEq, Eq)]
struct Event {
    instance: RuleInstance,
    exit: TokenLocation,
    decision: Decision,
    would_reject: Option<bool>,
}

#[invariant(true)]
#[derive(Default, Debug)]
pub(super) struct Work {
    force_reports: bool,
    prediction: PredictionMode,
    pub sites: usize,
    pub reports: usize,
    pub merges: usize,
    pub labels: usize,
    pub rejections: usize,
    pub rejection_stops: usize,
    pub bound: Option<TokenLocation>,
    events: Vec<Event>,
}

thread_local! {
    static WORK: RefCell<Option<Work>> = const { RefCell::new(None) };
    static PENDING_WOULD: Cell<Option<bool>> = const { Cell::new(None) };
    static WOULD_STACK: RefCell<Vec<Option<bool>>> = const { RefCell::new(Vec::new()) };
}

#[requires(true)]
#[ensures(true)]
pub(super) fn force_reports() -> bool {
    WORK.with_borrow(|work| work.as_ref().is_some_and(|work| work.force_reports))
}

#[requires(true)]
#[ensures(true)]
pub(super) fn prediction_mode() -> PredictionMode {
    WORK.with_borrow(|work| {
        work.as_ref()
            .map(|work| work.prediction)
            .unwrap_or(PredictionMode::On)
    })
}

#[requires(true)]
#[ensures(true)]
pub(super) fn arm_would(rejects: bool) {
    PENDING_WOULD.with(|pending| pending.set(Some(rejects)));
}

#[requires(true)]
#[ensures(true)]
pub(super) fn disarm_would() {
    PENDING_WOULD.with(|pending| pending.set(None));
}

#[requires(true)]
#[ensures(true)]
pub(super) fn pop_unrecorded_enter() {
    WOULD_STACK.with(|stack| {
        stack.borrow_mut().pop();
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn note_rejection_outcome(stopped: bool) {
    count(|work| {
        if stopped {
            work.rejection_stops += 1;
        } else {
            work.rejections += 1;
        }
    });
}

#[requires(true)]
#[ensures(true)]
pub(super) fn note_bound(bound: TokenLocation) {
    count(|work| work.bound = Some(bound));
}

#[requires(true)]
#[ensures(true)]
fn reset_would_stack() {
    PENDING_WOULD.with(|pending| pending.set(None));
    WOULD_STACK.with(|stack| stack.borrow_mut().clear());
}

#[requires(true)]
#[ensures(true)]
fn take_would(decision: &Decision) -> Option<bool> {
    match decision {
        Decision::Enter => {
            let would = PENDING_WOULD.with(|pending| pending.take());
            WOULD_STACK.with(|stack| stack.borrow_mut().push(would));
            would
        }
        Decision::InProgress | Decision::ReplaySuccess | Decision::ReplayFailure(_) => {
            PENDING_WOULD.with(|pending| pending.take())
        }
        Decision::StoreSuccess | Decision::StoreFailure(_) => {
            WOULD_STACK.with(|stack| stack.borrow_mut().pop().flatten())
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn count(update: impl FnOnce(&mut Work)) {
    WORK.with_borrow_mut(|work| {
        if let Some(work) = work {
            update(work);
        }
    });
}

#[requires(!name.is_empty() && start <= exit)]
#[ensures(true)]
pub(super) fn record(
    name: &'static str,
    start: TokenLocation,
    exit: TokenLocation,
    decision: Decision,
) {
    let would_reject = take_would(&decision);
    count(|work| {
        work.events.push(new!(Event {
            instance: RuleInstance::new(name, start),
            exit,
            decision,
            would_reject,
        }))
    });
}

#[requires(true)]
#[ensures(true)]
fn measure(
    entry: SyntaxParseEntry,
    tokens: &[Token],
    force_reports: bool,
    prediction: PredictionMode,
    options: &ParseOptions,
) -> (
    generated::generated_model::GeneratedParsedTextRecognitionAttempt,
    Work,
) {
    reset_would_stack();
    WORK.set(Some(Work {
        force_reports,
        prediction,
        ..Work::default()
    }));
    let attempt = parse_entry_recognition_attempt(entry, tokens, options);
    let work = WORK.take().unwrap();
    (attempt, work)
}

#[requires(true)]
#[ensures(true)]
fn under_prediction<T>(mode: PredictionMode, run: impl FnOnce() -> T) -> (T, Work) {
    reset_would_stack();
    WORK.set(Some(Work {
        prediction: mode,
        ..Work::default()
    }));
    let value = run();
    let work = WORK.take().unwrap();
    (value, work)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn disposable_attempt_keeps_every_rule_decision_without_building_reports() {
    for (entry, source, valid) in [
        (SyntaxParseEntry::Text, "mi klama .i do viska mi", true),
        (
            SyntaxParseEntry::NihoParagraphs,
            "ni'o mi klama .i do viska mi",
            true,
        ),
        (SyntaxParseEntry::Text, "mi klama ku", false),
        (SyntaxParseEntry::NihoParagraphs, "ni'o mi klama ku", false),
    ] {
        let tokens = syntax_tokens(&segment_words_with_modifiers(source).unwrap());
        // Prediction is off, so both runs keep every rule event.
        let options = ParseOptions::default();
        let (original, rich) = measure(entry, &tokens, true, PredictionMode::Off, &options);
        let (attempt, compact) = measure(entry, &tokens, false, PredictionMode::Off, &options);
        assert_eq!(original.result.is_ok(), valid, "{source}");
        assert_eq!(attempt.result.is_ok(), valid, "{source}");
        if let (Ok(left), Ok(right)) = (original.result, attempt.result) {
            assert_eq!(left.text, right.text);
            assert_eq!(left.warnings, right.warnings);
        }
        assert!(rich.reports > 0 && rich.merges > 0 && rich.labels > 0);
        assert_eq!(rich.sites, 0);
        assert!(compact.sites > 0);
        assert_eq!((compact.reports, compact.merges, compact.labels), (0, 0, 0));
        assert_eq!(rich.events.len(), compact.events.len());
        for (index, (left, right)) in rich.events.iter().zip(&compact.events).enumerate() {
            assert_eq!(left, right, "{source} at decision {index}");
        }
        let count = |accept: fn(&Decision) -> bool| {
            compact
                .events
                .iter()
                .filter(|event| accept(&event.decision))
                .count()
        };
        let successes = count(|d| matches!(d, Decision::StoreSuccess));
        let failures = count(|d| matches!(d, Decision::StoreFailure(_)));
        let success_hits = count(|d| matches!(d, Decision::ReplaySuccess));
        let failure_hits = count(|d| matches!(d, Decision::ReplayFailure(_)));
        assert!(successes > 0 && failures > 0 && success_hits > 0 && failure_hits > 0);
        eprintln!(
            "{entry:?} {source:?} stores {successes}/{failures}, replays {success_hits}/{failure_hits}, sites {}, reports {} -> {}",
            compact.sites, rich.reports, compact.reports
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn site_merge_orders_by_position_then_extent() {
    let start = TokenLocation::at_index(0, 3);
    let middle = start.next(3);
    let end = TokenLocation::eof(3);
    let short = FailureSite::new(middle, middle);
    let long = FailureSite::new(middle, end);
    let earlier = FailureSite::new(start, end);
    for (left, right, expected) in [(short, long, long), (short, earlier, short)] {
        for (a, b) in [(left, right), (right, left)] {
            assert_eq!(
                new!(Failure::Site(a)).merge(new!(Failure::Site(b))).site(),
                expected
            );
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn start_set(name: &str) -> Option<&'static [StartAtom]> {
    strict_start_atoms(name)
}

#[test]
#[requires(true)]
#[ensures(true)]
fn start_sets_name_only_proven_heads() {
    let selmaho = |name: &str, selmaho: Selmaho| {
        assert_eq!(
            start_set(name),
            Some(&[StartAtom::Selmaho(selmaho)] as &[_]),
            "{name}"
        );
    };
    selmaho("va_space_distance_tense", Selmaho::Va);
    selmaho("exp_na_joi_connective", Selmaho::Na);
    assert_eq!(
        start_set("leading_indicator"),
        Some(&[
            StartAtom::Cmavo(Cmavo::Daho),
            StartAtom::Cmavo(Cmavo::Fuhe),
            StartAtom::Cmavo(Cmavo::Fuho),
            StartAtom::Selmaho(Selmaho::Cai),
            StartAtom::Selmaho(Selmaho::Ui),
        ] as &[_])
    );
    for name in [
        "text",
        "space_tense_with_offset",
        "exp_sentence_trailer_tag_bo",
        "generic_compound_quote",
    ] {
        assert_eq!(start_set(name), None, "{name}");
    }
}

#[requires(true)]
#[ensures(true)]
fn one_token_site(start: TokenLocation, token_count: usize) -> FailureSite {
    let extent = if start.as_index() >= token_count {
        start
    } else {
        start.next(token_count)
    };
    FailureSite::new(start, extent)
}

#[requires(true)]
#[ensures(true)]
fn assert_rejection_sites(events: &[Event], token_count: usize) {
    for event in events {
        if event.would_reject != Some(true) {
            continue;
        }
        assert_eq!(event.exit, event.instance.start, "{}", event.instance.rule);
        match &event.decision {
            Decision::StoreSuccess | Decision::ReplaySuccess => {
                panic!(
                    "rejected a success of {} at {}",
                    event.instance.rule,
                    event.instance.start.as_index()
                );
            }
            Decision::StoreFailure(site) | Decision::ReplayFailure(site) => {
                let expected = one_token_site(event.instance.start, token_count);
                assert_eq!(site.exit_location, event.instance.start);
                assert_eq!(site.site, expected, "{}", event.instance.rule);
                assert_eq!(
                    site.observed_failure_upper_bound, expected.extent_end,
                    "{} local bound",
                    event.instance.rule
                );
            }
            Decision::Enter | Decision::InProgress => {}
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn audit_refuses_a_farther_local_bound() {
    let token_count = 2;
    let start = TokenLocation::at_index(0, token_count);
    let extent = start.next(token_count);
    let site = FailureSite::new(start, extent);
    let event = |rule: &'static str, decision: Decision| {
        new!(Event {
            instance: RuleInstance::new(rule, start),
            exit: start,
            decision,
            would_reject: Some(true),
        })
    };
    let memo = |bound: TokenLocation| {
        new!(MemoSite {
            start_location: start,
            exit_location: start,
            site,
            observed_failure_upper_bound: bound,
        })
    };
    let matched = [
        event("matched", Decision::StoreFailure(memo(extent))),
        event("matched", Decision::ReplayFailure(memo(extent))),
    ];
    assert_rejection_sites(&matched, token_count);
    let eof = TokenLocation::eof(token_count);
    let eof_site = FailureSite::new(eof, eof);
    let eof_event = new!(Event {
        instance: RuleInstance::new("eof", eof),
        exit: eof,
        decision: Decision::StoreFailure(new!(MemoSite {
            start_location: eof,
            exit_location: eof,
            site: eof_site,
            observed_failure_upper_bound: eof,
        })),
        would_reject: Some(true),
    });
    assert_rejection_sites(std::slice::from_ref(&eof_event), token_count);
    for decision in [
        Decision::StoreFailure(memo(eof)),
        Decision::ReplayFailure(memo(eof)),
    ] {
        let event = event("reanchored", decision);
        let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            assert_rejection_sites(std::slice::from_ref(&event), token_count);
        }));
        let message = caught.expect_err("a bound past the one-token site must fail");
        assert!(
            message
                .downcast_ref::<String>()
                .is_some_and(|text| text.contains("reanchored local bound")),
            "expected the local bound assertion to fail"
        );
    }
}

#[requires(true)]
#[ensures(true)]
fn retained<'a>(events: &'a [Event]) -> Vec<&'a Event> {
    let mut skipped = Vec::new();
    let mut kept = Vec::new();
    for event in events {
        let parent_skipped = skipped.last().copied().unwrap_or(false);
        match &event.decision {
            Decision::Enter => {
                let reject = event.would_reject == Some(true);
                let omit = parent_skipped || reject;
                skipped.push(omit);
                if !omit {
                    kept.push(event);
                }
            }
            Decision::StoreSuccess | Decision::StoreFailure(_) => {
                let omit = skipped.pop().unwrap_or(false);
                if !omit {
                    kept.push(event);
                }
            }
            Decision::ReplaySuccess | Decision::ReplayFailure(_) | Decision::InProgress => {
                if !(parent_skipped || event.would_reject == Some(true)) {
                    kept.push(event);
                }
            }
        }
    }
    kept
}

#[requires(true)]
#[ensures(true)]
fn same_decision(left: &Event, right: &Event) -> bool {
    left.instance == right.instance && left.exit == right.exit && left.decision == right.decision
}

#[test]
#[requires(true)]
#[ensures(true)]
fn disposable_parse_rejects_impossible_starts() {
    for (entry, source) in [
        (SyntaxParseEntry::Text, "mi klama"),
        (SyntaxParseEntry::Text, "mi zu'a klama"),
        (SyntaxParseEntry::NihoParagraphs, "ni'o mi klama"),
    ] {
        let on = compare_audit_with_prediction(entry, source, None, false);
        let words = segment_for(source, None);
        let tokens = syntax_tokens(&words);
        let (_, off) = measure(
            entry,
            &tokens,
            false,
            PredictionMode::Off,
            &ParseOptions::default(),
        );
        assert_eq!(off.rejections, 0, "{source}");
        assert!(on.rejections > 0, "{source}");
        assert_eq!(on.rejection_stops, 0, "{source}");
        assert!(on.bound.is_some(), "{source}");
    }
    let words = segment_for("mi zu'a klama", None);
    let tokens = syntax_tokens(&words);
    let (_, audit) = measure(
        SyntaxParseEntry::Text,
        &tokens,
        false,
        PredictionMode::Audit,
        &ParseOptions::default(),
    );
    assert!(audit.events.iter().any(|event| {
        event.would_reject == Some(true)
            && (event.instance.rule == "va_space_distance_tense"
                || event.instance.rule == "faha_space_offset_tense")
    }));
}

#[requires(true)]
#[ensures(true)]
fn options_for(dialect: Option<&str>) -> ParseOptions {
    let mut options = ParseOptions::default();
    if let Some(dialect) = dialect {
        let definition = parse_dialect_definition(dialect).unwrap();
        options = options.with_dialect_definition(&definition);
    }
    options
}

#[requires(true)]
#[ensures(true)]
fn segment_for(source: &str, dialect: Option<&str>) -> Vec<jbotci_morphology::WordLike> {
    let morphology = match dialect {
        Some(dialect) => {
            let definition = parse_dialect_definition(dialect).unwrap();
            MorphologyOptions::default().with_dialect_definition(&definition)
        }
        None => MorphologyOptions::default(),
    };
    segment_words_with_modifiers_with_options_and_source_id(source, &morphology, None).unwrap()
}

#[requires(true)]
#[ensures(true)]
fn parse_case(
    source: &str,
    dialect: Option<&str>,
    mode: PredictionMode,
) -> (Result<crate::SyntaxParse, crate::SyntaxError>, Work) {
    let words = segment_for(source, dialect);
    let options = options_for(dialect);
    under_prediction(mode, || {
        crate::parse_syntax_tree_with_source_and_options(&words, source, &options)
    })
}

#[requires(true)]
#[ensures(true)]
fn recovered_case(
    source: &str,
    dialect: Option<&str>,
    mode: PredictionMode,
) -> (
    Result<crate::RecoveredSyntaxParse, crate::SyntaxError>,
    Work,
) {
    let words = segment_for(source, dialect);
    let options = options_for(dialect);
    under_prediction(mode, || {
        crate::parse_syntax_tree_recovered_with_source_and_options(&words, source, &options)
    })
}

#[requires(true)]
#[ensures(true)]
fn compare_audit_with_prediction(
    entry: SyntaxParseEntry,
    source: &str,
    dialect: Option<&str>,
    require_ok: bool,
) -> Work {
    let words = segment_for(source, dialect);
    let tokens = syntax_tokens(&words);
    let options = options_for(dialect);
    let (audit_attempt, audit) = measure(entry, &tokens, false, PredictionMode::Audit, &options);
    assert_rejection_sites(&audit.events, tokens.len());
    let (on_attempt, on) = measure(entry, &tokens, false, PredictionMode::On, &options);
    let label = format!("{entry:?} {source} {dialect:?}");
    assert_eq!(
        audit_attempt.result.is_ok(),
        on_attempt.result.is_ok(),
        "{label}"
    );
    if require_ok {
        assert!(audit_attempt.result.is_ok(), "{label}");
    }
    if let (Ok(left), Ok(right)) = (&audit_attempt.result, &on_attempt.result) {
        assert_eq!(left.text, right.text, "{label}");
        assert_eq!(left.warnings, right.warnings, "{label}");
    }
    assert_eq!(audit.rejections, 0, "{label}");
    assert_eq!(audit.bound, on.bound, "{label}");
    let kept = retained(&audit.events);
    assert_eq!(kept.len(), on.events.len(), "{label}");
    for (index, (left, right)) in kept.iter().zip(&on.events).enumerate() {
        assert!(
            same_decision(left, right),
            "{label} at kept decision {index}: {left:?} vs {right:?}"
        );
    }
    assert!(
        WOULD_STACK.with(|stack| stack.borrow().is_empty()),
        "{label}"
    );
    on
}

#[requires(true)]
#[ensures(true)]
fn assert_unpruned_success(source: &str, rule: &str) {
    let words = segment_for(source, None);
    let tokens = syntax_tokens(&words);
    let (_, audit) = measure(
        SyntaxParseEntry::Text,
        &tokens,
        false,
        PredictionMode::Audit,
        &ParseOptions::default(),
    );
    assert!(
        audit.events.iter().any(|event| {
            event.instance.rule == rule
                && event.would_reject != Some(true)
                && matches!(
                    event.decision,
                    Decision::StoreSuccess | Decision::ReplaySuccess
                )
        }),
        "{rule} succeeds on {source}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn prediction_preserves_parses() {
    let cases = [
        ("mi va klama", None),
        ("mi zu'a klama", None),
        ("klama", None),
        ("mi viska ko'oi", Some("((ko'oi -> lo ku))")),
        ("fu'e mi klama .i fu'o", None),
        ("", None),
        ("mi klama ku", None),
        ("mi fa klama do", None),
        ("zo'u", None),
        ("zo'u mi klama", None),
        ("mi va pu klama", None),
        ("ko'a na joi ko'e broda", Some("()")),
        ("ko'a na joi ko'e broda", Some("(+na-joik)")),
        ("mi panzi be ny ci mei", Some("(+split-number-lerfu)")),
    ];
    for (source, dialect) in cases {
        // The plain entry builds reports. Prediction stays off there.
        let (on_tree, on_plain) = parse_case(source, dialect, PredictionMode::On);
        let (off_tree, off_plain) = parse_case(source, dialect, PredictionMode::Off);
        assert_eq!(on_tree, off_tree, "{source} {dialect:?}");
        assert_eq!(on_plain.rejections, 0, "{source}");
        assert_eq!(off_plain.rejections, 0, "{source}");
        // Ordinary parsing uses the disposable recognition pass, then recovery.
        let (on_recovered, on) = recovered_case(source, dialect, PredictionMode::On);
        let (off_recovered, off) = recovered_case(source, dialect, PredictionMode::Off);
        assert_eq!(
            format!("{on_recovered:?}"),
            format!("{off_recovered:?}"),
            "{source} {dialect:?}"
        );
        assert_eq!(off.rejections, 0, "{source}");
        assert!(on.rejections > 0, "{source} {dialect:?}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn trace_and_continuation_do_not_reject() {
    let source = "mi klama";
    let words = segment_words_with_modifiers(source).unwrap();
    let traced = ParseOptions::default().with_trace_options(TraceOptions::enabled(
        TraceLevel::Top,
        None,
        TracePhase::Syntax,
        100_000,
    ));
    let (traced_on, traced_work) = under_prediction(PredictionMode::On, || {
        crate::parse_syntax_tree_with_source_and_options(&words, source, &traced)
    });
    let (traced_off, _) = under_prediction(PredictionMode::Off, || {
        crate::parse_syntax_tree_with_source_and_options(&words, source, &traced)
    });
    assert_eq!(traced_on, traced_off);
    assert_eq!(traced_work.rejections, 0);
    // The same words on the disposable recognition pass do reject.
    let (_, control) = under_prediction(PredictionMode::On, || {
        crate::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default(),
        )
    });
    assert!(control.rejections > 0);

    let (continuations_on, continuation_work) = under_prediction(PredictionMode::On, || {
        crate::expected_continuations(&words, &ParseOptions::default())
    });
    let (continuations_off, _) = under_prediction(PredictionMode::Off, || {
        crate::expected_continuations(&words, &ParseOptions::default())
    });
    assert_eq!(continuations_on, continuations_off);
    assert_eq!(continuation_work.rejections, 0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cancellation_during_a_rejection_is_an_interrupt() {
    let source = "mi klama";
    let words = segment_words_with_modifiers(source).unwrap();
    let stage = jbotci_interrupt::CancellationStage::new("syntax.parse");
    let flag = jbotci_interrupt::CancellationSource::new();
    let token = flag.token();
    let observer = jbotci_interrupt::StageObserver::begin();
    observer.arm_after_first_clear(&flag, stage);
    let (result, work) = under_prediction(PredictionMode::On, || {
        crate::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &ParseOptions::default().with_cancellation(&token),
        )
    });
    assert!(observer.trigger_fired());
    assert!(matches!(result, Err(crate::SyntaxError::Interrupted)));
    assert!(
        work.rejection_stops > 0,
        "the rejection poll must see the cancellation flag"
    );
    assert_eq!(work.rejections, 0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn unpruned_audit_matches_the_predicted_pass() {
    let rows = [
        ("mi va zu'a klama", None, false),
        ("ko'a na joi ko'e broda", Some("()"), false),
        ("ko'a na joi ko'e broda", Some("(+na-joik)"), false),
        ("", None, false),
        ("mi klama ku", None, false),
        ("mi fa klama do", None, false),
        ("zo'u", None, false),
        (
            "mi panzi be ny ci mei",
            Some("(+split-number-lerfu)"),
            false,
        ),
        ("fu'e mi klama .i fu'o", None, true),
        // Ordinary successes whose first tokens the rows above never reach.
        ("lo nu mi klama", None, true),
        ("li pa", None, true),
        ("lu mi klama li'u", None, true),
        ("zo mi", None, true),
        ("la djan klama", None, true),
        ("ui mi klama", None, true),
        ("mi pu klama", None, true),
        ("lo gerku noi blabi", None, true),
        ("mi na'e se broda", Some("()"), true),
        ("mi .e do klama", None, true),
        ("na'e go'i", None, true),
    ];
    for (source, dialect, require_ok) in rows {
        compare_audit_with_prediction(SyntaxParseEntry::Text, source, dialect, require_ok);
    }
    assert_unpruned_success("lo nu mi klama", "abstraction_tanru_unit");
}

#[test]
#[requires(true)]
#[ensures(true)]
fn shared_span_expansion_keeps_one_source_span() {
    let dialect = Some("((ko'oi -> lo ku))");
    let words = segment_for("mi viska ko'oi", dialect);
    let lo = words
        .iter()
        .find(|word| word.is_cmavo(Cmavo::Lo))
        .expect("the dialect expands ko'oi to lo");
    let ku = words
        .iter()
        .find(|word| word.is_cmavo(Cmavo::Ku))
        .expect("the dialect expands ko'oi to ku");
    assert_eq!(lo.byte_range(), Some(9..14));
    assert_eq!(ku.byte_range(), Some(9..14));
    compare_audit_with_prediction(SyntaxParseEntry::Text, "mi viska ko'oi", dialect, false);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn predicted_recovered_parse_honors_the_exit_check() {
    let source = "mi klama";
    let words = segment_words_with_modifiers(source).unwrap();
    // The helper calls the closure three times. One work record keeps prediction on for all three.
    under_prediction(PredictionMode::On, || {
        jbotci_interrupt::assert_exit_check(
            |token| {
                reset_would_stack();
                crate::parse_syntax_tree_recovered_with_source_and_options(
                    &words,
                    source,
                    &ParseOptions::default().with_cancellation(token),
                )
            },
            |error| matches!(error, crate::SyntaxError::Interrupted),
        );
    });
}
