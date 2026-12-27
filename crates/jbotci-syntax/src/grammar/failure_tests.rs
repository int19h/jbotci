//! Compare both representations on the same parser, including private warning probes.

use super::*;
use generated::generated_model::parse_entry_recognition_attempt;
use jbotci_morphology::segment_words_with_modifiers;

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
}

#[invariant(true)]
#[derive(Default, Debug)]
pub(super) struct Work {
    force_reports: bool,
    pub sites: usize,
    pub reports: usize,
    pub merges: usize,
    pub labels: usize,
    events: Vec<Event>,
}

thread_local! {
    static WORK: RefCell<Option<Work>> = const { RefCell::new(None) };
}

#[requires(true)]
#[ensures(true)]
pub(super) fn force_reports() -> bool {
    WORK.with_borrow(|work| work.as_ref().is_some_and(|work| work.force_reports))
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
    count(|work| {
        work.events.push(new!(Event {
            instance: RuleInstance::new(name, start),
            exit,
            decision,
        }))
    });
}

#[requires(true)]
#[ensures(true)]
fn measure(
    entry: SyntaxParseEntry,
    tokens: &[Token],
    force_reports: bool,
) -> (
    generated::generated_model::GeneratedParsedTextRecognitionAttempt,
    Work,
) {
    WORK.set(Some(Work {
        force_reports,
        ..Work::default()
    }));
    let attempt = parse_entry_recognition_attempt(entry, tokens, &ParseOptions::default());
    let work = WORK.take().unwrap();
    (attempt, work)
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
        let (original, rich) = measure(entry, &tokens, true);
        let (attempt, compact) = measure(entry, &tokens, false);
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
