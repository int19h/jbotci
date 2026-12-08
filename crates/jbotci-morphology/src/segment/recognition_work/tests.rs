use super::{Operation, RecognizerKind, RequestWorkGuard};
use crate::segment::{
    MorphologyRecognitionCache, cmavo_tail, coda_ends, consonantal_chain_then_final,
    consonantal_chain_then_onset, consonantal_syllable_ends, fresh_brivla_head_ends,
    fresh_cmavo_form, fresh_fuhivla_head_ends, greedy_y_less_rafsi_end,
    rafsi_string_from_with_cache, rafsi_string_starts_slice_with_cache, stress_tail_through_hyphen,
    stressed_syllable_ends_for_fuhivla, syllable_ends, syllable_flags_at,
    unstressed_syllable_ends_for_fuhivla,
};
use crate::segment::{
    fresh_greedy_landing_cursor, fresh_lujvo_part_ranges, fresh_rafsi_string_from,
    fresh_rafsi_string_starts, has_parse_onset_end, heads, lujvo_paths,
    nucleus_has_implicit_stress_uncached, rafsi_prefix, syllable_after_consonantal_chain,
    syllables,
};
use bityzba::{invariant, requires};

/// The input `prefix` + `first`×k + `middle` + `second`×k + `suffix`.
#[invariant(true)]
#[derive(Debug)]
struct SegmentationCase {
    prefix: &'static str,
    first: &'static str,
    middle: &'static str,
    second: &'static str,
    suffix: &'static str,
}

impl SegmentationCase {
    #[requires(true)]
    #[ensures(true)]
    fn input(&self, k: usize) -> String {
        format!(
            "{}{}{}{}{}",
            self.prefix,
            self.first.repeat(k),
            self.middle,
            self.second.repeat(k),
            self.suffix
        )
    }
}

const LO_LM: SegmentationCase = SegmentationCase {
    prefix: "mi klama ",
    first: "lo",
    middle: "",
    second: "lm",
    suffix: "lá",
};
const BRA_LM: SegmentationCase = SegmentationCase {
    prefix: "mi klama bra",
    first: "lm",
    middle: "",
    second: "",
    suffix: "lá",
};
const LO_BA: SegmentationCase = SegmentationCase {
    prefix: "mi klama ",
    first: "lo",
    middle: "",
    second: "ba",
    suffix: "brá",
};
const EXTENDED_LUJVO: SegmentationCase = SegmentationCase {
    prefix: "",
    first: "ku'arky",
    middle: "",
    second: "",
    suffix: "klama",
};
const EXTENDED_CMEVLA: SegmentationCase = SegmentationCase {
    prefix: "",
    first: "ku'arky",
    middle: "",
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
        middle: "",
        second: "",
        suffix: "bt",
    },
    SegmentationCase {
        prefix: "mi klama a",
        first: "'a",
        middle: "",
        second: "",
        suffix: "ba",
    },
    SegmentationCase {
        prefix: "",
        first: "ba'y",
        middle: "",
        second: "",
        suffix: "klama",
    },
    SegmentationCase {
        prefix: "",
        first: "bacy",
        middle: "",
        second: "",
        suffix: "klama",
    },
    SegmentationCase {
        prefix: "bácy",
        first: "ba",
        middle: "",
        second: "",
        suffix: "",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        middle: "",
        second: "",
        suffix: "'ybrá",
    },
    SegmentationCase {
        prefix: "",
        first: "ba'i",
        middle: "",
        second: "",
        suffix: "klama",
    },
    SegmentationCase {
        prefix: "",
        first: "bair",
        middle: "",
        second: "",
        suffix: "bra",
    },
    SegmentationCase {
        prefix: "",
        first: "lo",
        middle: "",
        second: "",
        suffix: "ba'irklama'y",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        middle: "",
        second: "",
        suffix: "'",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        middle: "",
        second: "",
        suffix: "ii",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        middle: "",
        second: "",
        suffix: "ndj",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        middle: "",
        second: "",
        suffix: "0a",
    },
    SegmentationCase {
        prefix: "",
        first: "ba",
        middle: "",
        second: "",
        suffix: "mz",
    },
];

const STREAM_CASES: &[SegmentationCase] = &[
    SegmentationCase {
        prefix: "",
        first: "mi ",
        middle: "",
        second: "",
        suffix: "zo si",
    },
    SegmentationCase {
        prefix: "zoi gy ",
        first: "x ",
        middle: "",
        second: "",
        suffix: "gy",
    },
    SegmentationCase {
        prefix: "",
        first: "mi klama si ",
        middle: "",
        second: "",
        suffix: "do cadzu",
    },
    SegmentationCase {
        prefix: "",
        first: "mi klama sa ",
        middle: "",
        second: "",
        suffix: "do cadzu",
    },
    SegmentationCase {
        prefix: "",
        first: "mi klama su ",
        middle: "",
        second: "",
        suffix: "do cadzu",
    },
    SegmentationCase {
        prefix: "",
        first: "lo",
        middle: "",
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

/// Each forward table and each sub-memo fill records an evaluation for
/// its kind. Most kinds belong to one table, so a table that forgets
/// its record makes its kind read zero here. `SyllableEnds` also
/// counts the direct scan in `segment.rs`. `MemoizedBody` is the sum
/// over the plain maps of the cache. The plain maps have their own
/// test below, one kind for each map.
#[test]
#[requires(true)]
#[ensures(true)]
fn each_memo_kind_records_an_evaluation() {
    let work = RequestWorkGuard::begin(1 << 26);
    segment("mi klama");
    segment("losamklama");
    segment("bacyklama");
    segment("tadyklama");
    segment("tadyklamami");
    // The tail after `y` is no lujvo. The CVCy core query must still run.
    let chars = crate::segment::text_chars("tadyklamax");
    let cache = MorphologyRecognitionCache::new(&chars);
    let _ = crate::segment::starts_with_cvcy_lujvo_chars_with_cache(0, chars.len(), &cache);
    for kind in [
        RecognizerKind::SyllableEnds,
        RecognizerKind::ImplicitStress,
        RecognizerKind::ExplicitStress,
        RecognizerKind::HeadEligibility,
        RecognizerKind::TwoSyllableLookahead,
        RecognizerKind::GreedyRafsi,
        RecognizerKind::CmavoForm,
        RecognizerKind::CvcyCore,
        RecognizerKind::MemoizedBody,
    ] {
        assert!(
            work.count(kind, Operation::Evaluate) > 0,
            "{kind:?} recorded no evaluation"
        );
    }
}

/// Each plain map of the cache records under its own kind. One call to
/// each record method must give a count of one for that kind. A record
/// method that skips its count makes its kind read zero.
#[test]
#[requires(true)]
#[ensures(true)]
fn each_plain_map_records_its_own_kind() {
    use std::rc::Rc;

    let work = RequestWorkGuard::begin(1 << 26);
    let chars = crate::segment::text_chars("klamaklama");
    let cache = MorphologyRecognitionCache::new(&chars);
    let ends: Rc<[usize]> = Rc::from([1usize]);
    cache.record_lujvo_from(0, 5, false, true);
    cache.record_brivla_word(0, 5, true);
    cache.record_lujvo_slice(0, 5, true);
    cache.record_fuhivla_shape_y(0, 5, false, true);
    cache.record_fuhivla_shape(0, 5, true);
    cache.record_fuhivla_head_policy(0, 5, crate::segment::FuhivlaHeadPolicy::Standard, true);
    cache.record_experimental_cgv(0, 5, true);
    cache.record_slinkuhi(0, 5, true);
    cache.record_rafsi_string_from(0, 3, 5, true);
    cache.record_rafsi_string_ending(0, 3, 5, true);
    cache.record_initial_rafsi_ends(0, 5, &ends);
    cache.record_extended_rafsi_ends(0, 5, &ends);
    cache.record_any_extended_rafsi_starts(0, 5, true);
    cache.record_fuhivla_rafsi_base_ends(0, 5, &ends);
    cache.record_stressed_extended_rafsi(0, 3, 5, true);
    cache.record_stressed_extended_rafsi_ends(0, 5, &ends);
    cache.record_stress_tail_reaches_boundary(0, 5, true);
    cache.record_nucleus_is_stressed(0, 3, 5, true);
    cache.record_y_less_rafsi_unstressed(0, 3, 5, true);
    cache.record_cvv_rafsi_unstressed(0, 3, 5, true);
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
        assert_eq!(
            work.count(kind, Operation::Evaluate),
            1,
            "{kind:?} must record one evaluation"
        );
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
fn compound_readers_and_segmenter_reuse_the_whole_spelling() {
    use crate::{
        NameHyphenConstraint, RafsiDomain, RafsiFormKind, RafsiLayout, RafsiPlan,
        RafsiSpellingSession,
    };
    use jbotci_interrupt::CancellationToken;

    let cancellation = CancellationToken::never();
    for k in [8, 32, 128] {
        let brivla = format!("{}klama", "klamy".repeat(k));
        let phonemes = crate::segment::text_chars(&brivla);
        let mut pieces = (0..k)
            .map(|position| {
                bityzba::new!(RafsiLayout {
                    start: 5 * position,
                    body_end: 5 * position + 4,
                    hyphen_end: 5 * position + 5,
                    kind: RafsiFormKind::Long,
                    constraint: NameHyphenConstraint::Generated,
                })
            })
            .collect::<Vec<_>>();
        pieces.push(bityzba::new!(RafsiLayout {
            start: k * 5,
            body_end: phonemes.len(),
            hyphen_end: phonemes.len(),
            kind: RafsiFormKind::FinalGismu,
            constraint: NameHyphenConstraint::Generated,
        }));
        let plan = bityzba::new!(RafsiPlan {
            phonemes: phonemes.as_slice(),
            pieces: pieces.as_slice(),
            domain: RafsiDomain::Brivla,
        });
        let (recognized, owners) = crate::with_recognition_cache_constructions(|| {
            crate::recognize_rafsi_plan(&plan, &cancellation)
                .unwrap()
                .unwrap()
        });
        assert_eq!(recognized.parts().len(), k + 1);
        assert_eq!(owners, [phonemes.clone()]);

        let (parts, owners) = crate::with_recognition_cache_constructions(|| {
            crate::parse_lujvo_word_parts(&brivla).unwrap()
        });
        assert_eq!(parts.len(), 2 * k + 1);
        assert_eq!(owners, [phonemes.clone()]);

        let (word, owners) = crate::with_recognition_cache_constructions(|| {
            crate::lujvo::single_bare_word(&brivla, &cancellation)
                .unwrap()
                .unwrap()
        });
        assert_eq!(word.kind(), crate::WordKind::Lujvo);
        assert_eq!(owners, [phonemes]);

        let name = format!("{}klam", "bacy".repeat(k));
        let (found, owners) = crate::with_recognition_cache_constructions(|| {
            let recognition = RafsiSpellingSession::new(&cancellation);
            let word = recognition.single_bare_word(&name).unwrap().unwrap();
            assert_eq!(word.kind(), crate::WordKind::Cmevla);
            recognition.find_name_plan(&name, |_, _| Some(())).unwrap()
        });
        assert!(found.is_some());
        assert_eq!(owners, [crate::segment::text_chars(&name)]);
        eprintln!(
            "k={k} supported construction, brivla segmentation, lujvo parts, and name owners=1 each"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn bacy_name_reader_visits_each_complete_partition_once() {
    for k in [8, 16, 32, 64, 128] {
        let spelling = format!("{}klam", "bacy".repeat(k));
        let length = spelling.len() as u64;
        let work = RequestWorkGuard::begin(32 * length * length);
        let token = jbotci_interrupt::CancellationToken::never();
        let mut finals = vec![false; k + 1];
        let mut complete = 0;
        let accepted = crate::find_name_rafsi_plan(&spelling, &token, |plan, _| {
            let (final_piece, prefix) = plan.pieces.split_last().unwrap();
            assert_eq!(final_piece.start, 4 * prefix.len());
            for (index, piece) in prefix.iter().enumerate() {
                let start = 4 * index;
                assert_eq!(piece.start, start);
                assert_eq!(piece.body_end, start + 3);
                assert_eq!(piece.hyphen_end, start + 4);
                assert_eq!(piece.kind, crate::RafsiFormKind::Cvc);
            }
            assert!(!std::mem::replace(&mut finals[prefix.len()], true));
            complete += 1;
            None::<()>
        })
        .unwrap();
        let visits = work.count(RecognizerKind::NameDecomposition, Operation::Evaluate);
        let proposals = work.count(RecognizerKind::NameDecomposition, Operation::VisitCandidate);
        assert_eq!(accepted, None);
        assert!(complete <= k);
        assert!(visits > 0 && visits <= length);
        assert!(proposals <= 8 * (k as u64 + 1));
        eprintln!("k={k} visits={visits} proposals={proposals} complete={complete}");
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn lujvo_witnesses_keep_part_order_and_subtree_failures() {
    for text in [
        "bácybla",
        "bácyblá",
        "gaskyxaspinigle",
        "ku'arkyku'arkyklama",
        "ku'arkyku'arkyklam",
        "ba'irklama'y",
        "klama'ybra",
    ] {
        let chars = text.chars().collect::<Vec<_>>();
        let selected = MorphologyRecognitionCache::new(&chars);
        let original = MorphologyRecognitionCache::new(&chars);
        for end in 0..=chars.len() {
            for start in 0..=end {
                let seed = Some(crate::segment::LujvoParseFailure::new(
                    start,
                    crate::LujvoParseExpectation::InitialOrStandaloneFinalRafsi,
                ));
                for before in [None, seed] {
                    let mut expected_failure = before;
                    let expected = fresh_lujvo_part_ranges(
                        start,
                        end,
                        false,
                        &mut expected_failure,
                        &original,
                    );
                    let mut failure = before;
                    let actual = lujvo_paths::analyze(&selected, start, end, &mut failure);
                    assert_eq!(actual, expected, "{text:?} {start}..{end}");
                    assert_eq!(failure, expected_failure, "{text:?} {start}..{end}");
                }
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn extended_rafsi_requests_share_head_continuations() {
    for k in [8, 16, 32] {
        let input = EXTENDED_LUJVO.input(k);
        let length = input.encode_utf16().count() as u64;
        let work = RequestWorkGuard::begin(1 << 25);
        segment(&input);
        let head_states = work.count(RecognizerKind::HeadTail, Operation::Evaluate);
        let candidate_ends = work.count(RecognizerKind::ExtendedRafsi, Operation::VisitCandidate);
        assert!(head_states > 0 && head_states <= 10 * (length + 1).pow(2));
        assert!(candidate_ends > 0 && candidate_ends <= 4 * length * (length + 1));
        work.assert_contexts(1);
        eprintln!(
            "extended lujvo k={k} length={length} head states={head_states} candidate ends={candidate_ends}"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn rafsi_prefix_probes_stay_bounded_per_reached_start() {
    for case in [LO_LM, LO_BA] {
        for k in [8, 16, 32, 64, 128] {
            let input = case.input(k);
            let char_count = input.encode_utf16().count() as u64;
            let work = RequestWorkGuard::begin(1024 * (char_count + 1).pow(2));
            segment(&input);
            let states = work.count(RecognizerKind::RafsiPrefix, Operation::Evaluate);
            let probes = work.count(RecognizerKind::RafsiPrefix, Operation::VisitCandidate);
            let edges = work.count(RecognizerKind::RafsiPrefix, Operation::Follow);
            assert!(states > 0 && probes > 0);
            assert!(probes <= 8 * states && edges <= states);
            work.assert_contexts(1);
            eprintln!(
                "k={k} length={char_count} rafsi prefix states={states} probes={probes} edges={edges}"
            );
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn greedy_landings_share_each_successor_at_a_fixed_end() {
    for k in [8, 16, 32, 64, 128] {
        let chars = format!("{}bra", "ba'ir".repeat(k))
            .chars()
            .collect::<Vec<_>>();
        let cache = MorphologyRecognitionCache::new(&chars);
        let end = chars.len();
        let positions = (end + 1) as u64;
        let work = RequestWorkGuard::begin(2048 * positions);
        for start in 0..=end {
            let _ = rafsi_prefix::landing(&cache, start, end, end);
        }
        assert_eq!(
            work.count(RecognizerKind::GreedyRafsiLanding, Operation::Evaluate),
            positions
        );
        assert!(work.count(RecognizerKind::GreedyRafsiLanding, Operation::Follow) < positions);
        assert!(work.count(RecognizerKind::GreedyRafsi, Operation::Evaluate) < positions);
        let cold = work.total();
        for start in (0..=end).rev().chain(0..=end) {
            let _ = rafsi_prefix::landing(&cache, start, end, end);
        }
        assert_eq!(work.total(), cold);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn baseline_flag_probe_revisits_each_suffix() {
    let chars = "lm".repeat(32).chars().collect::<Vec<_>>();
    let index = crate::segment::NucleusIndex::new(&chars);
    let nuclei = index.read();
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
fn flags_share_a_linear_number_of_states_at_fixed_lookahead() {
    for k in [8, 16, 32, 64, 128] {
        let chars = "lm".repeat(k).chars().collect::<Vec<_>>();
        let cache = MorphologyRecognitionCache::new(&chars);
        let n = chars.len() as u64;
        let work = RequestWorkGuard::begin(256 * n);
        for at in 0..chars.len() {
            let _ = syllables::flags(&cache, at, chars.len());
        }
        assert_eq!(
            work.count(RecognizerKind::SyllableFlags, Operation::Evaluate),
            n
        );
        assert_eq!(
            work.count(RecognizerKind::SyllableFlags, Operation::Follow),
            n - 1
        );
        let cold = work.total();
        for at in (0..chars.len()).rev().chain(0..chars.len()) {
            let _ = syllables::flags(&cache, at, chars.len());
        }
        assert_eq!(work.total(), cold);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn chain_and_stress_tails_share_states_across_starts() {
    for k in [8, 16, 32, 64, 128] {
        let chars = format!("{}'yla", "lm".repeat(k))
            .chars()
            .collect::<Vec<_>>();
        let cache = MorphologyRecognitionCache::new(&chars);
        let end = chars.len();
        let positions = (end + 1) as u64;
        let work = RequestWorkGuard::begin(2048 * positions);
        let cold_then_warm = |at| {
            for terminal in [
                syllables::ChainTerminal::FinalSyllable,
                syllables::ChainTerminal::OnsetAtEnd,
                syllables::ChainTerminal::VowelSyllable,
            ] {
                let _ = syllables::chain(&cache, at, end, end, terminal);
            }
            let _ =
                syllables::stress_tail(&cache, at, end, syllables::StressTerminal::WordBoundary);
            let _ = syllables::stress_tail(&cache, at, end, syllables::StressTerminal::Hyphen);
        };
        for at in 0..=end {
            cold_then_warm(at);
        }
        assert_eq!(
            work.count(RecognizerKind::ConsonantalChain, Operation::Evaluate),
            3 * positions
        );
        assert!(work.count(RecognizerKind::ConsonantalChain, Operation::Follow) <= 3 * positions);
        for tail in [
            RecognizerKind::NucleusStressTail,
            RecognizerKind::HyphenStressTail,
        ] {
            assert_eq!(work.count(tail, Operation::Evaluate), positions);
            assert!(work.count(tail, Operation::Follow) <= 2 * positions);
        }
        assert!(work.count(RecognizerKind::SyllableEnds, Operation::Evaluate) <= positions);
        work.assert_contexts(1);
        let cold = work.total();
        for at in (0..=end).rev().chain(0..=end) {
            cold_then_warm(at);
        }
        assert_eq!(work.total(), cold);
    }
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
    assert!(
        crate::find_name_rafsi_plan(&EXTENDED_CMEVLA.input(8), &token, |_, _| Some(()))
            .unwrap()
            .is_some()
    );
    assert!(work.count(RecognizerKind::NameDecomposition, Operation::Evaluate) > 0);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn terminal_coda_uses_the_lookahead_pause() {
    let chars = ['r', 'm', 'k'];
    let cache = MorphologyRecognitionCache::new(&chars);
    for (end, expected) in [(2, None), (3, Some(3))] {
        let fresh = consonantal_syllable_ends(cache.nuclei(), 0, end, 3);
        let cached = syllables::consonantal_successor(&cache, 0, end, 3);
        assert_eq!(cached, expected);
        assert!(cached.into_iter().eq(fresh));
        assert_eq!(
            syllables::flags(&cache, 0, 3),
            syllable_flags_at(cache.nuclei(), 0, 3)
        );
    }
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
    coda_before_syllable: bool,
    has_nonempty_coda: bool,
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

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn assert_shape_and_selected_nuclei(cache: &MorphologyRecognitionCache, start: usize, end: usize) {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    let selected_nuclei = cache.selected_nuclei();
    assert_eq!(
        selected_nuclei.has_two(start, end),
        crate::segment::fresh_has_two_vocalic_nuclei(nuclei, start, end),
        "{chars:?} {start}..{end}",
    );
    assert!(
        selected_nuclei.stressable_ends(start, end).eq(
            crate::segment::fresh_cvcy_stressable_nucleus_ends(nuclei, start, end)
        ),
        "{chars:?} {start}..{end}",
    );
    assert_eq!(
        super::super::word_shape::blocks(cache, start, end),
        super::super::blocks_word_shape(nuclei.slice(start, end)),
        "{chars:?} {start}..{end}",
    );
}

#[requires(bounds.lookahead <= chars.len() && chars.len() == cache.char_count())]
#[ensures(true)]
fn recognition_results(
    chars: &[char],
    bounds: Bounds,
    cache: &MorphologyRecognitionCache,
) -> RecognitionResults {
    let start = bounds.start;
    let end = bounds.end;
    let lookahead = bounds.lookahead;
    let nuclei = cache.nuclei();
    assert_shape_and_selected_nuclei(cache, start, end);
    let flags = syllable_flags_at(nuclei, start, lookahead);
    let actual = syllables::flags(cache, start, lookahead);
    assert_eq!(flags, actual, "{chars:?} {bounds:?}");
    let ranges = cache.ranges();
    let slice = &chars[start..end];
    assert_eq!(
        ranges.y_count(start, end),
        slice
            .iter()
            .filter(|&&value| crate::segment::is_y(value))
            .count()
    );
    assert_eq!(
        ranges.has_stress(start, end),
        crate::segment::syllable_has_explicit_stress(chars, start, end)
    );
    assert_eq!(
        ranges.has_consonant(start, end),
        slice.iter().copied().any(crate::segment::is_consonant)
    );
    assert_eq!(
        ranges.has_consonant_pair(start, end),
        crate::segment::has_consonant_cluster(slice)
    );
    assert_eq!(
        ranges.allows_lujvo(start, end),
        slice.iter().copied().all(crate::segment::is_lujvo_char)
    );
    assert_eq!(
        ranges.first_hyphen(start, end),
        (start..end).find(|&at| crate::segment::is_rafsi_hyphen_start(chars, at))
    );
    assert_cmavo_witness(cache, start, end, lookahead);
    let result = RecognitionResults {
        starts_syllable: flags.starts_any,
        coda_before_syllable: flags.coda_before_syllable,
        has_nonempty_coda: flags.has_nonempty_coda,
        coda: coda_ends(nuclei, start, end, lookahead),
        syllable: syllable_ends(nuclei, start, end, lookahead),
        consonantal_syllable: consonantal_syllable_ends(nuclei, start, end, lookahead),
        unstressed_syllable: unstressed_syllable_ends_for_fuhivla(nuclei, start, end, lookahead),
        stressed_syllable: stressed_syllable_ends_for_fuhivla(nuclei, start, end, lookahead),
        chain_then_final: consonantal_chain_then_final(nuclei, start, lookahead),
        chain_then_onset: consonantal_chain_then_onset(nuclei, start, end, lookahead),
        stress_tail: stress_tail_through_hyphen(nuclei, start, lookahead),
        brivla_head: fresh_brivla_head_ends(start, end, lookahead, cache),
        fuhivla_head: fresh_fuhivla_head_ends(start, end, lookahead, cache),
        rafsi_prefix: rafsi_string_starts_slice_with_cache(start, lookahead, cache),
        rafsi_exact: rafsi_string_from_with_cache(start, end, lookahead, cache),
        cmavo: fresh_cmavo_form(cache, start, end, lookahead),
    };
    for (kind, reference) in [
        (syllables::SyllableKind::Vowel, &result.syllable),
        (
            syllables::SyllableKind::Unstressed,
            &result.unstressed_syllable,
        ),
        (syllables::SyllableKind::Stressed, &result.stressed_syllable),
    ] {
        assert!(
            syllables::ends(cache, start, end, lookahead, kind)
                .iter()
                .eq(reference.iter().copied()),
            "{chars:?} {bounds:?} {kind:?}: {reference:?}"
        );
    }
    assert!(
        syllables::consonantal_successor(cache, start, end, lookahead)
            .into_iter()
            .eq(result.consonantal_syllable.iter().copied())
    );
    assert_eq!(
        syllables::chain(
            cache,
            start,
            lookahead,
            lookahead,
            syllables::ChainTerminal::FinalSyllable
        ),
        result.chain_then_final
    );
    assert_eq!(
        syllables::chain(
            cache,
            start,
            end,
            lookahead,
            syllables::ChainTerminal::OnsetAtEnd
        ),
        result.chain_then_onset
    );
    assert_eq!(
        syllables::chain(
            cache,
            start,
            lookahead,
            lookahead,
            syllables::ChainTerminal::VowelSyllable
        ),
        syllable_after_consonantal_chain(nuclei, start, lookahead)
    );
    assert_eq!(
        syllables::stress_tail(cache, start, lookahead, syllables::StressTerminal::Hyphen),
        result.stress_tail
    );
    assert_eq!(
        syllables::stress_tail(
            cache,
            start,
            lookahead,
            syllables::StressTerminal::WordBoundary
        ),
        nucleus_has_implicit_stress_uncached(start, lookahead, cache)
    );
    assert_head_folds(cache, bounds, &result);
    assert_eq!(
        result.rafsi_prefix,
        fresh_rafsi_string_starts(start, lookahead, cache),
        "{chars:?} {bounds:?}"
    );
    assert_eq!(
        result.rafsi_prefix,
        (start + 1..=lookahead).any(|cap| fresh_rafsi_string_from(start, cap, lookahead, cache)),
        "{chars:?} {bounds:?}"
    );
    assert_eq!(
        result.rafsi_exact,
        fresh_rafsi_string_from(start, end, lookahead, cache),
        "{chars:?} {bounds:?}"
    );
    assert_eq!(
        rafsi_prefix::landing(cache, start, end, lookahead),
        fresh_greedy_landing_cursor(start, end, lookahead, cache),
        "{chars:?} {bounds:?}"
    );
    result
}

#[requires(bounds.lookahead <= cache.char_count())]
#[ensures(true)]
fn assert_head_folds(
    cache: &MorphologyRecognitionCache,
    bounds: Bounds,
    reference: &RecognitionResults,
) {
    use heads::{HeadKind, HeadTailKind};
    let start = bounds.start;
    let end = bounds.end;
    let limit = bounds.lookahead;
    let nuclei = cache.nuclei();
    let chars = cache.chars();
    for (kind, endpoints) in [
        (HeadKind::Brivla, &reference.brivla_head),
        (HeadKind::Fuhivla, &reference.fuhivla_head),
    ] {
        assert_eq!(
            heads::accepts(cache, start, end, limit, kind, HeadTailKind::ExactEnd),
            endpoints.contains(&end),
            "{chars:?} {bounds:?} {kind:?}"
        );
        if end == limit {
            let final_core = endpoints.iter().copied().any(|at| {
                stressed_syllable_ends_for_fuhivla(nuclei, at, end, limit)
                    .into_iter()
                    .any(|next| consonantal_chain_then_final(nuclei, next, end))
            });
            assert_eq!(
                heads::accepts(cache, start, end, limit, kind, HeadTailKind::FuhivlaCore),
                final_core,
                "{chars:?} {bounds:?} {kind:?}"
            );
        }
    }
    let b = reference.brivla_head.iter().copied().any(|at| {
        at < end && stressed_syllable_ends_for_fuhivla(nuclei, at, end, limit).contains(&end)
    });
    let f = reference.fuhivla_head.iter().copied().any(|at| {
        at < end
            && stressed_syllable_ends_for_fuhivla(nuclei, at, end, limit)
                .into_iter()
                .any(|next| consonantal_chain_then_onset(nuclei, next, end, limit))
    });
    let base = reference.fuhivla_head.iter().copied().any(|at| {
        start < at
            && at < end
            && chars.get(at) != Some(&'\'')
            && has_parse_onset_end(nuclei, at, end)
    });
    for (kind, tail, matching) in [
        (HeadKind::Brivla, HeadTailKind::StressedBrivlaRafsi, b),
        (HeadKind::Fuhivla, HeadTailKind::StressedFuhivlaRafsi, f),
        (HeadKind::Fuhivla, HeadTailKind::FuhivlaBaseOnset, base),
    ] {
        assert_eq!(
            heads::accepts(cache, start, end, limit, kind, tail),
            matching,
            "{chars:?} {bounds:?} {tail:?}"
        );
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
    let ascending = MorphologyRecognitionCache::new(chars);
    let expected = bounds
        .map(|bounds| {
            let fresh = MorphologyRecognitionCache::new(chars);
            let result = recognition_results(chars, bounds, &fresh);
            assert_eq!(
                recognition_results(chars, bounds, &ascending),
                result,
                "{chars:?} {bounds:?}"
            );
            (bounds, result)
        })
        .collect::<Vec<_>>();
    let descending = MorphologyRecognitionCache::new(chars);
    for (bounds, result) in expected.iter().rev() {
        assert_eq!(
            &recognition_results(chars, *bounds, &descending),
            result,
            "{chars:?} {bounds:?}"
        );
    }
    for (bounds, result) in expected {
        assert_eq!(
            recognition_results(chars, bounds, &descending),
            result,
            "{chars:?} {bounds:?}"
        );
        assert_clipping_and_greedy_bounds(chars, bounds, &result, &descending);
    }
}

#[requires(bounds.lookahead <= chars.len() && chars.len() == cache.char_count())]
#[ensures(true)]
fn assert_clipping_and_greedy_bounds(
    chars: &[char],
    bounds: Bounds,
    result: &RecognitionResults,
    cache: &MorphologyRecognitionCache,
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

    let next = greedy_y_less_rafsi_end(start, lookahead, lookahead, cache);
    if let Some(next) = next {
        assert!(next <= start + 5, "{chars:?} {bounds:?}, next={next}");
        if end >= next {
            assert_eq!(
                result.rafsi_exact,
                rafsi_string_from_with_cache(next, end, lookahead, cache),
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
    // The cmavo form reads stripped letters. Shape and nucleus queries also
    // accept a raw view with commas.
    for text in ["an,d,j", "ba,0,a", "ba,ii", "ba,da,ĭ", "ba'i,iá"] {
        let chars = text.chars().collect::<Vec<_>>();
        let cache = MorphologyRecognitionCache::new(&chars);
        for end in 0..=chars.len() {
            for start in 0..=end {
                assert_shape_and_selected_nuclei(&cache, start, end);
            }
        }
    }
    for text in ["rmk", "amk", "armk", "rma", "rmkla", "bazse"] {
        assert_bound_orders(&text.chars().collect::<Vec<_>>());
    }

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
        "baktalboi",
        "ba'irba'irbla",
        "ba'irklama'y",
    ] {
        assert_bound_orders(&extra.chars().collect::<Vec<_>>());
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn cmavo_tails_share_scalar_states_across_starts() {
    for k in [8, 16, 32, 64, 128] {
        for suffix in ["bt", "ba"] {
            let chars = format!("a{}{suffix}", "'a".repeat(k))
                .chars()
                .collect::<Vec<_>>();
            let limit = chars.len();
            let cache = MorphologyRecognitionCache::new(&chars);
            let work = RequestWorkGuard::begin(512 * (limit as u64 + 1));
            for start in 0..=limit {
                let _ = cmavo_tail::form(&cache, start, limit, limit);
            }
            let states = work.count(RecognizerKind::CmavoTail, Operation::Evaluate);
            let edges = work.count(RecognizerKind::CmavoTail, Operation::Follow);
            assert!(
                states > 0 && states <= limit as u64 + 1,
                "{k}, {suffix}: {states}"
            );
            assert!(edges <= 2 * states, "{k}, {suffix}: {edges}");
            assert_eq!(work.count(RecognizerKind::Emission, Operation::Emit), 0);
            let total = work.total();
            for start in (0..=limit).rev().chain(0..=limit) {
                let _ = cmavo_tail::form(&cache, start, limit, limit);
            }
            assert_eq!(work.total(), total);
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn whole_and_prefix_post_word_keep_separate_pause_rules() {
    use crate::segment::word_continuations::{Query, WordMode, recognize};

    let chars = ['a', ' ', 'b', 'a'];
    let end = chars.len();
    for modes in [
        [WordMode::Prefix, WordMode::Whole],
        [WordMode::Whole, WordMode::Prefix],
    ] {
        let cache = MorphologyRecognitionCache::new(&chars);
        for mode in modes.into_iter().cycle().take(4) {
            assert_eq!(
                recognize(&cache, Query::post_word(1, end, mode)),
                mode == WordMode::Prefix
            );
        }
    }
}

#[requires(start <= end && end <= limit && limit <= cache.char_count())]
#[ensures(true)]
fn assert_cmavo_witness(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
    limit: usize,
) {
    let fresh = fresh_cmavo_form(cache, start, end, limit);
    let witness = cmavo_tail::form(cache, start, end, limit);
    assert_eq!(
        witness.as_ref().map(|witness| witness.canonical_len()),
        fresh
            .as_deref()
            .map(|text| crate::canonical_text_chars(text).count()),
    );
    assert_eq!(witness.map(|witness| witness.render()), fresh);
}

#[test]
#[requires(true)]
#[ensures(true)]
fn bounded_endpoint_views_keep_one_payload_through_cancel_and_drop() {
    use crate::segment::recognition_payload::live;
    use jbotci_interrupt::CancellationSource;

    let chars = crate::segment::text_chars("klamymabla");
    let end = chars.len();
    let start_payload = live();
    for cancel in [true, false] {
        let source = CancellationSource::new();
        let cache = MorphologyRecognitionCache::with_cancellation(&chars, source.token());
        let _ = syllables::ends(&cache, 0, end, end, syllables::SyllableKind::Vowel);
        let cold = live();
        assert!(cold.endpoint_slots > start_payload.endpoint_slots);
        for cap in (0..=end).rev() {
            let _ = syllables::ends(&cache, 0, cap, end, syllables::SyllableKind::Vowel)
                .iter()
                .count();
        }
        assert_eq!(live(), cold);
        if cancel {
            source.cancel();
            let _ = syllables::ends(&cache, 1, end, end, syllables::SyllableKind::Vowel);
            assert_eq!(live(), cold);
        }
    }
    assert_eq!(live(), start_payload);
}

mod matrix;
