use super::*;
use jbotci_morphology::ExtendedRafsiKind;

#[requires(!words.is_empty())]
#[ensures(true)]
fn build_words(mode: JvozbaMode, words: &[&str]) -> Result<JvozbaBuildResult, JvozbaError> {
    let inputs = words
        .iter()
        .map(|word| JvozbaInput::Word((*word).to_owned()))
        .collect::<Vec<_>>();
    build_best_jvozba_detailed(
        mode,
        jbotci_dictionary_data::english(),
        &inputs,
        &CancellationToken::never(),
    )
}

#[test]
#[requires(true)]
#[ensures(true)]
fn an_experimental_mz_joint_reads_back_and_rebuilds_with_y() {
    let dictionary = jbotci_dictionary_data::english();
    let token = CancellationToken::never();
    let read = decompose_lujvo_like(dictionary, "vamzma", &token)
        .unwrap()
        .unwrap();
    assert_eq!(read.source_words, vec!["vamji", "zmadu"]);
    assert_eq!(read.segments.len(), 2);
    assert_eq!(read.segments[0].role, Some(RafsiFormKind::Cvc));
    assert_eq!(read.segments[1].role, Some(RafsiFormKind::Ccv));
    assert_eq!(
        build_words(JvozbaMode::Lujvo, &["vamzma", "klama"])
            .unwrap()
            .word,
        "vamyzmakla"
    );
    assert_eq!(
        build_words(JvozbaMode::Lujvo, &["klama", "vamzma"])
            .unwrap()
            .word,
        "klavamyzma"
    );
}

#[test]
#[requires(true)]
#[ensures(true)]
fn imported_rn_hyphens_follow_the_result_position() {
    let dictionary = jbotci_dictionary_data::english();
    let token = CancellationToken::never();
    for (inputs, expected, pieces) in [
        (
            &["klama", "bairgau"][..],
            "klabaigau",
            &["kla", "bai", "gau"][..],
        ),
        (
            &["klama", "bairgau", "onji"],
            "klabaigasny'onji",
            &["kla", "bai", "gasn", "y'", "onji"],
        ),
        (
            &["bairgau", "klama"],
            "bairgaukla",
            &["bai", "r", "gau", "kla"],
        ),
    ] {
        let built = build_words(JvozbaMode::Lujvo, inputs).unwrap();
        assert_eq!(built.word, expected, "{inputs:?}");
        let read = decompose_lujvo_like(dictionary, &built.word, &token)
            .unwrap()
            .unwrap();
        assert!(
            read.segments
                .iter()
                .map(|part| canonicalize_text(part.segment.phonemes().as_str()))
                .eq(pieces.iter().copied()),
            "{expected}"
        );
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn design_round16_keeps_roles_and_changes_only_the_blocked_joint() {
    for (inputs, expected) in [
        (vec!["se", "klama'ybajra"], "selyklama'ybajra"),
        (vec!["se", "jbobau'ybajra"], "selyjbobau'ybajra"),
        (vec!["se", "velski'y'esku"], "selyvelski'y'esku"),
        (vec!["lefmybaj", "velski'y'esku"], "lefmybajyvelski'y'esku"),
        (vec!["bacybau", "klama'ybajra"], "bacybanyklama'ybajra"),
        (
            vec!["lefmybajr", "banybau", "onji"],
            "lefmybajrybanybany'onji",
        ),
        (
            vec!["lefmybajr", "ierxybau", "onji"],
            "lefmybajryierxybany'onji",
        ),
        (
            vec!["bacybang", "se", "bacybau", "onji"],
            "bacybangyselbacybany'onji",
        ),
        (vec!["lefmybaj", "ba'alto"], "lefmybajyba'alto"),
        (vec!["dutyku'arka", "klama"], "dutyku'arkykla"),
        (vec!["gosymantodi", "klama"], "gosymantodi'ykla"),
        (vec!["cmene", "onji"], "cmeny'onji"),
        (vec!["cmoni", "onji"], "cmony'onji"),
        (vec!["abniienygu'e", "onji"], "abniienygugy'onji"),
        (vec!["brivycme", "onji"], "brivycmeny'onji"),
        (vec!["datkycmo", "onji"], "datkycmony'onji"),
    ] {
        assert_eq!(
            build_words(JvozbaMode::Lujvo, &inputs).unwrap().word,
            expected,
            "{inputs:?}"
        );
    }
    for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
        for head in ["claco'a", "claco'u", "faurnu'o", "faurza'o", "jupnu'o"] {
            assert!(
                build_words(mode, &[head, "iismu"]).is_err(),
                "{mode:?}: {head}"
            );
        }
        for right in ["onji", "spageti"] {
            assert!(build_words(mode, &["co'a", right]).is_err());
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn name_heads_keep_their_b_role_and_added_s_keeps_its_exact_base() {
    let dictionary = jbotci_dictionary_data::english();
    let token = CancellationToken::never();
    for (inputs, expected, parts, head) in [
        (
            vec!["se", "klama'ybajra"],
            "selyklama'ybajr",
            vec!["sel", "y", "klama", "'y", "bajr"],
            "klama",
        ),
        (
            vec!["klama'ybajra", "mlatu"],
            "klama'ybajrylat",
            vec!["klama", "'y", "bajr", "y", "lat"],
            "klama",
        ),
        (
            vec!["se", "jbobau'ybajra"],
            "selyjbobau'ybajr",
            vec!["sel", "y", "jbobau", "'y", "bajr"],
            "jbobau",
        ),
    ] {
        let result = build_words(JvozbaMode::Cmevla, &inputs).unwrap();
        assert_eq!(result.word, expected);
        assert_eq!(
            result
                .segments
                .iter()
                .map(|part| part.text.as_str())
                .collect::<Vec<_>>(),
            parts
        );
        let parsed = decompose_lujvo_like(dictionary, expected, &token)
            .unwrap()
            .unwrap();
        let part = parsed
            .segments
            .iter()
            .find(|part| part.segment.phonemes().as_str() == head)
            .unwrap();
        assert_eq!(
            part.role,
            Some(RafsiFormKind::Extended {
                kind: ExtendedRafsiKind::BrivlaHead
            })
        );
        assert!(
            part.sources
                .iter()
                .any(|source| normalize_lookup_query(source.word) == head)
        );
        for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
            assert!(build_words(mode, &[expected, "klama"]).is_ok());
            assert!(build_words(mode, &["klama", expected]).is_ok());
        }
    }
    let result = build_words(JvozbaMode::Cmevla, &["se", "velski'y'esku"]).unwrap();
    assert_eq!(result.word, "selyvelski'y'eskus");
    assert_eq!(
        result.segments.last().unwrap().kind,
        JvozbaSegmentKind::Hyphen
    );
    assert_eq!(result.segments.last().unwrap().text, "s");
    let base = result.segments[..result.segments.len() - 1]
        .iter()
        .map(|part| part.text.as_str())
        .collect::<String>();
    assert_eq!(base, "selyvelski'y'esku");
    let word = single_bare_word(&base, &token).unwrap().unwrap();
    let parsed = brivla_rafsi_plan_from_word(&word, &token).unwrap().unwrap();
    assert_eq!(parsed.pieces.len(), 3);
    let pinned = [
        JvozbaInput::FixedRafsi("spageti".to_owned()),
        JvozbaInput::FixedRafsi("spagei".to_owned()),
    ];
    assert!(build_best_jvozba_detailed(JvozbaMode::Cmevla, dictionary, &pinned, &token).is_err());
}

#[test]
#[requires(true)]
#[ensures(true)]
fn all_32_pinned_final_borrowing_names_read_and_reuse_the_same_source() {
    let dictionary = jbotci_dictionary_data::english();
    let token = CancellationToken::never();
    for (left, ending) in [
        ("sel", "y"),
        ("klam", "y"),
        ("bajr", "y"),
        ("lefm", "y"),
        ("spageti", "'y"),
        ("ku'ark", "y"),
        ("abniien", "y"),
        ("ierx", "y"),
    ] {
        for (right, source, link) in [
            ("enr", "enri", "'"),
            ("ierx", "ierxi", ""),
            ("ku'ark", "ku'arka", ""),
            ("abniien", "abniiena", "'"),
        ] {
            let inputs = [
                JvozbaInput::FixedRafsi(left.to_owned()),
                JvozbaInput::FixedRafsi(right.to_owned()),
            ];
            let result =
                build_best_jvozba_detailed(JvozbaMode::Cmevla, dictionary, &inputs, &token)
                    .unwrap();
            let expected = format!("{left}{ending}{link}{right}");
            assert_eq!(result.word, expected);
            let parsed = decompose_lujvo_like(dictionary, &expected, &token)
                .unwrap()
                .unwrap();
            assert_eq!(parsed.segments.len(), 3);
            assert_eq!(parsed.segments[0].segment.phonemes().as_str(), left);
            let last = parsed.segments.last().unwrap();
            assert_eq!(last.role, Some(RafsiFormKind::NameFuhivlaStem));
            assert_eq!(last.segment.phonemes().as_str(), right);
            assert_eq!(
                single_word_key(&last.sources).as_ref().map(StoredKey::text),
                Some(source)
            );
            for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
                for words in [[expected.as_str(), "klama"], ["klama", expected.as_str()]] {
                    let reused = build_words(mode, &words).unwrap();
                    let decomp = decompose_lujvo_like(dictionary, &reused.word, &token)
                        .unwrap()
                        .unwrap();
                    assert!(
                        decomp
                            .source_words
                            .iter()
                            .any(|word| normalize_lookup_query(word) == source)
                    );
                }
            }
        }
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn raw_inputs_do_not_offer_an_unknown_borrowing_stem_or_a_short_b_head() {
    let dictionary = jbotci_dictionary_data::english();
    let token = CancellationToken::never();
    let inputs = [
        JvozbaInput::FixedRafsi("spageti".to_owned()),
        JvozbaInput::FixedRafsi("zzzz".to_owned()),
    ];
    assert!(build_best_jvozba_detailed(JvozbaMode::Cmevla, dictionary, &inputs, &token).is_err());
    for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
        let inputs = [
            JvozbaInput::FixedRafsi("du'a".to_owned()),
            JvozbaInput::Word("enri".to_owned()),
        ];
        assert!(build_best_jvozba_detailed(mode, dictionary, &inputs, &token).is_err());
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn kept_short_b_heads_survive_name_reuse_and_a_later_local_switch() {
    let dictionary = jbotci_dictionary_data::english();
    let token = CancellationToken::never();
    for (mode, inputs, expected, head, source) in [
        (
            JvozbaMode::Cmevla,
            &["du'a'y'enri", "klama"][..],
            "du'a'y'enryklam",
            "du'a",
            "dunda",
        ),
        (
            JvozbaMode::Cmevla,
            &["du'a'y'enr", "klama"],
            "du'a'y'enryklam",
            "du'a",
            "dunda",
        ),
        (
            JvozbaMode::Lujvo,
            &["co'a'y'onji", "jbobau", "onji"],
            "co'a'y'onjyjbobany'onji",
            "co'a",
            "co'a",
        ),
    ] {
        let result =
            build_words(mode, inputs).unwrap_or_else(|error| panic!("{inputs:?}: {error}"));
        assert_eq!(result.word, expected, "{inputs:?}");
        assert_eq!(result.segments[1].text, "'y'");
        let read = decompose_lujvo_like(dictionary, &result.word, &token)
            .unwrap()
            .unwrap();
        assert_eq!(read.segments[0].segment.phonemes().as_str(), head);
        assert_eq!(
            read.segments[0].role,
            Some(RafsiFormKind::Extended {
                kind: ExtendedRafsiKind::BrivlaHead,
            })
        );
        assert_eq!(read.segments[0].sources[0].word, source);
    }
}

#[test]
#[requires(true)]
#[ensures(true)]
fn name_continuations_keep_their_exact_extended_parts() {
    let dictionary = jbotci_dictionary_data::english();
    let token = CancellationToken::never();
    for (left, right, expected, parts, source) in [
        (
            "spageti",
            "klama",
            "spageti'yklam",
            vec!["spageti", "'y", "klam"],
            "spageti",
        ),
        (
            "spageti",
            "bajra",
            "spageti'ybaj",
            vec!["spageti", "'y", "baj"],
            "spageti",
        ),
        (
            "dutyku'arka",
            "klama",
            "dutyku'arkyklam",
            vec!["dut", "y", "ku'ark", "y", "klam"],
            "ku'arka",
        ),
        (
            "gosymantodi",
            "klama",
            "gosymantodi'yklam",
            vec!["gos", "y", "mantodi", "'y", "klam"],
            "mantodi",
        ),
    ] {
        let result = build_words(JvozbaMode::Cmevla, &[left, right]).unwrap();
        assert_eq!(result.word, expected);
        assert_eq!(
            single_bare_word(expected, &token).unwrap().unwrap().kind(),
            WordKind::Cmevla
        );
        assert_eq!(
            result
                .segments
                .iter()
                .map(|part| part.text.as_str())
                .collect::<Vec<_>>(),
            parts
        );
        let parsed = decompose_lujvo_like(dictionary, expected, &token)
            .unwrap()
            .unwrap();
        assert_eq!(
            parsed
                .segments
                .iter()
                .map(|part| part.segment.phonemes().as_str())
                .collect::<Vec<_>>(),
            parts
        );
        assert!(
            parsed
                .source_words
                .iter()
                .any(|word| normalize_lookup_query(word) == source)
        );
        for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
            for words in [[expected, "klama"], ["klama", expected]] {
                assert!(build_words(mode, &words).is_ok(), "{mode:?} {words:?}");
            }
        }
    }
}
