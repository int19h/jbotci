use super::{Operation, RecognizerKind, RequestWorkGuard};
use crate::segment::{
    MorphologyRecognitionCache, brivla_head_ends_until_with_cache, coda_ends,
    consonantal_chain_then_final, consonantal_chain_then_onset, consonantal_syllable_ends,
    fuhivla_head_ends_until_with_cache, greedy_y_less_rafsi_end, parse_cmavo_form_with_lookahead,
    rafsi_string_from_with_cache, rafsi_string_starts_slice_with_cache, stress_tail_through_hyphen,
    stressed_syllable_ends_for_fuhivla, syllable_ends, syllable_flags_at,
    unstressed_syllable_ends_for_fuhivla,
};
use bityzba::{invariant, requires};

#[invariant(true)]
#[derive(Debug)]
struct SegmentationCase {
    prefix: &'static str,
    first: &'static str,
    second: &'static str,
    suffix: &'static str,
}

impl SegmentationCase {
    #[requires(true)]
    #[ensures(true)]
    fn input(&self, k: usize) -> String {
        format!(
            "{}{}{}{}",
            self.prefix,
            self.first.repeat(k),
            self.second.repeat(k),
            self.suffix
        )
    }
}

const LO_LM: SegmentationCase = SegmentationCase {
    prefix: "mi klama ",
    first: "lo",
    second: "lm",
    suffix: "lá",
};
const BRA_LM: SegmentationCase = SegmentationCase {
    prefix: "mi klama bra",
    first: "lm",
    second: "",
    suffix: "lá",
};
const LO_BA: SegmentationCase = SegmentationCase {
    prefix: "mi klama ",
    first: "lo",
    second: "ba",
    suffix: "brá",
};
const EXTENDED_LUJVO: SegmentationCase = SegmentationCase {
    prefix: "",
    first: "ku'arky",
    second: "",
    suffix: "klama",
};
const EXTENDED_CMEVLA: SegmentationCase = SegmentationCase {
    prefix: "",
    first: "ku'arky",
    second: "",
    suffix: "klam",
};

#[invariant(true)]
#[derive(Clone, Copy, Debug)]
enum Placement {
    First,
    Middle,
    Last,
}

impl Placement {
    #[requires(length > 0)]
    #[ensures(ret < length)]
    fn index(self, length: usize) -> usize {
        match self {
            Self::First => 0,
            Self::Middle => length / 2,
            Self::Last => length - 1,
        }
    }
}

#[invariant(::Acute(_) => true)]
#[invariant(::Breve(_) => true)]
#[invariant(::Cyrillic(_) => true)]
#[derive(Clone, Copy, Debug)]
enum Transcription {
    Acute(Placement),
    Breve(Placement),
    Cyrillic(Placement),
}

#[invariant(true)]
#[derive(Clone, Copy, Debug)]
enum Commas {
    AfterEveryLetter,
    MiddleRun,
    FinalRun,
}

const SEGMENTATION_CASES: &[SegmentationCase] = &[
    LO_LM,
    BRA_LM,
    LO_BA,
    EXTENDED_LUJVO,
    EXTENDED_CMEVLA,
    SegmentationCase {
        prefix: "mi klama a",
        first: "'a",
        second: "",
        suffix: "bt",
    },
    SegmentationCase {
        prefix: "mi klama a",
        first: "'a",
        second: "",
        suffix: "ba",
    },
    SegmentationCase {
        prefix: "",
        first: "ba'y",
        second: "",
        suffix: "klama",
    },
    SegmentationCase {
        prefix: "",
        first: "bacy",
        second: "",
        suffix: "klama",
    },
    SegmentationCase {
        prefix: "bácy",
        first: "ba",
        second: "",
        suffix: "",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        second: "",
        suffix: "'ybrá",
    },
    SegmentationCase {
        prefix: "",
        first: "ba'i",
        second: "",
        suffix: "klama",
    },
    SegmentationCase {
        prefix: "",
        first: "bair",
        second: "",
        suffix: "bra",
    },
    SegmentationCase {
        prefix: "",
        first: "lo",
        second: "",
        suffix: "ba'irklama'y",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        second: "",
        suffix: "'",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        second: "",
        suffix: "ii",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        second: "",
        suffix: "ndj",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        second: "",
        suffix: "0a",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        second: "",
        suffix: "mz",
    },
];

const STREAM_CASES: &[SegmentationCase] = &[
    SegmentationCase {
        prefix: "",
        first: "mi ",
        second: "",
        suffix: "zo si",
    },
    SegmentationCase {
        prefix: "zoi gy ",
        first: "x ",
        second: "",
        suffix: "gy",
    },
    SegmentationCase {
        prefix: "",
        first: "mi klama si ",
        second: "",
        suffix: "do cadzu",
    },
    SegmentationCase {
        prefix: "",
        first: "mi klama sa ",
        second: "",
        suffix: "do cadzu",
    },
    SegmentationCase {
        prefix: "",
        first: "mi klama su ",
        second: "",
        suffix: "do cadzu",
    },
    SegmentationCase {
        prefix: "",
        first: "lo",
        second: "bráda",
        suffix: "",
    },
];

#[requires(k > 0)]
#[ensures(true)]
fn decorated_input(
    case: &SegmentationCase,
    k: usize,
    commas: Option<Commas>,
    transcription: Option<Transcription>,
) -> String {
    let input = case.input(k);
    let start = input.rfind(' ').map_or(0, |separator| separator + 1);
    let mut letters = input[start..].chars().collect::<Vec<_>>();
    let insertion = match transcription {
        Some(Transcription::Acute(placement)) => {
            let vowels = letters
                .iter()
                .enumerate()
                .filter_map(|(index, value)| {
                    let acute = match value {
                        'a' => 'á',
                        'e' => 'é',
                        'i' => 'í',
                        'o' => 'ó',
                        'u' => 'ú',
                        _ => return None,
                    };
                    Some((index, acute))
                })
                .collect::<Vec<_>>();
            let (index, acute) = vowels[placement.index(vowels.len())];
            letters[index] = acute;
            None
        }
        Some(Transcription::Breve(placement)) => Some((placement.index(letters.len()), "ĭ")),
        Some(Transcription::Cyrillic(placement)) => Some((placement.index(letters.len()), "аа")),
        None => None,
    };
    let mut decorated = input[..start].to_owned();
    for (index, value) in letters.iter().enumerate() {
        if matches!(commas, Some(Commas::MiddleRun)) && index == letters.len() / 2 {
            decorated.extend(std::iter::repeat_n(',', k));
        }
        if let Some((at, text)) = insertion
            && at == index
        {
            decorated.push_str(text);
        }
        decorated.push(*value);
        if matches!(commas, Some(Commas::AfterEveryLetter))
            && (value.is_alphabetic() || *value == '\'')
        {
            decorated.push(',');
        }
    }
    if matches!(commas, Some(Commas::FinalRun)) {
        decorated.extend(std::iter::repeat_n(',', k));
    }
    decorated
}

#[test]
#[requires(true)]
#[ensures(true)]
fn request_families_keep_converter_insertions_intact() {
    for case in SEGMENTATION_CASES {
        for commas in [
            None,
            Some(Commas::AfterEveryLetter),
            Some(Commas::MiddleRun),
            Some(Commas::FinalRun),
        ] {
            for placement in [Placement::First, Placement::Middle, Placement::Last] {
                for transcription in [
                    Transcription::Acute(placement),
                    Transcription::Breve(placement),
                    Transcription::Cyrillic(placement),
                ] {
                    let input = decorated_input(case, 8, commas, Some(transcription));
                    assert!(input.encode_utf16().count() <= 4000, "{case:?}");
                    match transcription {
                        Transcription::Acute(_) => {
                            assert!(input.contains(['á', 'é', 'í', 'ó', 'ú']))
                        }
                        Transcription::Breve(_) => assert!(input.contains('ĭ')),
                        Transcription::Cyrillic(_) => assert!(input.contains("аа")),
                    }
                }
            }
        }
    }
    for case in STREAM_CASES {
        let input = case.input(8);
        let work = RequestWorkGuard::begin(1 << 24);
        let _ = crate::segment_words_with_modifiers_recovered(&input);
        work.assert_contexts(input.encode_utf16().count() + 1);
    }
}

#[requires(true)]
#[ensures(true)]
fn segment(input: &str) {
    let _ = crate::segment_words_for_display_with_options_and_source_id(
        input,
        &crate::MorphologyOptions::default(),
        None,
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn baseline_flag_probe_revisits_each_suffix() {
    let chars = "lm".repeat(32).chars().collect::<Vec<_>>();
    let index = crate::segment::NucleusIndex::new(&chars);
    let nuclei = index.read(&chars);
    let n = chars.len() as u64;
    let work = RequestWorkGuard::begin(n * (n + 1) * 2);
    for at in 0..chars.len() {
        let _ = syllable_flags_at(nuclei, at, chars.len());
    }
    assert_eq!(
        work.count(RecognizerKind::SyllableFlags, Operation::Evaluate),
        n * (n + 1) / 2
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn baseline_exercises_the_repeated_recognition_scans() {
    for (case, recognizer, operation) in [
        (LO_LM, RecognizerKind::SyllableFlags, Operation::Evaluate),
        (BRA_LM, RecognizerKind::SyllableFlags, Operation::Evaluate),
        (
            LO_BA,
            RecognizerKind::RafsiPrefix,
            Operation::VisitCandidate,
        ),
        (
            EXTENDED_LUJVO,
            RecognizerKind::ExtendedRafsi,
            Operation::VisitCandidate,
        ),
    ] {
        let input = case.input(8);
        let work = RequestWorkGuard::begin(1 << 24);
        segment(&input);
        let repeats = work.count(recognizer, operation);
        assert!(repeats > 0, "{recognizer:?}/{operation:?} on {input:?}");
        work.assert_contexts(1);
        eprintln!("{recognizer:?}/{operation:?} = {repeats} on {input:?}");
    }
    let work = RequestWorkGuard::begin(1 << 16);
    let token = jbotci_interrupt::CancellationToken::never();
    assert!(crate::find_name_rafsi_plan(&EXTENDED_CMEVLA.input(8), &token, |_, _| Some(()))
        .unwrap()
        .is_some());
    assert!(work.count(RecognizerKind::NameDecomposition, Operation::Evaluate) > 0);
}

#[invariant(start <= end && end <= lookahead)]
#[derive(Clone, Copy, Debug)]
struct Bounds {
    start: usize,
    end: usize,
    lookahead: usize,
}

#[invariant(true)]
#[derive(Debug, PartialEq, Eq)]
struct RecognitionResults {
    starts_syllable: bool,
    coda_takes_next: bool,
    coda: Vec<usize>,
    syllable: Vec<usize>,
    consonantal_syllable: Vec<usize>,
    unstressed_syllable: Vec<usize>,
    stressed_syllable: Vec<usize>,
    chain_then_final: bool,
    chain_then_onset: bool,
    stress_tail: bool,
    brivla_head: std::rc::Rc<[usize]>,
    fuhivla_head: std::rc::Rc<[usize]>,
    rafsi_prefix: bool,
    rafsi_exact: bool,
    cmavo: Option<String>,
}

#[requires(bounds.lookahead <= chars.len() && chars.len() == cache.char_count)]
#[ensures(true)]
fn recognition_results(
    chars: &[char],
    bounds: Bounds,
    cache: &mut MorphologyRecognitionCache,
) -> RecognitionResults {
    let start = bounds.start;
    let end = bounds.end;
    let lookahead = bounds.lookahead;
    let index = cache.indexed_nuclei(chars);
    let nuclei = index.read(chars);
    let flags = syllable_flags_at(nuclei, start, lookahead);
    RecognitionResults {
        starts_syllable: flags.starts_any,
        coda_takes_next: flags.coda_before_syllable,
        coda: coda_ends(nuclei, start, end, lookahead),
        syllable: syllable_ends(nuclei, start, end, lookahead),
        consonantal_syllable: consonantal_syllable_ends(nuclei, start, end, lookahead),
        unstressed_syllable: unstressed_syllable_ends_for_fuhivla(nuclei, start, end, lookahead),
        stressed_syllable: stressed_syllable_ends_for_fuhivla(nuclei, start, end, lookahead),
        chain_then_final: consonantal_chain_then_final(nuclei, start, lookahead),
        chain_then_onset: consonantal_chain_then_onset(nuclei, start, end, lookahead),
        stress_tail: stress_tail_through_hyphen(nuclei, start, lookahead),
        brivla_head: brivla_head_ends_until_with_cache(chars, start, end, lookahead, cache),
        fuhivla_head: fuhivla_head_ends_until_with_cache(chars, start, end, lookahead, cache),
        rafsi_prefix: rafsi_string_starts_slice_with_cache(chars, start, lookahead, cache),
        rafsi_exact: rafsi_string_from_with_cache(chars, start, end, lookahead, cache),
        cmavo: parse_cmavo_form_with_lookahead(nuclei, start, end, lookahead),
    }
}

#[requires(true)]
#[ensures(true)]
fn assert_bound_orders(chars: &[char]) {
    let bounds = (0..=chars.len()).flat_map(|lookahead| {
        (0..=lookahead).flat_map(move |end| {
            (0..=end).map(move |start| {
                bityzba::new!(Bounds {
                    start,
                    end,
                    lookahead
                })
            })
        })
    });
    let mut ascending = MorphologyRecognitionCache::new(chars.len());
    let expected = bounds
        .map(|bounds| {
            let mut fresh = MorphologyRecognitionCache::new(chars.len());
            let result = recognition_results(chars, bounds, &mut fresh);
            assert_eq!(
                recognition_results(chars, bounds, &mut ascending),
                result,
                "{chars:?} {bounds:?}"
            );
            (bounds, result)
        })
        .collect::<Vec<_>>();
    let mut descending = MorphologyRecognitionCache::new(chars.len());
    for (bounds, result) in expected.iter().rev() {
        assert_eq!(
            &recognition_results(chars, *bounds, &mut descending),
            result,
            "{chars:?} {bounds:?}"
        );
    }
    for (bounds, result) in expected {
        assert_eq!(
            recognition_results(chars, bounds, &mut descending),
            result,
            "{chars:?} {bounds:?}"
        );
        assert_clipping_and_greedy_bounds(chars, bounds, &result, &mut descending);
    }
}

#[requires(bounds.lookahead <= chars.len() && chars.len() == cache.char_count)]
#[ensures(true)]
fn assert_clipping_and_greedy_bounds(
    chars: &[char],
    bounds: Bounds,
    result: &RecognitionResults,
    cache: &mut MorphologyRecognitionCache,
) {
    let start = bounds.start;
    let end = bounds.end;
    let lookahead = bounds.lookahead;
    let full = recognition_results(
        chars,
        bityzba::new!(Bounds {
            start,
            end: lookahead,
            lookahead
        }),
        cache,
    );
    for (clipped, unclipped) in [
        (result.coda.as_slice(), full.coda.as_slice()),
        (result.syllable.as_slice(), full.syllable.as_slice()),
        (
            result.consonantal_syllable.as_slice(),
            full.consonantal_syllable.as_slice(),
        ),
        (
            result.unstressed_syllable.as_slice(),
            full.unstressed_syllable.as_slice(),
        ),
        (
            result.stressed_syllable.as_slice(),
            full.stressed_syllable.as_slice(),
        ),
        (result.brivla_head.as_ref(), full.brivla_head.as_ref()),
        (result.fuhivla_head.as_ref(), full.fuhivla_head.as_ref()),
    ] {
        assert_eq!(
            clipped,
            &unclipped[..unclipped.partition_point(|at| *at <= end)],
            "{chars:?} {bounds:?}"
        );
    }

    let next = greedy_y_less_rafsi_end(chars, start, lookahead, lookahead, cache);
    if let Some(next) = next {
        assert!(next <= start + 5, "{chars:?} {bounds:?}, next={next}");
        if end >= next {
            assert_eq!(
                result.rafsi_exact,
                rafsi_string_from_with_cache(chars, next, end, lookahead, cache),
                "{chars:?} {bounds:?}, next={next}"
            );
        }
    } else if end > start + 8 {
        assert!(!result.rafsi_exact, "{chars:?} {bounds:?}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn recognition_results_agree_across_query_orders() {
    let alphabet = ['a', 'i', 'b', 'l', 'm', '\'', 'y', ','];
    for len in 0..=4 {
        for mut ordinal in 0..alphabet.len().pow(len) {
            let chars = (0..len)
                .filter_map(|_| {
                    let value = alphabet[ordinal % alphabet.len()];
                    ordinal /= alphabet.len();
                    (value != ',').then_some(value)
                })
                .collect::<Vec<_>>();
            assert_bound_orders(&chars);
        }
    }
    for extra in [
        "bácy",
        "klá",
        "iá",
        "ĭa",
        "0a",
        "ba'i",
        "bairba",
        "ku'arkyklama",
        "ba'lmy'i",
    ] {
        assert_bound_orders(&extra.chars().collect::<Vec<_>>());
    }
}
