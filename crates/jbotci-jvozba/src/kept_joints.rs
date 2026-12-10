//! A kept form can change only after its own full-context joint is blocked.

use super::*;
use jbotci_morphology::{
    JointDecisionData, score_rafsi_plan, select_better_candidate, visit_rafsi_realizations,
};

#[invariant(used <= limit)]
struct WorkBudget {
    used: u64,
    limit: u64,
    spelling_limit: usize,
}

impl WorkBudget {
    #[requires(true)]
    #[ensures(ret.is_err() || self.used >= old(self.used))]
    fn charge(&mut self, pieces: usize, spelling_letters: usize) -> Result<(), JvozbaError> {
        if spelling_letters > self.spelling_limit {
            return Err(JvozbaError::TooMuchWork {
                measure: JvozbaWorkMeasure::SpellingLetters,
                amount: spelling_letters as u64,
                limit: self.spelling_limit as u64,
            });
        }
        let amount = self.used.checked_add(pieces as u64);
        let Some(amount) = amount.filter(|amount| *amount <= self.limit) else {
            return Err(JvozbaError::TooMuchWork {
                measure: JvozbaWorkMeasure::Placements,
                amount: amount.unwrap_or(u64::MAX),
                limit: self.limit,
            });
        };
        *self = new!(WorkBudget {
            used: amount,
            limit: self.limit,
            spelling_limit: self.spelling_limit,
        });
        Ok(())
    }
}

/// The constructor is private to the full-context diagnosis below.
#[invariant(*contexts > 0)]
struct BlockedKeptJoint {
    index: usize,
    contexts: usize,
}

#[invariant(true)]
#[derive(Default)]
struct JointObservations {
    blocked: usize,
    joined: bool,
    context_failure: bool,
}

#[requires(choices.len() == inputs.len())]
#[ensures(true)]
fn find_blocked_kept_joints(
    mode: JvozbaMode,
    dictionary: &Dictionary<'_>,
    inputs: &[ExpandedInput<'_>],
    choices: &[Vec<LujvoBuildPart>],
    changed: &std::collections::BTreeSet<usize>,
    budget: &mut WorkBudget,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<Vec<BlockedKeptJoint>, JvozbaError> {
    let cancellation = recognition.cancellation();
    let mut observations = (0..inputs.len())
        .map(|_| JointObservations::default())
        .collect::<Vec<_>>();
    {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "jvozba.diagnosis",
        ));
        visit_rafsi_realizations(mode.into(), choices, cancellation, |plan, selected| {
            let added_s = mode == JvozbaMode::Cmevla && plan.domain == RafsiDomain::Brivla;
            budget.charge(
                inputs.len(),
                plan.phonemes.len().saturating_add(usize::from(added_s)),
            )?;
            if !inputs.iter().zip(selected).all(|(input, selection)| {
                form_names_input(
                    dictionary,
                    input,
                    selection.kind,
                    selection.candidate.as_text(),
                )
            }) {
                // A source failure cannot authorize a change at any joint.
                return Ok(());
            }
            let session = recognition.for_plan(plan.phonemes);
            for (index, input) in inputs
                .iter()
                .enumerate()
                .take(inputs.len().saturating_sub(1))
            {
                let ExpandedInput::FinalPart(part) = input else {
                    continue;
                };
                if changed.contains(&index)
                    || part.source.is_none()
                    || !matches!(part.kind, FinalPartKind::Rafsi | FinalPartKind::NameRafsi)
                {
                    continue;
                }
                let observation = &mut observations[index];
                match plan
                    .diagnose_joint(index, &session)
                    .map_err(|_| JvozbaError::Interrupted)?
                    .as_data()
                {
                    data!(JointDecision::Joined { .. }) => observation.joined = true,
                    data!(JointDecision::Blocked { .. }) => observation.blocked += 1,
                    data!(JointDecision::ContextFailure { .. }) => {
                        observation.context_failure = true;
                    }
                }
            }
            Ok::<_, JvozbaError>(())
        })?;
    }
    Ok(observations
        .into_iter()
        .enumerate()
        .filter_map(|(index, observation)| {
            // A context failure leaves the local joint undecided. Only
            // a proved local block across the full set allows a switch.
            (observation.blocked > 0 && !observation.joined && !observation.context_failure).then(
                || {
                    new!(BlockedKeptJoint {
                        index,
                        contexts: observation.blocked
                    })
                },
            )
        })
        .collect())
}

#[requires(choices.len() == inputs.len())]
#[ensures(true)]
fn evaluate_candidates(
    mode: JvozbaMode,
    dictionary: &Dictionary<'_>,
    inputs: &[ExpandedInput<'_>],
    choices: &[Vec<LujvoBuildPart>],
    budget: &mut WorkBudget,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<Option<jbotci_morphology::LujvoCandidate>, JvozbaError> {
    let cancellation = recognition.cancellation();
    let mut best = None;
    visit_rafsi_realizations(mode.into(), choices, cancellation, |plan, _| {
        let added_s = mode == JvozbaMode::Cmevla && plan.domain == RafsiDomain::Brivla;
        budget.charge(
            inputs.len(),
            plan.phonemes.len().saturating_add(usize::from(added_s)),
        )?;
        let Some(recognized) = recognition
            .recognize_plan(plan)
            .map_err(|_| JvozbaError::Interrupted)?
        else {
            return Ok(());
        };
        if !sources_match(dictionary, inputs, &recognized) {
            return Ok(());
        }
        if mode == JvozbaMode::Cmevla
            && plan.domain == RafsiDomain::Brivla
            && !recognized
                .accepts_added_s(cancellation)
                .map_err(|_| JvozbaError::Interrupted)?
        {
            return Ok(());
        }
        best = Some(select_better_candidate(
            mode.into(),
            best.take(),
            score_rafsi_plan(&recognized),
        ));
        Ok::<_, JvozbaError>(())
    })?;
    Ok(best)
}

#[requires(choices.len() == inputs.len())]
#[ensures(true)]
pub(super) fn search_with_local_switches(
    mode: JvozbaMode,
    dictionary: &Dictionary<'_>,
    inputs: &[ExpandedInput<'_>],
    choices: &[Vec<LujvoBuildPart>],
    limits: JvozbaBuildLimits,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<Option<jbotci_morphology::LujvoCandidate>, JvozbaError> {
    let mut budget = new!(WorkBudget {
        used: 0,
        limit: limits.max_placements,
        spelling_limit: limits.max_spelling_letters,
    });
    search_context(
        mode,
        dictionary,
        inputs,
        choices,
        limits,
        &std::collections::BTreeSet::new(),
        &mut budget,
        &mut std::collections::HashSet::new(),
        recognition,
    )
}

#[requires(choices.len() == inputs.len())]
#[ensures(true)]
fn search_context(
    mode: JvozbaMode,
    dictionary: &Dictionary<'_>,
    inputs: &[ExpandedInput<'_>],
    choices: &[Vec<LujvoBuildPart>],
    limits: JvozbaBuildLimits,
    changed: &std::collections::BTreeSet<usize>,
    budget: &mut WorkBudget,
    visited: &mut std::collections::HashSet<Vec<Vec<LujvoBuildPart>>>,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<Option<jbotci_morphology::LujvoCandidate>, JvozbaError> {
    // A switch replaces a kept form with a different offered form. The
    // vector therefore also determines which positions have switched.
    if !visited.insert(choices.to_vec()) {
        return Ok(None);
    }
    check_spelling_limit(choices, limits)?;
    // Scope the evaluator or retry stage strictly around candidate evaluation
    // so downstream diagnosis and recursive retries never inherit the guard.
    let candidate = {
        let stage_name = if changed.is_empty() {
            "jvozba.evaluate"
        } else {
            "jvozba.search"
        };
        let _stage =
            jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(stage_name));
        evaluate_candidates(mode, dictionary, inputs, choices, budget, recognition)?
    };
    if let Some(candidate) = candidate {
        return Ok(Some(candidate));
    }
    let blocked = find_blocked_kept_joints(
        mode,
        dictionary,
        inputs,
        choices,
        changed,
        budget,
        recognition,
    )?;
    let mut best = None;
    for evidence in blocked {
        let ExpandedInput::FinalPart(part) = &inputs[evidence.index] else {
            unreachable!("only an eligible final part has a blocked-joint certificate")
        };
        let source = part.source.expect("an eligible kept part has a source");
        let entry = dictionary.entry_for_index(source).expect("resolved source");
        let alternatives = candidate_list_for_entry(mode, dictionary, false, source, entry)?;
        for alternative in alternatives {
            if choices[evidence.index]
                .iter()
                .any(|kept| kept.as_text() == alternative.as_text())
            {
                continue;
            }
            let mut next_choices = choices.to_vec();
            next_choices[evidence.index] = vec![alternative];
            // Regenerate positional hyphens from the new layout. Existing
            // y-family prescriptions stay on their own pieces.
            let mut next_changed = changed.clone();
            next_changed.insert(evidence.index);
            // Diagnose again after this one authorized switch. Permissions from
            // distinct assignments never combine into a global permission set.
            if let Some(candidate) = search_context(
                mode,
                dictionary,
                inputs,
                &next_choices,
                limits,
                &next_changed,
                budget,
                visited,
                recognition,
            )? {
                best = Some(select_better_candidate(mode.into(), best.take(), candidate));
            }
        }
    }
    Ok(best)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The exact second difference of a work count at k0, 2 k0, 4 k0 and
    /// 8 k0. A linear count has d(k) = f(2k) - 2 f(k) equal at all three
    /// sizes. See `assert_linear_growth` in `jbotci-morphology` for why a
    /// count above linear cannot pass.
    #[requires(k0 % 4 == 0 && k0 >= 16)]
    #[ensures(true)]
    fn assert_linear_growth(label: &str, k0: usize, mut observe: impl FnMut(usize) -> u64) {
        let sizes = [k0, 2 * k0, 4 * k0, 8 * k0];
        let work = sizes.map(&mut observe);
        let second = [0, 1, 2].map(|at| work[at + 1] as i128 - 2 * work[at] as i128);
        assert!(
            second[0] == second[1] && second[1] == second[2],
            "{label}: work {work:?} at {sizes:?}, second differences {second:?}"
        );
    }

    #[test]
    #[ignore = "complete compound request work-count gate"]
    #[requires(true)]
    #[ensures(true)]
    fn compounds_keep_linear_request_work() {
        use jbotci_morphology::{
            NameSearch, with_recognition_cache_constructions, with_recognition_work,
        };

        let dictionary = jbotci_dictionary_data::english();
        let cancellation = CancellationToken::never();
        // A `klam` row decomposes a name. Its name joints grow as the
        // square of the length until #1268, so the growth check leaves
        // them out.
        for (body, ending, build_mode, names) in [
            ("ku'arky", "klama", JvozbaMode::Cmevla, NameSearch::Absent),
            ("ku'arky", "klam", JvozbaMode::Cmevla, NameSearch::Quadratic),
            (
                "bacy",
                "klam",
                JvozbaMode::Cmevla,
                NameSearch::QuadraticWithStateControl,
            ),
            ("klamy", "klama", JvozbaMode::Lujvo, NameSearch::Absent),
        ] {
            let lead = match build_mode {
                JvozbaMode::Cmevla => vec![JvozbaInput::Word("se".to_owned())],
                JvozbaMode::Lujvo => Vec::new(),
            };
            let fixed = ending.len() + 3 * lead.len();
            let stride = body.len();
            // The largest k0 with `4 | k0` such that 8 k0 copies fit in
            // 4000 letters.
            let largest = (3999 - fixed) / (8 * stride) / 4 * 4;
            let observe = |k: usize, build: bool| {
                let supplied = format!("{}{ending}", body.repeat(k));
                let mut inputs = lead.clone();
                inputs.push(JvozbaInput::Word(supplied.clone()));
                let n = supplied.encode_utf16().count() + if build { 3 * lead.len() } else { 0 };
                let description =
                    format!("body={body} suffix={ending} k={k} utf16={n} build={build}");
                let (owners, work) = with_recognition_work(&description, n, names, || {
                    let (_, owners) = with_recognition_cache_constructions(|| {
                        if build {
                            let result = build_best_jvozba_detailed(
                                build_mode,
                                dictionary,
                                &inputs,
                                &cancellation,
                            );
                            if build_mode == JvozbaMode::Lujvo {
                                assert_eq!(result.unwrap().word, supplied);
                            }
                        } else {
                            let _ = decompose_lujvo_like(dictionary, &supplied, &cancellation);
                        }
                    });
                    owners
                });
                let spelling = supplied.chars().collect::<Vec<_>>();
                assert_eq!(owners.iter().filter(|owner| *owner == &spelling).count(), 1);
                eprintln!(
                    "{description} owners={:?}",
                    owners.iter().map(Vec::len).collect::<Vec<_>>()
                );
                work.linear()
            };
            for build in [false, true] {
                let label = format!("body={body} suffix={ending} build={build}");
                for k0 in [16, largest] {
                    assert_linear_growth(&label, k0, |k| observe(k, build));
                }
                if body == "ku'arky" {
                    let _ = observe(570, build);
                }
            }
        }
    }

    /// CVC rafsi of distinct gismu other than `broda`, in a fixed order.
    /// Each one decomposes with `y` and `broda` into its gismu and
    /// `broda`.
    ///
    /// The vowels are only `a`, `e` and `o`. An `i` or a `u` can start a
    /// diphthong, so a rafsi with one of them reads more nucleus states than
    /// the others. With one vowel class, each rafsi adds the same counted
    /// work, so the exact second difference applies to distinct rafsi.
    #[requires(count > 0)]
    #[ensures(ret.len() == count)]
    fn distinct_cvc_rafsi(dictionary: &Dictionary<'_>, count: usize) -> Vec<String> {
        const CONSONANTS: &str = "bcdfgjklmnprstvxz";
        const VOWELS: &str = "aeo";
        let cancellation = CancellationToken::never();
        let mut seen = std::collections::HashSet::new();
        let mut rafsi = Vec::new();
        for first in CONSONANTS.chars() {
            for vowel in VOWELS.chars() {
                for last in CONSONANTS.chars() {
                    if rafsi.len() == count {
                        return rafsi;
                    }
                    let text = format!("{first}{vowel}{last}");
                    let Ok(Some(decomposition)) =
                        decompose_lujvo_like(dictionary, &format!("{text}ybroda"), &cancellation)
                    else {
                        continue;
                    };
                    if let [word, "broda"] = decomposition.source_words.as_slice()
                        && *word != "broda"
                        && seen.insert(word.to_string())
                    {
                        rafsi.push(text);
                    }
                }
            }
        }
        panic!("only {} distinct CVC rafsi", rafsi.len());
    }

    /// The decomposition of k distinct CVC rafsi, each with `y`, and a
    /// final `broda` (L9). Every source word is new, so the source word
    /// list grows by one word for each rafsi.
    #[test]
    #[ignore = "complete compound request work-count gate"]
    #[requires(true)]
    #[ensures(true)]
    fn distinct_source_words_keep_linear_request_work() {
        use jbotci_morphology::{NameSearch, with_recognition_work};

        let dictionary = jbotci_dictionary_data::english();
        let cancellation = CancellationToken::never();
        let k0 = 16;
        let rafsi = distinct_cvc_rafsi(dictionary, 8 * k0);
        assert_linear_growth("distinct rafsi", k0, |k| {
            let supplied = format!(
                "{}broda",
                rafsi[..k]
                    .iter()
                    .map(|text| format!("{text}y"))
                    .collect::<String>()
            );
            let n = supplied.encode_utf16().count();
            let (decomposition, work) = with_recognition_work(
                &format!("distinct rafsi k={k}"),
                n,
                NameSearch::Absent,
                || decompose_lujvo_like(dictionary, &supplied, &cancellation),
            );
            let decomposition = decomposition.unwrap().unwrap();
            assert_eq!(decomposition.source_words.len(), k + 1);
            work.linear()
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn spageti_and_onji_build_with_the_apostrophe_y_joint() {
        // The joint hyphen `'y'` has three letters, the most that the
        // suffix buffer reserves for one joint.
        let dictionary = jbotci_dictionary_data::english();
        let result = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[
                JvozbaInput::Word("spageti".to_owned()),
                JvozbaInput::Word("onji".to_owned()),
            ],
            &CancellationToken::never(),
        )
        .unwrap();
        assert_eq!(result.word, "spageti'y'onji");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rebuild_reuses_the_supplied_compound_owner() {
        let dictionary = jbotci_dictionary_data::english();
        let cancellation = CancellationToken::never();
        for k in [8, 32, 128] {
            let spelling = format!("{}klama", "klamy".repeat(k));
            let (result, owners) = jbotci_morphology::with_recognition_cache_constructions(|| {
                build_best_jvozba_detailed(
                    JvozbaMode::Lujvo,
                    dictionary,
                    &[JvozbaInput::Word(spelling.clone())],
                    &cancellation,
                )
                .unwrap()
            });
            assert_eq!(result.word, spelling);
            let compound = spelling.chars().collect::<Vec<_>>();
            // The brivla reader proves the final gismu and the kept y joints.
            // Neither needs a separate spelling cache during the rebuild.
            assert_eq!(owners, [compound]);
            eprintln!("k={k} owners={} compound_owners=1", owners.len());
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn klama_chains_charge_only_realized_spellings() {
        let dictionary = jbotci_dictionary_data::english();
        let source = dictionary
            .lookup_word_index(&LookupKey::from_stored("klama"))
            .unwrap();
        let token = CancellationToken::never();
        for (length, preflight, realized) in [(8, 3072, 2048), (9, 6912, 4608)] {
            let inputs = vec![ExpandedInput::DictionaryWord(source); length];
            let choices = build_candidate_lists(
                JvozbaMode::Lujvo,
                dictionary,
                &inputs,
                &RafsiSpellingSession::new(&token),
            )
            .unwrap();
            assert!(!placements_exceed_limit(&choices, preflight));
            assert!(placements_exceed_limit(&choices, preflight - 1));
            let mut budget = new!(WorkBudget {
                used: 0,
                limit: 8192,
                spelling_limit: 256,
            });
            assert!(
                evaluate_candidates(
                    JvozbaMode::Lujvo,
                    dictionary,
                    &inputs,
                    &choices,
                    &mut budget,
                    &RafsiSpellingSession::new(&token),
                )
                .unwrap()
                .is_some()
            );
            assert_eq!(budget.used, realized, "{length} klama inputs");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_source_failure_never_certifies_a_blocked_kept_joint() {
        let dictionary = jbotci_dictionary_data::english();
        let index = |word| {
            dictionary
                .lookup_word_index(&LookupKey::from_stored(word))
                .unwrap()
        };
        let choices = vec![
            vec![raw_candidate("bau".to_owned())],
            vec![raw_candidate("onji".to_owned())],
        ];
        for (right_source, expected_count) in [("onji", 1), ("klama", 0)] {
            let inputs = vec![
                ExpandedInput::FinalPart(new!(FinalPart {
                    form: "bau".to_owned(),
                    kind: FinalPartKind::Rafsi,
                    source: Some(index("bangu")),
                })),
                ExpandedInput::DictionaryWord(index(right_source)),
            ];
            let mut budget = new!(WorkBudget {
                used: 0,
                limit: 100,
                spelling_limit: 100,
            });
            let blocked = find_blocked_kept_joints(
                JvozbaMode::Lujvo,
                dictionary,
                &inputs,
                &choices,
                &std::collections::BTreeSet::new(),
                &mut budget,
                &RafsiSpellingSession::new(&CancellationToken::never()),
            )
            .unwrap();
            assert_eq!(blocked.len(), expected_count, "{right_source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn spelling_limit_counts_the_link_and_the_added_s() {
        let dictionary = jbotci_dictionary_data::english();
        for (right, limit, amount) in [("enr", 7, 8), ("kla", 6, 7)] {
            let inputs = vec![
                ExpandedInput::FixedRafsi("sel"),
                ExpandedInput::FixedRafsi(right),
            ];
            let choices = vec![
                vec![raw_candidate("sel".to_owned())],
                vec![raw_candidate(right.to_owned())],
            ];
            let mut budget = new!(WorkBudget {
                used: 0,
                limit: 100,
                spelling_limit: limit
            });
            let result = evaluate_candidates(
                JvozbaMode::Cmevla,
                dictionary,
                &inputs,
                &choices,
                &mut budget,
                &RafsiSpellingSession::new(&CancellationToken::never()),
            );
            assert_eq!(
                result,
                Err(JvozbaError::TooMuchWork {
                    measure: JvozbaWorkMeasure::SpellingLetters,
                    amount,
                    limit: limit as u64
                })
            );
        }
    }
}
