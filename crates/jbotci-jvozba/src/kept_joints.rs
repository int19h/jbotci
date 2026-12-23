//! A kept form can change only after its own full-context joint is blocked.

use super::*;
use jbotci_morphology::{
    ChoiceRow, JointDecisionData, RealizationError, RealizationOutcome, score_rafsi_plan,
    select_better_candidate, visit_rafsi_realizations,
};

/// A realization walk fails only when its visitor fails or the
/// cancellation flag stops it.
#[requires(true)]
#[ensures(true)]
fn realization_error(error: RealizationError<JvozbaError>) -> JvozbaError {
    match error {
        RealizationError::Interrupted => JvozbaError::Interrupted,
        RealizationError::Visitor(error) => error,
    }
}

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

#[cfg(test)]
thread_local! {
    static DIAGNOSIS_PASSES: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

/// The number of full-context diagnosis passes on this thread since the last
/// call, which resets it.
#[cfg(test)]
#[requires(true)]
#[ensures(DIAGNOSIS_PASSES.get() == 0)]
pub(crate) fn take_diagnosis_passes() -> usize {
    DIAGNOSIS_PASSES.replace(0)
}

#[requires(choices.len() == context.inputs.len())]
#[ensures(true)]
fn find_blocked_kept_joints(
    mode: JvozbaMode,
    context: &WitnessContext<'_, '_>,
    choices: &[Vec<LujvoBuildPart>],
    changed: &std::collections::BTreeSet<usize>,
    budget: &mut WorkBudget,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<Vec<BlockedKeptJoint>, JvozbaError> {
    #[cfg(test)]
    DIAGNOSIS_PASSES.set(DIAGNOSIS_PASSES.get() + 1);
    let cancellation = recognition.cancellation();
    let dictionary = context.dictionary;
    let inputs = context.inputs;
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
                    .map_err(interrupted)?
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
        })
        .map_err(realization_error)?;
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

/// What one context gave: the best word, a row with no role, or nothing.
#[invariant(::Found { .. } => true)]
#[invariant(::NoRoleAtPosition { .. } => true)]
#[derive(Debug)]
enum ContextOutcome {
    Found {
        candidate: Option<jbotci_morphology::LujvoCandidate>,
    },
    /// No form of row `at` can take a role at its position, so the context
    /// has no spelling.
    NoRoleAtPosition { at: ChoiceRow },
}

/// Evaluate every spelling of one context. Each refused spelling goes into
/// `log` with its first failed rule.
#[requires(choices.len() == context.inputs.len())]
#[ensures(match &ret { Ok(ContextOutcome::NoRoleAtPosition { at }) => at.rows == choices.len(), _ => true })]
fn evaluate_candidates(
    mode: JvozbaMode,
    context: &WitnessContext<'_, '_>,
    choices: &[Vec<LujvoBuildPart>],
    budget: &mut WorkBudget,
    log: &mut RejectionLog,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<ContextOutcome, JvozbaError> {
    let cancellation = recognition.cancellation();
    let inputs = context.inputs;
    let mut best = None;
    let outcome = visit_rafsi_realizations(mode.into(), choices, cancellation, |plan, _| {
        let added_s = mode == JvozbaMode::Cmevla && plan.domain == RafsiDomain::Brivla;
        budget.charge(
            inputs.len(),
            plan.phonemes.len().saturating_add(usize::from(added_s)),
        )?;
        let recognized = match recognition
            .recognize_plan_detailed(plan)
            .map_err(interrupted)?
        {
            Ok(recognized) => recognized,
            Err(rejection) => {
                log.record_rejection(context, plan, rejection);
                return Ok(());
            }
        };
        if let Some((piece, mismatch)) =
            first_source_mismatch(context.dictionary, inputs, &recognized)
        {
            log.record_source(context, plan, piece, mismatch);
            return Ok(());
        }
        if added_s
            && !recognized
                .accepts_added_s(cancellation)
                .map_err(interrupted)?
        {
            log.record_added_s(plan);
            return Ok(());
        }
        best = Some(select_better_candidate(
            mode.into(),
            best.take(),
            score_rafsi_plan(&recognized),
        ));
        Ok::<_, JvozbaError>(())
    })
    .map_err(realization_error)?;
    Ok(match outcome {
        RealizationOutcome::Visited => ContextOutcome::Found { candidate: best },
        RealizationOutcome::NoRoleAtPosition { at } => ContextOutcome::NoRoleAtPosition { at },
    })
}

/// Search the supplied context and every context that a proved blocked
/// joint allows. The result is the best word, or the typed refusal.
#[requires(choices.len() == context.inputs.len())]
#[ensures(true)]
pub(super) fn search_with_local_switches(
    mode: JvozbaMode,
    context: &WitnessContext<'_, '_>,
    choices: &[Vec<LujvoBuildPart>],
    limits: JvozbaBuildLimits,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<jbotci_morphology::LujvoCandidate, JvozbaError> {
    let mut budget = new!(WorkBudget {
        used: 0,
        limit: limits.max_placements,
        spelling_limit: limits.max_spelling_letters,
    });
    let mut search = Search {
        mode,
        context,
        limits,
        budget: &mut budget,
        visited: &mut std::collections::HashSet::new(),
        log: &mut RejectionLog::new(),
        recognition,
    };
    let root = search.context(choices, &std::collections::BTreeSet::new())?;
    let found = match root {
        RootOutcome::Searched { candidate } => candidate,
        RootOutcome::NoRoleAtPosition { at } => {
            return Err(JvozbaError::Rejected {
                mode,
                failure: new!(JvozbaFailure::NoRoleAtPosition {
                    input: context.failed_input(at.row),
                    final_position: at.is_final(),
                    offered: failure::offered_forms(&choices[at.row]),
                }),
            });
        }
    };
    if let Some(candidate) = found {
        return Ok(candidate);
    }
    let log = std::mem::replace(search.log, RejectionLog::new());
    match log.into_summary() {
        Some(summary) => Err(JvozbaError::Rejected {
            mode,
            failure: new!(JvozbaFailure::Exhausted { summary }),
        }),
        // The root context has at least two rows, and each row has a form
        // with a role at its position. So the root walk reaches at least
        // one leaf, and each leaf either wins or records its rule.
        None => unreachable!("a search with no winner records at least one refusal"),
    }
}

/// What the supplied root context gave.
#[invariant(::Searched { .. } => true)]
#[invariant(::NoRoleAtPosition { .. } => true)]
enum RootOutcome {
    /// The root and its switched contexts were searched.
    Searched {
        candidate: Option<jbotci_morphology::LujvoCandidate>,
    },
    /// A row of the root context has no role at its position.
    NoRoleAtPosition { at: ChoiceRow },
}

/// The state that every context of one search shares.
#[invariant(true)]
struct Search<'search, 'request, 'dictionary> {
    mode: JvozbaMode,
    context: &'search WitnessContext<'request, 'dictionary>,
    limits: JvozbaBuildLimits,
    budget: &'search mut WorkBudget,
    visited: &'search mut std::collections::HashSet<Vec<Vec<LujvoBuildPart>>>,
    /// Shared by every context, so that a later context never erases the
    /// evidence of an earlier one.
    log: &'search mut RejectionLog,
    recognition: &'search RafsiSpellingSession<'search>,
}

impl Search<'_, '_, '_> {
    #[requires(choices.len() == self.context.inputs.len())]
    #[ensures(match &ret { Ok(RootOutcome::NoRoleAtPosition { at }) => at.rows == choices.len(), _ => true })]
    fn context(
        &mut self,
        choices: &[Vec<LujvoBuildPart>],
        changed: &std::collections::BTreeSet<usize>,
    ) -> Result<RootOutcome, JvozbaError> {
        // A switch replaces a kept form with a different offered form. The
        // vector therefore also determines which positions have switched.
        if !self.visited.insert(choices.to_vec()) {
            return Ok(RootOutcome::Searched { candidate: None });
        }
        check_spelling_limit(choices, self.limits)?;
        // Scope the evaluator or retry stage strictly around candidate evaluation
        // so downstream diagnosis and recursive retries never inherit the guard.
        let outcome = {
            let stage_name = if changed.is_empty() {
                "jvozba.evaluate"
            } else {
                "jvozba.search"
            };
            let _stage =
                jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(stage_name));
            evaluate_candidates(
                self.mode,
                self.context,
                choices,
                self.budget,
                self.log,
                self.recognition,
            )?
        };
        match outcome {
            ContextOutcome::Found {
                candidate: Some(candidate),
            } => {
                return Ok(RootOutcome::Searched {
                    candidate: Some(candidate),
                });
            }
            ContextOutcome::Found { candidate: None } => {}
            ContextOutcome::NoRoleAtPosition { at } => {
                if changed.is_empty() {
                    return Ok(RootOutcome::NoRoleAtPosition { at });
                }
                // A switched context with no spelling has no leaf and no
                // blocked joint. Its certificate is a separate group.
                self.log.record_position(self.context, choices, at.row);
                return Ok(RootOutcome::Searched { candidate: None });
            }
        }
        let blocked = find_blocked_kept_joints(
            self.mode,
            self.context,
            choices,
            changed,
            self.budget,
            self.recognition,
        )?;
        let dictionary = self.context.dictionary;
        let mut best = None;
        for evidence in blocked {
            let ExpandedInput::FinalPart(part) = &self.context.inputs[evidence.index] else {
                unreachable!("only an eligible final part has a blocked-joint certificate")
            };
            let source = part.source.expect("an eligible kept part has a source");
            let entry = dictionary.entry_for_index(source).expect("resolved source");
            let alternatives =
                candidate_list_for_entry(self.mode, dictionary, false, source, entry)?;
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
                if let RootOutcome::Searched {
                    candidate: Some(candidate),
                } = self.context(&next_choices, &next_changed)?
                {
                    best = Some(select_better_candidate(
                        self.mode.into(),
                        best.take(),
                        candidate,
                    ));
                }
            }
        }
        Ok(RootOutcome::Searched { candidate: best })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run `body` with a witness context in which piece `i` comes from raw
    /// input `i`.
    #[requires(true)]
    #[ensures(true)]
    fn with_context<R>(
        dictionary: &Dictionary<'_>,
        inputs: &[ExpandedInput<'_>],
        body: impl FnOnce(&WitnessContext<'_, '_>) -> R,
    ) -> R {
        let raw_inputs = (0..inputs.len())
            .map(|index| JvozbaInput::Word(format!("input{index}")))
            .collect::<Vec<_>>();
        let origins = (0..inputs.len()).collect::<Vec<_>>();
        body(&new!(WitnessContext {
            dictionary,
            raw_inputs: &raw_inputs,
            origins: &origins,
            inputs,
        }))
    }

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

    /// The expected result of one request of the growth families.
    #[invariant(::Found => true)]
    #[invariant(::Missing => true)]
    #[invariant(::Unchecked => true)]
    #[derive(Clone, Copy, Debug, PartialEq, Eq)]
    enum Outcome {
        /// The decomposition has `k + more` rafsi, and the build gives the
        /// lead rafsi, then `joint`, then the supplied word.
        Found { joint: &'static str, more: usize },
        /// No decomposition exists, so the build names the word as missing.
        Missing,
        /// A lujvo row whose decomposition this test does not check.
        Unchecked,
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
        // A `klam` row decomposes a name (#1268). Its name search and the
        // letters that its source decisions read are part of the counted
        // work. Many starts of a `sel` row share the first `y`, so a copy
        // of the body before that `y` at each start would grow as the
        // square of the length. The rows with stress marks, commas, a
        // breve, Cyrillic letters or `h` spell the same names as the plain
        // rows: the name search reads the canonical phonemes of the word.
        for (body, ending, build_mode, names, outcome) in [
            (
                "ku'arky",
                "klama",
                JvozbaMode::Cmevla,
                NameSearch::Absent,
                Outcome::Unchecked,
            ),
            (
                "ku'arky",
                "klam",
                JvozbaMode::Cmevla,
                NameSearch::Present,
                Outcome::Found {
                    joint: "y",
                    more: 1,
                },
            ),
            (
                "bacy",
                "klam",
                JvozbaMode::Cmevla,
                NameSearch::PresentWithStateControl,
                Outcome::Missing,
            ),
            (
                "sel",
                "yspageti'yklam",
                JvozbaMode::Cmevla,
                NameSearch::Present,
                Outcome::Found { joint: "", more: 2 },
            ),
            (
                "sel",
                "spageti'yklam",
                JvozbaMode::Cmevla,
                NameSearch::Present,
                Outcome::Missing,
            ),
            (
                "kú'ar,ky",
                "klám",
                JvozbaMode::Cmevla,
                NameSearch::Present,
                Outcome::Found {
                    joint: "y",
                    more: 1,
                },
            ),
            (
                "kŭ'arky",
                "klam",
                JvozbaMode::Cmevla,
                NameSearch::Present,
                Outcome::Found {
                    joint: "y",
                    more: 1,
                },
            ),
            (
                "куһаркы",
                "клам",
                JvozbaMode::Cmevla,
                NameSearch::Present,
                Outcome::Found {
                    joint: "y",
                    more: 1,
                },
            ),
            (
                "KUHARKY",
                "KLAM",
                JvozbaMode::Cmevla,
                NameSearch::Present,
                Outcome::Found {
                    joint: "y",
                    more: 1,
                },
            ),
            (
                "bácy,",
                "klam",
                JvozbaMode::Cmevla,
                NameSearch::PresentWithStateControl,
                Outcome::Missing,
            ),
            (
                "sél,",
                "yspagéti'yklam",
                JvozbaMode::Cmevla,
                NameSearch::Present,
                Outcome::Found { joint: "", more: 2 },
            ),
            (
                "sél,",
                "spagéti'yklam",
                JvozbaMode::Cmevla,
                NameSearch::Present,
                Outcome::Missing,
            ),
            (
                "klamy",
                "klama",
                JvozbaMode::Lujvo,
                NameSearch::Absent,
                Outcome::Unchecked,
            ),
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
                let spelling = normalized_spelling(&supplied);
                let mut inputs = lead.clone();
                inputs.push(JvozbaInput::Word(supplied.clone()));
                let n = spelling.encode_utf16().count() + if build { 3 * lead.len() } else { 0 };
                let description =
                    format!("body={body} suffix={ending} k={k} utf16={n} build={build}");
                let _ = name_source::take_name_source_letters();
                let (owners, work) = with_recognition_work(&description, n, names, || {
                    let (_, owners) = with_recognition_cache_constructions(|| {
                        if build {
                            let result = build_best_jvozba_detailed(
                                build_mode,
                                dictionary,
                                &inputs,
                                &cancellation,
                            );
                            match outcome {
                                Outcome::Found { joint, .. } => {
                                    assert_eq!(
                                        result.unwrap().word,
                                        format!("sel{joint}{spelling}")
                                    )
                                }
                                Outcome::Missing => assert_eq!(
                                    result.unwrap_err(),
                                    JvozbaError::NoDictionaryEntry {
                                        offending: spelling.clone()
                                    }
                                ),
                                Outcome::Unchecked if build_mode == JvozbaMode::Lujvo => {
                                    assert_eq!(result.unwrap().word, spelling)
                                }
                                Outcome::Unchecked => {}
                            }
                        } else {
                            let decomposition =
                                decompose_lujvo_like(dictionary, &supplied, &cancellation).unwrap();
                            match outcome {
                                Outcome::Found { more, .. } => assert_eq!(
                                    decomposition
                                        .unwrap()
                                        .segments
                                        .iter()
                                        .filter(|segment| segment.kind.is_rafsi())
                                        .count(),
                                    k + more
                                ),
                                Outcome::Missing => assert_eq!(decomposition, None),
                                Outcome::Unchecked => {}
                            }
                        }
                    });
                    owners
                });
                let letters = name_source::take_name_source_letters();
                let spelling = spelling.chars().collect::<Vec<_>>();
                assert_eq!(owners.iter().filter(|owner| *owner == &spelling).count(), 1);
                eprintln!(
                    "{description} owners={:?} source letters={letters}",
                    owners.iter().map(Vec::len).collect::<Vec<_>>()
                );
                work.total + letters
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
            work.total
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

    /// The refusals and the charged placements of one search, and whether
    /// it found a word.
    #[invariant(true)]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    struct SearchRun {
        found: bool,
        refused: usize,
        placements: u64,
    }

    /// Search `jbobau onji` with `seen` already visited. The root context
    /// fails, because `bau` cannot join `onji`, and a switch of `bau` to
    /// another rafsi of `bangu` finds `jbobany'onji`.
    #[requires(true)]
    #[ensures(true)]
    fn search_jbobau_onji(
        seen: &std::collections::HashSet<Vec<Vec<LujvoBuildPart>>>,
    ) -> (
        SearchRun,
        Vec<Vec<LujvoBuildPart>>,
        std::collections::HashSet<Vec<Vec<LujvoBuildPart>>>,
    ) {
        let dictionary = jbotci_dictionary_data::english();
        let raw = [
            JvozbaInput::Word("jbobau".to_owned()),
            JvozbaInput::Word("onji".to_owned()),
        ];
        let outcome = std::cell::RefCell::new(None);
        let _ = build_best_jvozba_with_evaluator(
            JvozbaMode::Lujvo,
            dictionary,
            &raw,
            JvozbaBuildLimits::unlimited(),
            &CancellationToken::never(),
            |mode, choices, context, limits, recognition| {
                let mut budget = new!(WorkBudget {
                    used: 0,
                    limit: limits.max_placements,
                    spelling_limit: limits.max_spelling_letters,
                });
                let mut visited = seen.clone();
                let mut log = RejectionLog::new();
                let mut search = Search {
                    mode,
                    context,
                    limits,
                    budget: &mut budget,
                    visited: &mut visited,
                    log: &mut log,
                    recognition,
                };
                let root = search.context(choices, &std::collections::BTreeSet::new())?;
                let found = matches!(root, RootOutcome::Searched { candidate: Some(_) });
                *outcome.borrow_mut() = Some((
                    SearchRun {
                        found,
                        refused: log.evaluated(),
                        placements: budget.used,
                    },
                    choices.to_vec(),
                    visited,
                ));
                Err(JvozbaError::Interrupted)
            },
        );
        outcome.into_inner().expect("the evaluator ran")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_visited_retry_adds_no_evidence_and_a_new_retry_keeps_the_earlier_evidence() {
        let (fresh, root, mut visited) = search_jbobau_onji(&std::collections::HashSet::new());
        // The new retry evaluates its own spellings and finds the word. The
        // refusals of the root stay in the log.
        assert!(fresh.found);
        assert!(fresh.refused > 0);
        assert!(visited.len() > 1, "the root and at least one switch");
        // With every switched context already visited, only the root is
        // evaluated. It finds nothing. Its refusals remain, and the visited
        // retry adds no evaluation and no refusal.
        assert!(visited.remove(&root));
        let (seeded, _, _) = search_jbobau_onji(&visited);
        assert!(!seeded.found);
        assert_eq!(seeded.refused, fresh.refused);
        assert!(
            seeded.placements < fresh.placements,
            "only a new retry evaluates spellings: {seeded:?} {fresh:?}"
        );
    }

    /// The groups, the refusals and the charged placements of one search of
    /// a kept `bau` before `onji`, in which the source of `bau` lists
    /// `listed`.
    #[requires(true)]
    #[ensures(true)]
    fn search_kept_bau_onji(listed: &[jbotci_dictionary::Rafsi<'_>]) -> (SearchRun, SearchSummary) {
        let english = jbotci_dictionary_data::english();
        let lookup = |word| *english.lookup_word(&LookupKey::from_stored(word)).unwrap();
        // A cmavo has no generated gismu forms, so the listed forms are the
        // only switch alternatives.
        let source = jbotci_dictionary::DictionaryEntry {
            word_type: jbotci_dictionary::WordType::Cmavo,
            rafsi: listed,
            ..lookup("bangu")
        };
        let mut outcome = None;
        crate::tests::with_source_dictionary(&[source, lookup("onji")], |dictionary| {
            let index = |word| {
                dictionary
                    .lookup_word_index(&LookupKey::from_stored(word))
                    .unwrap()
            };
            let inputs = [
                ExpandedInput::FinalPart(new!(FinalPart {
                    form: "bau".to_owned(),
                    kind: FinalPartKind::Rafsi,
                    source: Some(index("bangu")),
                })),
                ExpandedInput::DictionaryWord(index("onji")),
            ];
            let token = CancellationToken::never();
            let recognition = RafsiSpellingSession::new(&token);
            with_context(dictionary, &inputs, |context| {
                let choices =
                    build_candidate_lists(JvozbaMode::Lujvo, context, &recognition).unwrap();
                assert_eq!(choices[0].len(), 1, "the kept form alone");
                let limits = JvozbaBuildLimits::unlimited();
                let mut budget = new!(WorkBudget {
                    used: 0,
                    limit: limits.max_placements,
                    spelling_limit: limits.max_spelling_letters,
                });
                let mut visited = std::collections::HashSet::new();
                let mut log = RejectionLog::new();
                let mut search = Search {
                    mode: JvozbaMode::Lujvo,
                    context,
                    limits,
                    budget: &mut budget,
                    visited: &mut visited,
                    log: &mut log,
                    recognition: &recognition,
                };
                let root = search
                    .context(&choices, &std::collections::BTreeSet::new())
                    .unwrap();
                let found = matches!(root, RootOutcome::Searched { candidate: Some(_) });
                let refused = log.evaluated();
                outcome = Some((
                    SearchRun {
                        found,
                        refused,
                        placements: budget.used,
                    },
                    log.into_summary().expect("the search refused something"),
                ));
            });
        });
        outcome.expect("the search ran")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_retry_with_no_role_at_its_position_adds_a_position_certificate() {
        use jbotci_dictionary::{Rafsi, RafsiClaimKind};

        let listed = |form| Rafsi {
            form,
            standing: RafsiClaimKind::Official,
        };
        // The control lists only the kept `bau`, so the blocked joint has no
        // alternative and the root context is the whole search.
        let (control, control_summary) = search_kept_bau_onji(&[listed("bau")]);
        // `u'u` has only a final role. The joint of `bau` is blocked, so
        // the search switches row 1 to `u'u`, and that retry has no
        // spelling at all.
        let (probe, probe_summary) = search_kept_bau_onji(&[listed("bau"), listed("u'u")]);
        assert!(!control.found && !probe.found);
        assert!(
            control_summary
                .groups()
                .iter()
                .all(|group| group.rule != FailedRule::NoRoleAtPosition)
        );
        // The retry evaluates no spelling and charges no placement. Its
        // certificate is a group of its own, after the groups of the root.
        assert_eq!(probe.refused, control.refused);
        assert_eq!(probe.placements, control.placements);
        assert_eq!(
            probe_summary.evaluated_spellings(),
            control_summary.evaluated_spellings()
        );
        let (certificate, root_groups) = probe_summary.groups().split_last().unwrap();
        assert_eq!(root_groups, control_summary.groups());
        assert_eq!(certificate.rule, FailedRule::NoRoleAtPosition);
        assert_eq!(certificate.count, 1);
        let witness = &certificate.witness;
        assert_eq!(witness.spelling, None);
        let piece = witness.piece.as_ref().unwrap();
        assert_eq!((piece.input.ordinal, piece.form.as_str()), (1, "u'u"));
        let data!(CandidateFailure::NoRoleAtPosition {
            final_position,
            offered,
        }) = witness.failure.as_data()
        else {
            panic!("{witness:?}");
        };
        assert!(!final_position);
        assert_eq!(
            offered
                .iter()
                .map(|form| form.form.as_str())
                .collect::<Vec<_>>(),
            ["u'u"]
        );
        assert_eq!(
            failure::render_failure(
                JvozbaMode::Lujvo,
                &new!(JvozbaFailure::Exhausted {
                    summary: probe_summary
                })
            ),
            "No spelling of these inputs is a valid lujvo. The spellings fail these rules: \
             1 of 1: input 1 (`input0`) fails the CVV body rule before `onji` in `bauonji`; \
             1 switched context: input 1 (`input0`) has no form for its position after a kept \
             form was switched."
        );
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
            with_context(dictionary, &inputs, |context| {
                let choices = build_candidate_lists(
                    JvozbaMode::Lujvo,
                    context,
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
                assert!(matches!(
                    evaluate_candidates(
                        JvozbaMode::Lujvo,
                        context,
                        &choices,
                        &mut budget,
                        &mut RejectionLog::new(),
                        &RafsiSpellingSession::new(&token),
                    ),
                    Ok(ContextOutcome::Found { candidate: Some(_) })
                ));
                assert_eq!(budget.used, realized, "{length} klama inputs");
            });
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
            let blocked = with_context(dictionary, &inputs, |context| {
                find_blocked_kept_joints(
                    JvozbaMode::Lujvo,
                    context,
                    &choices,
                    &std::collections::BTreeSet::new(),
                    &mut budget,
                    &RafsiSpellingSession::new(&CancellationToken::never()),
                )
                .unwrap()
            });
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
            let result = with_context(dictionary, &inputs, |context| {
                evaluate_candidates(
                    JvozbaMode::Cmevla,
                    context,
                    &choices,
                    &mut budget,
                    &mut RejectionLog::new(),
                    &RafsiSpellingSession::new(&CancellationToken::never()),
                )
            });
            assert_eq!(
                result.unwrap_err(),
                JvozbaError::TooMuchWork {
                    measure: JvozbaWorkMeasure::SpellingLetters,
                    amount,
                    limit: limit as u64
                }
            );
        }
    }
}
