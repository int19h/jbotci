use super::{
    Commas, Placement, SEGMENTATION_CASES, STREAM_CASES, SegmentationCase, Transcription,
    decorated_input,
};
use bityzba::{invariant, requires};

#[invariant(true)]
#[derive(Clone, Copy, Debug)]
enum EntryPoint {
    Segment,
    LujvoParts,
    NamePlans,
    /// The first spelling of the pieces `first`×k + `suffix` (L8 of #1253).
    FirstRealization,
}

/// The recovery error limit of a segmentation request.
#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Recovery {
    /// The default limit of 20 errors.
    Default,
    /// No limit, so that every repeated error runs its recovery.
    Unlimited,
}

/// The number of errors that a request of a family reports.
#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Errors {
    /// At most one error at every size, so the recovery limit never stops
    /// the request.
    AtMostOne,
    /// One error for each copy of the repeated text. The default limit
    /// stops the request after 20 errors.
    OnePerCopy,
}

#[invariant(true)]
#[derive(Clone, Copy, Debug)]
struct Family<'a> {
    case: &'a SegmentationCase,
    commas: Option<Commas>,
    transcription: Option<Transcription>,
    entry: EntryPoint,
    recovery: Recovery,
    errors: Errors,
}

impl Family<'_> {
    #[requires(k > 0)]
    #[ensures(!ret.is_empty())]
    fn text(self, k: usize) -> String {
        if self.commas.is_some() || self.transcription.is_some() {
            decorated_input(self.case, k, self.commas, self.transcription)
        } else {
            self.case.input(k)
        }
    }

    #[requires(k > 0)]
    #[ensures(ret > 0)]
    fn utf16(self, k: usize) -> usize {
        self.text(k).encode_utf16().count()
    }

    /// The smallest size of the growth check. Each family is affine in k
    /// from 16 on: a stress mark in the middle of a word is then more than
    /// `MAX_ENDING_LENGTH` letters from both word edges. A family that the
    /// default recovery limit stops starts at 24, so that every measured
    /// size reports more than 20 errors.
    #[requires(true)]
    #[ensures(ret % 4 == 0 && ret >= 16)]
    fn smallest_growth_size(self) -> usize {
        match (self.errors, self.recovery) {
            (Errors::OnePerCopy, Recovery::Default) => 24,
            _ => 16,
        }
    }

    /// The largest k0 with `4 | k0` such that the input at 8 k0 stays under
    /// 4000 UTF-16 units.
    #[requires(true)]
    #[ensures(ret % 4 == 0 && ret >= self.smallest_growth_size())]
    #[ensures(self.utf16(8 * ret) < 4000)]
    fn largest_growth_size(self) -> usize {
        let initial = self.utf16(1);
        let step = self.utf16(2) - initial;
        // The generator adds one fixed body per increment. A fixed insertion,
        // suffix, or accent contributes the same number of units at each size.
        let largest = (3999 - initial + step) / step;
        assert!(self.utf16(largest) < 4000);
        assert!(self.utf16(largest + 1) >= 4000);
        largest / 32 * 4
    }
}

const NAME: SegmentationCase = SegmentationCase {
    prefix: "",
    first: "bacy",
    middle: "",
    second: "",
    suffix: "klam",
};

/// The witness families of #1253. Each one reached a quadratic loop on main.
const WITNESS_CASES: &[(SegmentationCase, Errors)] = &[
    // cyrillic-vowel-chain
    (
        SegmentationCase {
            prefix: "mi ",
            first: "аи",
            middle: "",
            second: "",
            suffix: " do",
        },
        Errors::AtMostOne,
    ),
    // trailing-commas
    (
        SegmentationCase {
            prefix: "mi ",
            first: "lo",
            middle: "",
            second: ",",
            suffix: "",
        },
        Errors::AtMostOne,
    ),
    // indicator-chain
    (
        SegmentationCase {
            prefix: "mi ",
            first: "ui",
            middle: "",
            second: "",
            suffix: " do",
        },
        Errors::AtMostOne,
    ),
    // apostrophe-chain
    (
        SegmentationCase {
            prefix: "mi ",
            first: "'a",
            middle: "",
            second: "",
            suffix: "",
        },
        Errors::AtMostOne,
    ),
    // digits
    (
        SegmentationCase {
            prefix: "mi ",
            first: "1",
            middle: "",
            second: "",
            suffix: "",
        },
        Errors::AtMostOne,
    ),
    // digits + a
    (
        SegmentationCase {
            prefix: "mi ",
            first: "1",
            middle: "",
            second: "",
            suffix: "a",
        },
        Errors::AtMostOne,
    ),
    // lujvo-after-lo
    (
        SegmentationCase {
            prefix: "lo",
            first: "ku'arky",
            middle: "",
            second: "",
            suffix: "klama",
        },
        Errors::AtMostOne,
    ),
    // comma-every-lo
    (
        SegmentationCase {
            prefix: "mi ",
            first: "lo,",
            middle: "",
            second: "",
            suffix: "",
        },
        Errors::AtMostOne,
    ),
    (
        SegmentationCase {
            prefix: "",
            first: "ba",
            middle: "",
            second: "",
            suffix: "brá",
        },
        Errors::AtMostOne,
    ),
    (
        SegmentationCase {
            prefix: "",
            first: "lo",
            middle: "brá",
            second: "r",
            suffix: "da",
        },
        Errors::AtMostOne,
    ),
    (
        SegmentationCase {
            prefix: "",
            first: "'y",
            middle: "",
            second: "",
            suffix: "",
        },
        Errors::AtMostOne,
    ),
    // An ignored Zbalermorna mark after each copy.
    (
        SegmentationCase {
            prefix: "lo",
            first: "\u{ed8c}",
            middle: "",
            second: "",
            suffix: "",
        },
        Errors::AtMostOne,
    ),
    // A comma and a postfix stress mark, as a combining accent and as the
    // Zbalermorna mark.
    (
        SegmentationCase {
            prefix: "mi ба",
            first: ",\u{301}",
            middle: "",
            second: "",
            suffix: "иa",
        },
        Errors::AtMostOne,
    ),
    (
        SegmentationCase {
            prefix: "mi ба",
            first: ",\u{ed98}",
            middle: "",
            second: "",
            suffix: "иa",
        },
        Errors::AtMostOne,
    ),
    (
        SegmentationCase {
            prefix: "",
            first: "ba",
            middle: "",
            second: "Iiiib",
            suffix: "",
        },
        Errors::AtMostOne,
    ),
    // Recovered magic words (L12a and L12b).
    (
        SegmentationCase {
            prefix: "",
            first: "mi ",
            middle: "",
            second: "zei # ",
            suffix: "",
        },
        Errors::OnePerCopy,
    ),
    (
        SegmentationCase {
            prefix: "",
            first: "mi ",
            middle: "",
            second: "sa # ",
            suffix: "",
        },
        Errors::OnePerCopy,
    ),
    (
        SegmentationCase {
            prefix: "",
            first: "mi ",
            middle: "# ",
            second: "bu ",
            suffix: "",
        },
        Errors::AtMostOne,
    ),
    (
        SegmentationCase {
            prefix: "mi ",
            first: "y ",
            middle: "",
            second: "zei # ",
            suffix: "",
        },
        Errors::OnePerCopy,
    ),
    (
        SegmentationCase {
            prefix: "",
            first: "mi bu ",
            middle: "",
            second: "",
            suffix: "",
        },
        Errors::AtMostOne,
    ),
    (
        SegmentationCase {
            prefix: "",
            first: "ba' ",
            middle: "",
            second: "",
            suffix: "",
        },
        Errors::OnePerCopy,
    ),
];

/// One spelling of `bak`×k + `broda` (L8).
const BAK_BRODA: SegmentationCase = SegmentationCase {
    prefix: "",
    first: "bak",
    middle: "",
    second: "",
    suffix: "broda",
};

#[requires(true)]
#[ensures(true)]
fn visit_families(mut visit: impl FnMut(Family<'static>)) {
    let no_transcription = [None];
    let transcriptions = [Placement::First, Placement::Middle, Placement::Last]
        .into_iter()
        .flat_map(|at| {
            [
                Transcription::Acute(at),
                Transcription::Breve(at),
                Transcription::Cyrillic(at),
            ]
        })
        .map(Some)
        .chain(no_transcription);
    let plain = |case, entry| Family {
        case,
        commas: None,
        transcription: None,
        entry,
        recovery: Recovery::Default,
        errors: Errors::AtMostOne,
    };
    for case in SEGMENTATION_CASES.iter().chain([&NAME]) {
        for commas in [
            None,
            Some(Commas::AfterEveryLetter),
            Some(Commas::MiddleRun),
            Some(Commas::FinalRun),
        ] {
            for transcription in transcriptions.clone() {
                visit(Family {
                    commas,
                    transcription,
                    ..plain(case, EntryPoint::Segment)
                });
            }
        }
    }
    for case in STREAM_CASES {
        visit(plain(case, EntryPoint::Segment));
    }
    for (case, errors) in WITNESS_CASES {
        let recoveries: &[Recovery] = match errors {
            Errors::AtMostOne => &[Recovery::Default],
            Errors::OnePerCopy => &[Recovery::Default, Recovery::Unlimited],
        };
        for &recovery in recoveries {
            visit(Family {
                recovery,
                errors: *errors,
                ..plain(case, EntryPoint::Segment)
            });
        }
    }
    for (case, entry) in [
        (&super::EXTENDED_LUJVO, EntryPoint::LujvoParts),
        (&super::EXTENDED_CMEVLA, EntryPoint::NamePlans),
        (&NAME, EntryPoint::NamePlans),
        (&BAK_BRODA, EntryPoint::FirstRealization),
    ] {
        visit(plain(case, entry));
    }
}

use super::super::{MatrixCapacity, WorkSnapshot};

impl Family<'_> {
    #[requires(k > 0)]
    #[ensures(true)]
    fn capacity(self, k: usize) -> MatrixCapacity {
        let n = self.utf16(k) as u64 + 1;
        // Recovery can start a second attempt. A converter disruption can
        // open one exceptional suffix in addition to the ordinary region.
        // Small disjoint regions share the same linear input-length budget.
        let attempts = 2;
        let copies = if self.transcription.is_some() { 3 } else { 2 };
        let mut positions = attempts * copies * n;
        if self.case.second == "bráda" {
            // The shared full region and first long marked prefix are in
            // the budget above. Later windows have at most one block before
            // their marked vowel and one block after it.
            let width = 2 * "bráda".len() as u64 + 1;
            positions += attempts * 2 * k as u64 * width;
        }
        MatrixCapacity {
            positions,
            source_positions: n,
            // The name rows ask the generic callback for every plan of the
            // name. The total length of those plans can grow as the square
            // of the input length (see `MatrixCapacity`).
            name_pairs: match self.entry {
                EntryPoint::NamePlans => n * n,
                EntryPoint::Segment | EntryPoint::LujvoParts | EntryPoint::FirstRealization => 0,
            },
        }
    }
}

/// Run one request of `family` at `k` and return the reported errors and
/// the cache constructions. The caller holds the request work guard.
#[requires(k > 0)]
#[ensures(true)]
fn run_request(family: Family<'_>, k: usize, text: &str) -> (usize, Vec<Vec<char>>) {
    let cancellation = jbotci_interrupt::CancellationToken::never();
    let (errors, construction) =
        crate::with_recognition_cache_constructions(|| match family.entry {
            EntryPoint::Segment => {
                let options = match family.recovery {
                    Recovery::Default => crate::MorphologyOptions::default(),
                    Recovery::Unlimited => {
                        crate::MorphologyOptions::default().with_max_recovery_errors(usize::MAX)
                    }
                };
                crate::segment_words_with_modifiers_recovered_with_options_and_source_id(
                    text, &options, None,
                )
                .errors
                .len()
            }
            EntryPoint::LujvoParts => {
                let _ = crate::parse_lujvo_word_parts(text);
                0
            }
            EntryPoint::NamePlans => {
                let reader = crate::RafsiSpellingSession::new(&cancellation);
                if reader
                    .single_bare_word(text)
                    .unwrap()
                    .is_some_and(|word| word.kind() == crate::WordKind::Cmevla)
                {
                    let _ = reader.find_name_plan(text, |_, _| None::<()>).unwrap();
                }
                0
            }
            EntryPoint::FirstRealization => {
                first_realization(family.case, k, &cancellation);
                0
            }
        });
    (errors, construction)
}

/// Build the first spelling of `first`×k + `suffix` and stop. The pieces
/// are CVC rafsi and a final gismu, so a spelling exists. The visitor
/// stops the search, so the work is the work of one spelling.
#[requires(k > 0)]
#[ensures(true)]
fn first_realization(
    case: &super::SegmentationCase,
    k: usize,
    cancellation: &jbotci_interrupt::CancellationToken,
) {
    use crate::{NameHyphenConstraint, RafsiCandidate, RafsiFormKind, RafsiOrigin};

    /// The visitor stops the search with `First`. A failure of the search
    /// itself is `Failed`.
    #[invariant(::Failed(_) => true)]
    #[derive(Debug)]
    enum Stop {
        First,
        Failed(crate::MorphologyError),
    }
    impl From<crate::MorphologyError> for Stop {
        #[requires(true)]
        #[ensures(matches!(ret, Stop::Failed(_)))]
        fn from(error: crate::MorphologyError) -> Self {
            Self::Failed(error)
        }
    }

    let piece = |text: &str, kind| {
        vec![
            RafsiCandidate::propose(
                text.to_owned(),
                vec![kind],
                (),
                RafsiOrigin::Kept,
                NameHyphenConstraint::Generated,
            )
            .unwrap(),
        ]
    };
    let mut choices = vec![piece(case.first, RafsiFormKind::Cvc); k];
    choices.push(piece(case.suffix, RafsiFormKind::FinalGismu));
    let mut spelled = None;
    let stopped = crate::visit_rafsi_realizations(
        crate::LujvoBuildMode::Lujvo,
        &choices,
        cancellation,
        |plan, _| {
            spelled = Some(plan.phonemes.iter().collect::<String>());
            Err(Stop::First)
        },
    );
    match stopped {
        Err(crate::RealizationError::Visitor(Stop::First)) => {}
        Err(crate::RealizationError::Visitor(Stop::Failed(error))) => {
            panic!("the first realization failed: {error}")
        }
        Err(crate::RealizationError::Interrupted) => panic!("the search was interrupted"),
        Ok(_) => panic!("the search ended with no spelling"),
    }
    // `k` and `b` differ in voicing, so each joint needs the `y` hyphen.
    let expected = format!("{}{}", format!("{}y", case.first).repeat(k), case.suffix);
    assert_eq!(spelled, Some(expected));
}

#[requires(k > 0)]
#[ensures(true)]
fn observe(family: Family<'_>, k: usize) -> WorkSnapshot {
    let text = family.text(k);
    let n = text.encode_utf16().count();
    let capacity = family.capacity(k);
    let work = super::RequestWorkGuard::begin(capacity.total());
    let previous = crate::segment::recognition_payload::live();
    let peak = crate::segment::recognition_cache::RecognitionSlotPeak::begin();
    let (errors, construction) = run_request(family, k, &text);
    let result = WorkSnapshot::read();
    assert_eq!(crate::segment::recognition_payload::live(), previous);
    assert_eq!(result.total(), work.total());
    result.assert_within(&(family, k), capacity);
    match (family.errors, family.recovery) {
        (Errors::AtMostOne, _) => assert!(errors <= 1, "{family:?} {k}: {errors} errors"),
        (Errors::OnePerCopy, Recovery::Default) => {
            assert_eq!(errors, 20, "{family:?} {k}")
        }
        (Errors::OnePerCopy, Recovery::Unlimited) => assert_eq!(errors, k, "{family:?} {k}"),
    }
    let construction_lengths = construction.iter().map(Vec::len).collect::<Vec<_>>();
    assert!(
        construction_lengths
            .iter()
            .copied()
            .eq(result.owners.iter().map(|owner| owner.length))
    );
    assert!(
        construction_lengths
            .iter()
            .map(|&length| length as u64 + 1)
            .sum::<u64>()
            <= capacity.positions,
        "{family:?} {k}: {construction_lengths:?}",
    );
    let marks = text
        .chars()
        .filter(|value| matches!(value, 'á' | 'é' | 'í' | 'ó' | 'ú'))
        .count();
    if family.case.second != "bráda" {
        // Each mark admits an end at the next stressable nucleus. A
        // diphthong and its single-vowel reading allow two ends there.
        // The other contexts are the full view and exact diagnostic view.
        assert!(
            result
                .owners
                .iter()
                .all(|owner| owner.lookaheads <= 2 + 2 * marks)
        );
    }
    // Each table stores a constant number of entries for each position.
    // The sizes are entry counts, not allocated slots.
    let entries = peak.get();
    let payloads = peak.payloads();
    assert!(
        entries <= 64 * capacity.positions,
        "{family:?} {k}: {entries} entries"
    );
    assert!(
        payloads.endpoint_slots as u64 <= 3 * 29 * capacity.positions,
        "{family:?} {k}: {payloads:?}",
    );
    // Rank maps, range facts, and selected nuclei use one index per
    // owner. The stress window stores two ends per letter.
    assert!(
        payloads.index_slots as u64 <= 64 * capacity.positions,
        "{family:?} {k}: {payloads:?}",
    );
    // Each lujvo cell can retain one witness node with up to three
    // ranges. Each cmavo tail record is one witness.
    assert!(
        payloads.witness_slots as u64 <= 16 * capacity.positions,
        "{family:?} {k}: {payloads:?}",
    );
    eprintln!(
        "k={k} n={n} family={family:?} construction_lengths={construction_lengths:?} entries={entries} payloads={payloads:?} work={result:?}",
    );
    result
}

/// The work of `family` at k0, 2 k0, 4 k0 and 8 k0 has a constant second
/// difference d(k) = f(2k) - 2 f(k).
///
/// A linear family has f(k) = b k + c from k0 on, so d(k) = -c at every
/// measured k. Placement effects have a period of 1, 2 or 4 in k, and
/// `4 | k0`, so every measured k has the same phase. A term a k² with a > 0
/// adds 6 a k² to d(2k) - d(k), and a term k log k makes d grow with k. So
/// neither can pass. The name decomposition work of a name row is not in f,
/// because the row asks the generic callback for every plan of the name. The
/// dictionary-backed name search of a request is linear, and the growth test
/// of `jbotci-jvozba` counts it (`compounds_keep_linear_request_work`).
#[requires(k0 % 4 == 0 && k0 >= family.smallest_growth_size())]
#[ensures(true)]
fn assert_linear_growth(family: Family<'_>, k0: usize) {
    let sizes = [k0, 2 * k0, 4 * k0, 8 * k0];
    let work = sizes.map(|k| {
        let snapshot = observe(family, k);
        let name_decomposition = snapshot.name_decomposition();
        if !matches!(family.entry, EntryPoint::NamePlans) {
            assert_eq!(name_decomposition, 0, "{family:?} {k}");
        }
        snapshot.total() - name_decomposition
    });
    let second = [0, 1, 2].map(|at| work[at + 1] as i128 - 2 * work[at] as i128);
    assert!(
        second[0] == second[1] && second[1] == second[2],
        "{family:?}: work {work:?} at {sizes:?}, second differences {second:?}"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn error_attribution_reuses_the_full_spelling() {
    let family = Family {
        case: &super::LO_LM,
        commas: None,
        transcription: Some(Transcription::Acute(Placement::First)),
        entry: EntryPoint::Segment,
        recovery: Recovery::Default,
        errors: Errors::AtMostOne,
    };
    for k in [8, 32, 128] {
        let input = family.text(k);
        let (result, owners) = crate::with_recognition_cache_constructions(|| {
            crate::segment_words_with_modifiers_recovered(&input)
        });
        assert_eq!(result.errors.len(), 1);
        let lengths = owners.iter().map(Vec::len).collect::<Vec<_>>();
        // The initial read and the recovery read each classify this region.
        // Their speculative error reads borrow the same spelling owner.
        assert_eq!(lengths, [2, 5, 4 * k + 2, 2, 5, 4 * k + 2]);
    }
}

#[test]
#[ignore = "whole-request work-count gate"]
#[requires(true)]
#[ensures(true)]
fn measure_small_requests() {
    visit_families(|family| assert_linear_growth(family, family.smallest_growth_size()));
}

#[test]
#[ignore = "large whole-request work-count gate"]
#[requires(true)]
#[ensures(true)]
fn measure_large_requests() {
    visit_families(|family| assert_linear_growth(family, family.largest_growth_size()));
    for (case, k) in [
        (&super::LO_LM, 128),
        (&super::BRA_LM, 1950),
        (&super::LO_BA, 800),
        (&super::EXTENDED_LUJVO, 570),
        (&super::EXTENDED_CMEVLA, 570),
    ] {
        let _ = observe(
            Family {
                case,
                commas: None,
                transcription: None,
                entry: EntryPoint::Segment,
                recovery: Recovery::Default,
                errors: Errors::AtMostOne,
            },
            k,
        );
    }
}

/// Tiny requests through the whole-request bounds. This test is not
/// ignored, so each gate run reaches the bound check, the payload
/// checks of `observe`, and the name search control. A kind with a
/// bound that is too small fails here at once. A plain map that
/// records no work makes its kind read zero in the counts below.
#[test]
#[requires(true)]
#[ensures(true)]
fn tiny_requests_stay_within_bounds_and_reach_each_plain_map() {
    use super::super::{Operation, RecognizerKind};

    let mut counts = std::collections::BTreeMap::new();
    let mut run = |family: Family<'static>, k: usize| {
        let snapshot = observe(family, k);
        for (key, count) in snapshot.operations {
            *counts.entry(key).or_insert(0) += count;
        }
    };
    for case in super::SEGMENTATION_CASES {
        for k in [1, 2] {
            run(
                Family {
                    case,
                    commas: None,
                    transcription: None,
                    entry: EntryPoint::Segment,
                    recovery: Recovery::Default,
                    errors: Errors::AtMostOne,
                },
                k,
            );
        }
    }
    for k in [1, 2] {
        run(
            Family {
                case: &super::EXTENDED_LUJVO,
                commas: None,
                transcription: None,
                entry: EntryPoint::LujvoParts,
                recovery: Recovery::Default,
                errors: Errors::AtMostOne,
            },
            k,
        );
        run(
            Family {
                case: &super::EXTENDED_CMEVLA,
                commas: None,
                transcription: None,
                entry: EntryPoint::NamePlans,
                recovery: Recovery::Default,
                errors: Errors::AtMostOne,
            },
            k,
        );
        run(
            Family {
                case: &NAME,
                commas: None,
                transcription: None,
                entry: EntryPoint::NamePlans,
                recovery: Recovery::Default,
                errors: Errors::AtMostOne,
            },
            k,
        );
    }
    // The name search control on the one-copy name. It states that the
    // name search visits at least one state and at most one per letter.
    let cancellation = jbotci_interrupt::CancellationToken::never();
    let _ = super::super::with_recognition_work(
        "bacyklam",
        8,
        super::super::NameSearch::PresentWithStateControl,
        || {
            let reader = crate::RafsiSpellingSession::new(&cancellation);
            if reader
                .single_bare_word("bacyklam")
                .unwrap()
                .is_some_and(|word| word.kind() == crate::WordKind::Cmevla)
            {
                let _ = reader
                    .find_name_plan("bacyklam", |_, _| None::<()>)
                    .unwrap();
            }
        },
    );
    for kind in [
        RecognizerKind::LujvoFrom,
        RecognizerKind::BrivlaWord,
        RecognizerKind::LujvoSlice,
        RecognizerKind::FuhivlaShapeY,
        RecognizerKind::FuhivlaShape,
        RecognizerKind::FuhivlaHeadPolicy,
        RecognizerKind::ExperimentalCgv,
        RecognizerKind::SlinkuhiMap,
        RecognizerKind::RafsiStringFrom,
        RecognizerKind::RafsiStringEnding,
        RecognizerKind::InitialRafsiEnds,
        RecognizerKind::ExtendedRafsiEnds,
        RecognizerKind::AnyExtendedRafsiStarts,
        RecognizerKind::FuhivlaRafsiBaseEnds,
        RecognizerKind::StressedExtendedRafsi,
        RecognizerKind::StressedExtendedRafsiEnds,
        RecognizerKind::StressTailReachesBoundary,
        RecognizerKind::NucleusIsStressed,
        RecognizerKind::YLessRafsiUnstressed,
        RecognizerKind::CvvRafsiUnstressed,
    ] {
        let key = super::super::WorkKey {
            recognizer: kind,
            operation: Operation::Evaluate,
        };
        assert!(
            counts.get(&key).copied().unwrap_or_default() >= 1,
            "{kind:?} recorded no work in the tiny requests"
        );
    }
}
