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
}

#[invariant(true)]
#[derive(Clone, Copy, Debug)]
struct Family<'a> {
    case: &'a SegmentationCase,
    commas: Option<Commas>,
    transcription: Option<Transcription>,
    entry: EntryPoint,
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

    #[requires(true)]
    #[ensures(ret > 0)]
    fn largest_pair(self) -> usize {
        let initial = self.utf16(1);
        let step = self.utf16(2) - initial;
        // The generator adds one fixed body per increment. A fixed insertion,
        // suffix, or accent contributes the same number of units at each size.
        let upper = (3999 - initial + step) / (2 * step);
        assert!(self.utf16(2 * upper) < 4000);
        assert!(self.utf16(2 * (upper + 1)) >= 4000);
        upper
    }
}

const NAME: SegmentationCase = SegmentationCase {
    prefix: "",
    first: "bacy",
    second: "",
    suffix: "klam",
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
    for case in SEGMENTATION_CASES.iter().chain([&NAME]) {
        for commas in [
            None,
            Some(Commas::AfterEveryLetter),
            Some(Commas::MiddleRun),
            Some(Commas::FinalRun),
        ] {
            for transcription in transcriptions.clone() {
                visit(Family {
                    case,
                    commas,
                    transcription,
                    entry: EntryPoint::Segment,
                });
            }
        }
    }
    for case in STREAM_CASES {
        visit(Family {
            case,
            commas: None,
            transcription: None,
            entry: EntryPoint::Segment,
        });
    }
    for (case, entry) in [
        (&super::EXTENDED_LUJVO, EntryPoint::LujvoParts),
        (&super::EXTENDED_CMEVLA, EntryPoint::NamePlans),
        (&NAME, EntryPoint::NamePlans),
    ] {
        visit(Family {
            case,
            commas: None,
            transcription: None,
            entry,
        });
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
        let mut spans = attempts * copies * n * (n + 1) / 2;
        if self.case.second == "bráda" {
            // The shared full region and first long marked prefix are in
            // the budget above. Later windows have at most one block before
            // their marked vowel and one block after it.
            let width = 2 * "bráda".len() as u64 + 1;
            let windows = attempts * 2 * k as u64;
            positions += windows * width;
            spans += windows * width * (width + 1) / 2;
        }
        MatrixCapacity {
            positions,
            spans,
            source_positions: n,
            source_pairs: n * n,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn doubled_boundary_allowance(self) -> u64 {
        let first = self.utf16(1) as u64;
        let stride = self.utf16(2) as u64 - first;
        let fixed = first - stride + 1;
        // A fixed boundary position can pair with each added body position.
        // Keep the fixed/fixed term in the same allowance. Use the same
        // operation multipliers as in the independent absolute ceiling.
        let outside = fixed * (2 * stride + fixed);
        MatrixCapacity {
            positions: 6 * fixed,
            spans: 6 * outside,
            source_positions: fixed,
            source_pairs: outside,
        }
        .total()
    }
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
    let cancellation = jbotci_interrupt::CancellationToken::never();
    let (_result, construction) =
        crate::with_recognition_cache_constructions(|| match family.entry {
            EntryPoint::Segment => {
                let _ = crate::segment_words_with_modifiers_recovered(&text);
            }
            EntryPoint::LujvoParts => {
                let _ = crate::parse_lujvo_word_parts(&text);
            }
            EntryPoint::NamePlans => {
                let reader = crate::RafsiSpellingSession::new(&cancellation);
                if reader
                    .single_bare_word(&text)
                    .unwrap()
                    .is_some_and(|word| word.kind() == crate::WordKind::Cmevla)
                {
                    let _ = reader.find_name_plan(&text, |_, _| None::<()>).unwrap();
                }
            }
        });
    let result = WorkSnapshot::read();
    assert_eq!(crate::segment::recognition_payload::live(), previous);
    assert_eq!(result.total(), work.total());
    result.assert_within(&(family, k), capacity);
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
    let payloads = peak.payloads();
    assert!(
        payloads.endpoint_slots as u64 <= 3 * 29 * capacity.positions + 4 * capacity.spans,
        "{family:?} {k}: {payloads:?}",
    );
    // Rank maps, range facts, and selected nuclei use one index per
    // owner. The explicit-stress index stores one state per prefix.
    assert!(
        payloads.index_slots as u64 <= 64 * capacity.positions + 2 * capacity.spans,
        "{family:?} {k}: {payloads:?}",
    );
    // Each lujvo cell can retain one witness node with up to three
    // ranges. Include capacity for the arena and the range vectors.
    assert!(
        payloads.witness_slots as u64 <= 16 * capacity.spans,
        "{family:?} {k}: {payloads:?}",
    );
    eprintln!(
        "k={k} n={n} family={family:?} construction_lengths={construction_lengths:?} peak_slots={} payloads={payloads:?} work={result:?}",
        peak.get()
    );
    result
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
    visit_families(|family| {
        let multiplier = family.doubled_boundary_allowance();
        let mut previous = observe(family, 8);
        for k in [16, 32, 64, 128, 256] {
            let larger = observe(family, k);
            assert!(
                larger.total() <= 4 * previous.total() + multiplier * (k as u64 + 1),
                "{family:?} {k}: {} > 4 * {}",
                larger.total(),
                previous.total()
            );
            previous = larger;
        }
    });
}

#[test]
#[ignore = "large whole-request work-count gate"]
#[requires(true)]
#[ensures(true)]
fn measure_large_requests() {
    visit_families(|family| {
        let k = family.largest_pair();
        let small = observe(family, k);
        let large = observe(family, k * 2);
        let boundary = family.doubled_boundary_allowance() * (2 * k as u64 + 1);
        assert!(large.total() <= 4 * small.total() + boundary);
    });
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
            },
            k,
        );
        run(
            Family {
                case: &super::EXTENDED_CMEVLA,
                commas: None,
                transcription: None,
                entry: EntryPoint::NamePlans,
            },
            k,
        );
        run(
            Family {
                case: &NAME,
                commas: None,
                transcription: None,
                entry: EntryPoint::NamePlans,
            },
            k,
        );
    }
    // The name search control on the one-copy name. It states that the
    // name search visits at least one state and at most one per letter.
    let cancellation = jbotci_interrupt::CancellationToken::never();
    let _ = super::super::with_recognition_work("bacyklam", 8, true, || {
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
    });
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
