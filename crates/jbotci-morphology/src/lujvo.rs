#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_invariant, invariant, new, requires};
use jbotci_interrupt::CancellationToken;
use serde::{Deserialize, Serialize};

#[cfg(any(test, feature = "lujvo_search_counter"))]
thread_local! {
    static LUJVO_SEARCHES: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("lujvo search") };
}

/// Run one test with a limit on completed lujvo spellings.
/// Return the result and the number of spellings.
#[cfg(any(test, feature = "lujvo_search_counter"))]
#[requires(true)]
#[ensures(ret.1 <= limit)]
pub fn with_lujvo_search_budget<R>(limit: usize, run: impl FnOnce() -> R) -> (R, usize) {
    jbotci_budget::WorkCounter::with_usize_budget(&LUJVO_SEARCHES, limit, run)
}

#[cfg(any(test, feature = "lujvo_search_counter"))]
#[requires(true)]
#[ensures(true)]
pub(crate) fn charge_lujvo_search() {
    LUJVO_SEARCHES.with(jbotci_budget::WorkCounter::charge);
}

/// The work of the rafsi realization walks in one test run, counted where it
/// happens.
#[cfg(any(test, feature = "lujvo_search_counter"))]
#[invariant(true)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct RealizationWork {
    /// The roles that the row pre-scan read, one for each role of each
    /// offered form that it reached.
    pub inspected_roles: usize,
    /// The entries into the recursive selection of one form for each row.
    pub selection_calls: usize,
}

#[cfg(any(test, feature = "lujvo_search_counter"))]
thread_local! {
    static REALIZATION_WORK: std::cell::Cell<Option<RealizationWork>> =
        const { std::cell::Cell::new(None) };
}

/// Run `run` and count the work of its rafsi realization walks. Outside such
/// a run nothing is counted.
#[cfg(any(test, feature = "lujvo_search_counter"))]
#[requires(REALIZATION_WORK.get().is_none(), "realization work runs do not nest")]
#[ensures(REALIZATION_WORK.get().is_none())]
pub fn with_realization_work<R>(run: impl FnOnce() -> R) -> (R, RealizationWork) {
    REALIZATION_WORK.set(Some(RealizationWork::default()));
    let result = run();
    let work = REALIZATION_WORK
        .take()
        .expect("the run keeps its realization work counter");
    (result, work)
}

#[cfg(any(test, feature = "lujvo_search_counter"))]
#[requires(true)]
#[ensures(true)]
pub(crate) fn record_realization_work(update: impl FnOnce(&mut RealizationWork)) {
    if let Some(mut work) = REALIZATION_WORK.get() {
        update(&mut work);
        REALIZATION_WORK.set(Some(work));
    }
}

pub use crate::segment::ConsonantPairClass;
use crate::{BondingHyphen, RafsiDomain, RafsiFormKind};

crate::define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum LujvoBuildMode {
        Lujvo => ("LUJVO", "lujvo"),
        Cmevla => ("CMEVLA", "cmevla"),
    }
}

#[invariant(!word.is_empty())]
#[invariant(!parts.is_empty())]
#[expensive_invariant(parts.iter().flat_map(|part| part.as_str().chars()).eq(word.chars()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LujvoCandidate {
    pub word: String,
    pub parts: Vec<LujvoCandidateSegment>,
    pub domain: RafsiDomain,
    pub score: i32,
}

#[invariant(::Rafsi { text, .. } => !text.is_empty())]
#[invariant(::Hyphen { hyphen } => *hyphen != BondingHyphen::None)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LujvoCandidateSegment {
    Rafsi { text: String, role: RafsiFormKind },
    Hyphen { hyphen: BondingHyphen },
}

impl LujvoCandidateSegment {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn as_str(&self) -> &str {
        match self.as_data() {
            data!(LujvoCandidateSegment::Rafsi { text, .. }) => text,
            data!(LujvoCandidateSegment::Hyphen { hyphen }) => hyphen.as_str(),
        }
    }
}

crate::define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
    pub enum RafsiShape {
        Cvccv => ("CVCCV", "cvccv"),
        Cvcc => ("CVCC", "cvcc"),
        Ccvcv => ("CCVCV", "ccvcv"),
        Ccvc => ("CCVC", "ccvc"),
        Cvc => ("CVC", "cvc"),
        CvhV => ("CVH_V", "cvh-v"),
        Ccv => ("CCV", "ccv"),
        Cvv => ("CVV", "cvv"),
        Other => ("OTHER", "other"),
    }
}

impl RafsiShape {
    #[requires(true)]
    #[ensures(ret >= 0 && ret <= 8)]
    pub const fn score(self) -> i32 {
        match self {
            Self::Cvccv => 1,
            Self::Cvcc => 2,
            Self::Ccvcv => 3,
            Self::Ccvc => 4,
            Self::Cvc => 5,
            Self::CvhV => 6,
            Self::Ccv => 7,
            Self::Cvv => 8,
            Self::Other => 0,
        }
    }
}

/// Every gismu is exactly five letters long (CLL 4.4).
const GISMU_LETTER_COUNT: usize = 5;

crate::define_string_enum_metadata! {
    /// Shape of a full gismu: the only two spellings CLL 4.4 admits.
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum GismuShape {
        Ccvcv => ("CCVCV", "ccvcv"),
        Cvccv => ("CVCCV", "cvccv"),
    }
}

impl GismuShape {
    /// Classify `word` as a gismu shape, or `None` when it is not a gismu.
    #[requires(true)]
    #[ensures(ret.is_some() == (word.chars().count() == GISMU_LETTER_COUNT
        && matches!(rafsi_shape(word), RafsiShape::Ccvcv | RafsiShape::Cvccv)))]
    pub fn classify(word: &str) -> Option<Self> {
        // `rafsi_shape` stops at the first character it does not recognize, so
        // it reports `sakli!` as CVCCV. A gismu is exactly five letters, and
        // the length check pins the whole word to the classified shape.
        if word.chars().count() != GISMU_LETTER_COUNT {
            return None;
        }
        match rafsi_shape(word) {
            RafsiShape::Ccvcv => Some(Self::Ccvcv),
            RafsiShape::Cvccv => Some(Self::Cvccv),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn as_str(self) -> &'static str {
        crate::StringEnumMetadata::canonical_name(self)
    }
}

impl std::fmt::Display for GismuShape {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        formatter.write_str(self.as_str())
    }
}

crate::define_string_enum_metadata! {
    /// Shape of a short rafsi, the three forms a gismu can claim (CLL 4.6).
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum ShortRafsiShape {
        Cvc => ("CVC", "cvc"),
        Ccv => ("CCV", "ccv"),
        Cvv => ("CVV", "cvv"),
    }
}

impl ShortRafsiShape {
    /// Whether `form` spells exactly one short rafsi of this shape.
    ///
    /// This validates the whole string rather than classifying a prefix, so
    /// trailing text is rejected: [`rafsi_shape`] stops at the first character
    /// it does not recognize and would accept `sal!` as CVC.
    ///
    /// `Ccv` additionally requires a permissible *initial* cluster, because a
    /// CCV rafsi may begin a lujvo and so must be able to begin a word
    /// (CLL 3.7). `Cvv` covers the `CV'V` form (`sa'i`) and the
    /// apostrophe-free form, which exists only for the four diphthongs `ai`,
    /// `ei`, `oi`, and `au` (CLL 4.6) — a bare `sae` is not a rafsi.
    #[requires(true)]
    #[ensures(ret -> matches!(form.chars().count(), 3 | 4))]
    pub fn matches_form(self, form: &str) -> bool {
        let mut letters = form.chars();
        let (Some(first), Some(second), Some(third)) =
            (letters.next(), letters.next(), letters.next())
        else {
            return false;
        };
        let fourth = letters.next();
        if letters.next().is_some() {
            return false;
        }
        match self {
            // `consonant_pair_class` answers `Some` only for Lojban
            // consonants, so an `Initial` pair also proves both letters are
            // consonants.
            Self::Ccv => {
                fourth.is_none()
                    && consonant_pair_class(first, second) == Some(ConsonantPairClass::Initial)
                    && is_vowel(third)
            }
            Self::Cvc => {
                fourth.is_none() && is_consonant(first) && is_vowel(second) && is_consonant(third)
            }
            Self::Cvv => {
                is_consonant(first)
                    && is_vowel(second)
                    && match fourth {
                        Some(fourth) => third == '\'' && is_vowel(fourth),
                        None => matches!(
                            (second, third),
                            ('a', 'i') | ('e', 'i') | ('o', 'i') | ('a', 'u')
                        ),
                    }
            }
        }
    }
}

/// One short rafsi spelling together with the shape it realizes.
#[invariant(shape.matches_form(form), "the spelling realizes the declared shape")]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ShortRafsiForm {
    pub form: String,
    pub shape: ShortRafsiShape,
}

/// The source layer supplies the provenance parameter for proposed forms.
pub type LujvoBuildPart<S = ()> = crate::RafsiCandidate<S>;

/// Preserve the source inventory's B/F offering rule, without proving a joint.
#[requires(true)]
#[ensures(true)]
pub fn offered_fuhivla_rafsi_kind(text: &str) -> Option<crate::ExtendedRafsiKind> {
    if !crate::is_fuhivla_rafsi_form(text) {
        return None;
    }
    if crate::segment::is_fuhivla_rafsi_head_before_apostrophe_y(text) {
        Some(crate::ExtendedRafsiKind::BrivlaHead)
    } else {
        Some(crate::ExtendedRafsiKind::FuhivlaOnset)
    }
}

/// Raw forms retain the existing form inventory. Occurrence recognition follows.
#[requires(true)]
#[ensures(true)]
pub fn propose_raw_rafsi<S>(
    text: String,
    source: S,
    origin: crate::RafsiOrigin,
    constraint: crate::NameHyphenConstraint,
) -> Option<LujvoBuildPart<S>> {
    use crate::RafsiFormKind;
    let roles = if let Some(kind) = crate::ordinary_rafsi_form(&text) {
        vec![kind]
    } else {
        let mut roles = Vec::new();
        let extended = offered_fuhivla_rafsi_kind(&text);
        if let Some(kind) = extended {
            roles.push(RafsiFormKind::Extended { kind });
        }
        // A final stem retains the existing source/form offering rule.
        // A name shape alone does not authorize another borrowing stem.
        roles.push(if extended.is_some() && ends_with_consonant(&text) {
            RafsiFormKind::NameFuhivlaStem
        } else {
            RafsiFormKind::FinalFuhivla
        });
        roles
    };
    crate::RafsiCandidate::propose(text, roles, source, origin, constraint)
}

#[cfg(test)]
#[requires(true)]
#[ensures(choices.iter().flatten().any(|text| text.is_empty()) -> ret.is_none())]
pub(crate) fn choose_best_lujvo_candidate(
    mode: LujvoBuildMode,
    choices: &[Vec<String>],
) -> Option<LujvoCandidate> {
    let typed_choices = choices
        .iter()
        .map(|choices| {
            choices
                .iter()
                .map(|text| {
                    propose_raw_rafsi(
                        text.clone(),
                        (),
                        crate::RafsiOrigin::Pinned,
                        crate::NameHyphenConstraint::Generated,
                    )
                })
                .collect::<Option<Vec<_>>>()
        })
        .collect::<Option<Vec<_>>>()?;
    choose_best_lujvo_candidate_from_parts(mode, &typed_choices, &CancellationToken::never())
        .expect("the cancellation token stays clear")
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn choose_best_lujvo_candidate_from_parts<S>(
    mode: LujvoBuildMode,
    choices: &[Vec<LujvoBuildPart<S>>],
    cancellation: &CancellationToken,
) -> Result<Option<LujvoCandidate>, crate::MorphologyError> {
    let mut best = None;
    crate::visit_rafsi_realizations(mode, choices, cancellation, |plan, _| {
        let Some(recognized) = crate::recognize_rafsi_plan(plan, cancellation)? else {
            return Ok(());
        };
        if mode == LujvoBuildMode::Cmevla
            && plan.domain == crate::RafsiDomain::Brivla
            && !recognized.accepts_added_s(cancellation)?
        {
            return Ok(());
        }
        let candidate = score_rafsi_plan(&recognized);
        best = Some(select_better_candidate(mode, best.take(), candidate));
        Ok::<_, crate::MorphologyError>(())
    })
    .map_err(|error| match error {
        crate::RealizationError::Interrupted => crate::MorphologyError::Interrupted,
        crate::RealizationError::Visitor(error) => error,
    })?;
    Ok(best)
}

#[requires(true)]
#[ensures(true)]
pub fn score_rafsi_plan(plan: &crate::RecognizedRafsiPlan<'_>) -> LujvoCandidate {
    let mut parts = Vec::with_capacity(plan.parts().len() * 2);
    let mut word = String::new();
    for piece in plan.parts() {
        let text = piece.body().iter().collect::<String>();
        word.push_str(&text);
        parts.push(new!(LujvoCandidateSegment::Rafsi {
            text,
            role: piece.kind(),
        }));
        let hyphen = piece.hyphen();
        if hyphen != BondingHyphen::None {
            word.push_str(hyphen.as_str());
            parts.push(new!(LujvoCandidateSegment::Hyphen { hyphen }));
        }
    }
    new!(LujvoCandidate {
        score: lujvo_score(&word, &parts),
        word,
        parts,
        domain: plan.domain(),
    })
}

#[requires(true)]
#[ensures(true)]
pub fn select_better_candidate(
    mode: LujvoBuildMode,
    current_best: Option<LujvoCandidate>,
    candidate: LujvoCandidate,
) -> LujvoCandidate {
    let Some(current_best) = current_best else {
        return candidate;
    };
    // In cmevla mode a form that ends in a consonant on its own beats a
    // vowel-final one before scores compare: the added `s` is used only
    // when no consonant-final valid form exists.
    if mode == LujvoBuildMode::Cmevla {
        let candidate_consonant_final = ends_with_consonant(&candidate.word);
        let best_consonant_final = ends_with_consonant(&current_best.word);
        if candidate_consonant_final != best_consonant_final {
            return if candidate_consonant_final {
                candidate
            } else {
                current_best
            };
        }
    }
    if candidate.score < current_best.score
        || (candidate.score == current_best.score && candidate.word < current_best.word)
    {
        candidate
    } else {
        current_best
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(rafsis.iter().any(|text| text.is_empty()) -> ret.is_none())]
pub(crate) fn bond_rafsis(rafsis: &[String]) -> Option<Vec<String>> {
    let parts = rafsis
        .iter()
        .map(|text| {
            propose_raw_rafsi(
                text.clone(),
                (),
                crate::RafsiOrigin::Pinned,
                crate::NameHyphenConstraint::Generated,
            )
        })
        .collect::<Option<Vec<_>>>()?;
    bond_lujvo_build_parts(&parts)
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|parts| parts.len() >= 2))]
pub(crate) fn bond_lujvo_build_parts(parts: &[LujvoBuildPart]) -> Option<Vec<String>> {
    let mode = if parts
        .last()
        .is_some_and(|part| ends_with_consonant(part.as_text()))
    {
        LujvoBuildMode::Cmevla
    } else {
        LujvoBuildMode::Lujvo
    };
    let choices = parts
        .iter()
        .cloned()
        .map(|part| vec![part])
        .collect::<Vec<_>>();
    choose_best_lujvo_candidate_from_parts(mode, &choices, &CancellationToken::never())
        .expect("the cancellation token stays clear")
        .map(|candidate| {
            candidate
                .parts
                .iter()
                .map(|part| part.as_str().to_owned())
                .collect()
        })
}

/// Segment `text` into at most one bare word.
///
/// An interrupt is propagated as an error, never turned into "no word":
/// a cancelled segmentation says nothing about the spelling.
#[requires(true)]
#[ensures(true)]
pub fn single_bare_word(
    text: &str,
    cancellation: &CancellationToken,
) -> Result<Option<crate::Word>, crate::MorphologyError> {
    single_bare_word_with_cache(text, cancellation, None)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn single_bare_word_with_cache(
    text: &str,
    cancellation: &CancellationToken,
    cache: Option<crate::segment::MorphologyRecognitionCache>,
) -> Result<Option<crate::Word>, crate::MorphologyError> {
    Ok(single_bare_word_detailed_with_cache(text, cancellation, cache)?.ok())
}

/// Why a text is not one bare word. Offsets are character offsets in the text.
#[invariant(::Invalid { .. } => true)]
#[invariant(::UnitCount { count, .. } => *count != 1)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SingleWordFailure {
    /// The morphology rejected the text with this error at `char_start`.
    Invalid {
        kind: crate::MorphologyErrorKind,
        char_start: usize,
    },
    /// The morphology rejected the text with an error that has no kind,
    /// such as an unterminated quotation.
    Unparsed,
    /// The text is `count` units, not one. The first unit ends at
    /// `first_unit_end`.
    UnitCount { count: usize, first_unit_end: usize },
    /// The text is one unit, and that unit is not a bare word.
    NotBareWord,
}

/// The same parse as [`single_bare_word_with_cache`], with the reason when
/// the text is not one bare word. The outer error is only an interruption.
#[requires(true)]
#[ensures(ret.as_ref().is_err_and(|error| error.is_interrupted()) || ret.is_ok())]
pub(crate) fn single_bare_word_detailed_with_cache(
    text: &str,
    cancellation: &CancellationToken,
    cache: Option<crate::segment::MorphologyRecognitionCache>,
) -> Result<Result<crate::Word, SingleWordFailure>, crate::MorphologyError> {
    let options = crate::MorphologyOptions::default().with_cancellation(cancellation);
    let words = match crate::segment_words_attempt_with_cache(text, &options, None, cache)
        .into_data()
        .result
    {
        Ok(words) => words,
        Err(error) if error.is_interrupted() => return Err(error),
        Err(crate::MorphologyError::Invalid {
            kind, char_start, ..
        }) => return Ok(Err(new!(SingleWordFailure::Invalid { kind, char_start }))),
        Err(_) => return Ok(Err(new!(SingleWordFailure::Unparsed))),
    };
    let [word_like] = words.as_slice() else {
        let first_unit_end = words.first().map_or(0, |unit| {
            unit.source_spans()
                .iter()
                .map(|span| span.char_end)
                .max()
                .unwrap_or(0)
        });
        return Ok(Err(new!(SingleWordFailure::UnitCount {
            count: words.len(),
            first_unit_end,
        })));
    };
    Ok(word_like
        .bare_word()
        .cloned()
        .ok_or(new!(SingleWordFailure::NotBareWord)))
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret -> !word_text.is_empty())]
pub(crate) fn is_valid_lujvo_candidate_word(word_text: &str) -> bool {
    matches!(
        single_bare_word(word_text, &CancellationToken::never()),
        Ok(Some(word)) if word.kind() == crate::WordKind::Lujvo
    )
}

#[requires(true)]
#[ensures(true)]
pub fn ends_with_consonant(word_text: &str) -> bool {
    word_text.chars().last().is_some_and(is_consonant)
}

#[requires(true)]
#[ensures(true)]
pub fn ends_with_vowel(word_text: &str) -> bool {
    word_text.chars().last().is_some_and(is_vowel)
}

#[requires(true)]
#[ensures(true)]
pub fn rafsi_shape(text: &str) -> RafsiShape {
    let mut pattern = text.chars().map(classify_syllable_char);
    let first = pattern.next().flatten();
    let second = pattern.next().flatten();
    let third = pattern.next().flatten();
    let fourth = pattern.next().flatten();
    let fifth = pattern.next().flatten();
    let sixth = pattern.next().flatten();
    match (first, second, third, fourth, fifth, sixth) {
        (Some('C'), Some('V'), Some('C'), Some('C'), Some('V'), None) => RafsiShape::Cvccv,
        (Some('C'), Some('V'), Some('C'), Some('C'), None, None) => RafsiShape::Cvcc,
        (Some('C'), Some('C'), Some('V'), Some('C'), Some('V'), None) => RafsiShape::Ccvcv,
        (Some('C'), Some('C'), Some('V'), Some('C'), None, None) => RafsiShape::Ccvc,
        (Some('C'), Some('V'), Some('C'), None, None, None) => RafsiShape::Cvc,
        (Some('C'), Some('V'), Some('\''), Some('V'), None, None) => RafsiShape::CvhV,
        (Some('C'), Some('C'), Some('V'), None, None, None) => RafsiShape::Ccv,
        (Some('C'), Some('V'), Some('V'), None, None, None) => RafsiShape::Cvv,
        _ => RafsiShape::Other,
    }
}

/// Return every short rafsi a gismu of this shape may claim under CLL 4.6.
///
/// Purely phonotactic: whether a form is already assigned to another word is a
/// dictionary question, answered by `jbotci_dictionary::Dictionary`.
/// Input that is not a well-formed CVCCV or CCVCV gismu yields no forms.
#[requires(true)]
#[ensures(GismuShape::classify(gismu).is_none() -> ret.is_empty())]
#[ensures(
    ret.windows(2).all(|pair| pair[0].form < pair[1].form),
    "forms are returned sorted by spelling with duplicates removed"
)]
pub fn possible_short_rafsi_forms(gismu: &str) -> Vec<ShortRafsiForm> {
    let Some(shape) = GismuShape::classify(gismu) else {
        return Vec::new();
    };
    let letters = gismu.chars().collect::<Vec<_>>();
    let mut forms = Vec::new();
    match shape {
        GismuShape::Cvccv => {
            push_short_rafsi(
                &mut forms,
                ShortRafsiShape::Cvc,
                String::from_iter([letters[0], letters[1], letters[2]]),
            );
            push_short_rafsi(
                &mut forms,
                ShortRafsiShape::Cvc,
                String::from_iter([letters[0], letters[1], letters[3]]),
            );
            push_short_rafsi(
                &mut forms,
                ShortRafsiShape::Cvv,
                String::from_iter([letters[0], letters[1], '\'', letters[4]]),
            );
            push_cvv_without_apostrophe(&mut forms, letters[0], letters[1], letters[4]);
            push_ccv_if_initial(&mut forms, letters[2], letters[3], letters[4]);
            push_ccv_if_initial(&mut forms, letters[0], letters[2], letters[1]);
        }
        GismuShape::Ccvcv => {
            push_short_rafsi(
                &mut forms,
                ShortRafsiShape::Cvc,
                String::from_iter([letters[0], letters[2], letters[3]]),
            );
            push_short_rafsi(
                &mut forms,
                ShortRafsiShape::Cvc,
                String::from_iter([letters[1], letters[2], letters[3]]),
            );
            push_short_rafsi(
                &mut forms,
                ShortRafsiShape::Cvv,
                String::from_iter([letters[0], letters[2], '\'', letters[4]]),
            );
            push_cvv_without_apostrophe(&mut forms, letters[0], letters[2], letters[4]);
            push_short_rafsi(
                &mut forms,
                ShortRafsiShape::Cvv,
                String::from_iter([letters[1], letters[2], '\'', letters[4]]),
            );
            push_cvv_without_apostrophe(&mut forms, letters[1], letters[2], letters[4]);
            push_ccv_if_initial(&mut forms, letters[0], letters[1], letters[2]);
        }
    }
    forms.sort_by(|left, right| left.form.cmp(&right.form));
    forms.dedup_by(|left, right| left.form == right.form);
    forms
}

#[requires(shape.matches_form(&form))]
#[ensures(output.len() == old(output.len()) + 1)]
fn push_short_rafsi(output: &mut Vec<ShortRafsiForm>, shape: ShortRafsiShape, form: String) {
    output.push(new!(ShortRafsiForm {
        form: form,
        shape: shape,
    }));
}

/// Push the apostrophe-free CVV rafsi, which exists only for the four
/// diphthongs `ai`, `ei`, `oi`, and `au` (CLL 4.6).
#[requires(is_consonant(consonant))]
#[requires(is_vowel(first_vowel) && is_vowel(second_vowel))]
#[ensures(output.len() <= old(output.len()) + 1)]
fn push_cvv_without_apostrophe(
    output: &mut Vec<ShortRafsiForm>,
    consonant: char,
    first_vowel: char,
    second_vowel: char,
) {
    if matches!(
        (first_vowel, second_vowel),
        ('a', 'i') | ('e', 'i') | ('o', 'i') | ('a', 'u')
    ) {
        push_short_rafsi(
            output,
            ShortRafsiShape::Cvv,
            String::from_iter([consonant, first_vowel, second_vowel]),
        );
    }
}

/// Push a CCV rafsi only when its consonant pair is a permissible initial
/// cluster, since a CCV rafsi may begin a lujvo.
#[requires(is_consonant(first) && is_consonant(second))]
#[requires(is_vowel(vowel))]
#[ensures(output.len() <= old(output.len()) + 1)]
fn push_ccv_if_initial(output: &mut Vec<ShortRafsiForm>, first: char, second: char, vowel: char) {
    if consonant_pair_class(first, second) == Some(ConsonantPairClass::Initial) {
        push_short_rafsi(
            output,
            ShortRafsiShape::Ccv,
            String::from_iter([first, second, vowel]),
        );
    }
}

#[requires(true)]
#[ensures(true)]
pub fn is_vowel(value: char) -> bool {
    matches!(value, 'a' | 'e' | 'i' | 'o' | 'u')
}

#[requires(true)]
#[ensures(true)]
pub fn is_consonant(value: char) -> bool {
    matches!(
        value,
        'b' | 'c'
            | 'd'
            | 'f'
            | 'g'
            | 'j'
            | 'k'
            | 'l'
            | 'm'
            | 'n'
            | 'p'
            | 'r'
            | 's'
            | 't'
            | 'v'
            | 'x'
            | 'z'
    )
}

#[requires(true)]
#[ensures(true)]
pub fn consonant_pair_class(first: char, second: char) -> Option<ConsonantPairClass> {
    crate::segment::consonant_pair_class(first, second)
}

#[requires(true)]
#[ensures(true)]
fn classify_syllable_char(value: char) -> Option<char> {
    if is_vowel(value) {
        Some('V')
    } else if is_consonant(value) {
        Some('C')
    } else if value == '\'' {
        Some('\'')
    } else if value == 'y' {
        Some('Y')
    } else {
        None
    }
}

#[requires(true)]
#[ensures(true)]
fn lujvo_score(lujvo_text: &str, rafsi_sequence: &[LujvoCandidateSegment]) -> i32 {
    let total_length = lujvo_text.chars().count() as i32;
    let apostrophe_count = lujvo_text.chars().filter(|value| *value == '\'').count() as i32;
    let hyphen_count = rafsi_sequence
        .iter()
        .filter(|part| matches!(part.as_data(), data!(LujvoCandidateSegment::Hyphen { .. })))
        .count() as i32;
    let rafsi_shape_score = rafsi_sequence
        .iter()
        .filter_map(|part| match part.as_data() {
            data!(LujvoCandidateSegment::Rafsi { text, .. }) => Some(rafsi_shape(text).score()),
            data!(LujvoCandidateSegment::Hyphen { .. }) => None,
        })
        .sum::<i32>();
    let vowel_count = lujvo_text.chars().filter(|value| is_vowel(*value)).count() as i32;
    1000 * total_length - 500 * apostrophe_count + 100 * hyphen_count
        - 10 * rafsi_shape_score
        - vowel_count
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires, try_new};

    use super::*;

    #[requires(!text.is_empty())]
    #[ensures(ret.as_text() == text)]
    fn rafsi(text: &str) -> LujvoBuildPart {
        propose_raw_rafsi(
            text.to_owned(),
            (),
            crate::RafsiOrigin::Pinned,
            crate::NameHyphenConstraint::Generated,
        )
        .unwrap()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bonds_cvv_initial_rafsi_with_r_or_n() {
        assert_eq!(
            bond_rafsis(&["bau".to_owned(), "gri".to_owned(), "kla".to_owned()]),
            Some(vec![
                "bau".to_owned(),
                "r".to_owned(),
                "gri".to_owned(),
                "kla".to_owned()
            ])
        );
        assert_eq!(
            bond_rafsis(&["bau".to_owned(), "rok".to_owned()]),
            Some(vec!["bau".to_owned(), "n".to_owned(), "rok".to_owned()])
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_prescribed_hyphen_in_the_last_position_bonds_nothing() {
        // A prescribed hyphen belongs to a following part. In the last
        // position there is none, so bonding refuses instead of dropping
        // the hyphen silently.
        let parts = vec![
            rafsi("kla"),
            rafsi("dut").with_hyphen_constraint(crate::NameHyphenConstraint::Prescribed {
                hyphen: crate::BondingHyphen::Y,
            }),
        ];
        assert_eq!(bond_lujvo_build_parts(&parts), None);
        let candidate = choose_best_lujvo_candidate_from_parts(
            LujvoBuildMode::Lujvo,
            &[vec![parts[0].clone()], vec![parts[1].clone()]],
            &crate::CancellationToken::never(),
        )
        .expect("bonding is not interrupted");
        assert_eq!(candidate, None);
        // In a non-last position the prescribed hyphen is copied.
        let parts = vec![parts[1].clone(), rafsi("kla")];
        assert_eq!(
            bond_lujvo_build_parts(&parts),
            Some(vec!["dut".to_owned(), "y".to_owned(), "kla".to_owned()])
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bonding_and_the_reader_agree_before_an_extended_rafsi() {
        // The BPFK joint rule (gencmu initial-rafsi, from camxes.peg):
        // a short rafsi directly before an extended rafsi or a
        // borrowing takes a `y`-family hyphen. For each kind in
        // `any_extended_rafsi`, bonding writes that hyphen and the
        // readers split the bonded word at exactly that joint: the
        // lujvo reader's parts and the cmevla reader's candidates
        // both keep the two pieces apart.
        let cases: Vec<(Vec<LujvoBuildPart>, Vec<String>, bool)> = vec![
            // A fu'ivla stem: `dut` before `ku'ark`.
            (
                vec![rafsi("dut"), rafsi("ku'ark"), rafsi("kla")],
                vec!["dut".to_owned(), "ku'ark".to_owned(), "kla".to_owned()],
                true,
            ),
            // A final fu'ivla: `baj` before `ba'alto`.
            (
                vec![rafsi("baj"), rafsi("ba'alto")],
                vec!["baj".to_owned(), "ba'alto".to_owned()],
                true,
            ),
            // A fu'ivla rafsi in plain rafsi form: `dut` before
            // `ku'ark` offered as a rafsi.
            (
                vec![rafsi("dut"), rafsi("ku'ark"), rafsi("kla")],
                vec!["dut".to_owned(), "ku'ark".to_owned(), "kla".to_owned()],
                true,
            ),
            // An extended brivla rafsi: `dut` before the brivla head
            // `klama`, which stands before its own `'y`.
            (
                vec![
                    rafsi("dut"),
                    crate::RafsiCandidate::propose(
                        "klama".to_owned(),
                        vec![crate::RafsiFormKind::Extended {
                            kind: crate::ExtendedRafsiKind::BrivlaHead,
                        }],
                        (),
                        crate::RafsiOrigin::Kept,
                        crate::NameHyphenConstraint::Generated,
                    )
                    .unwrap(),
                    rafsi("baj"),
                    rafsi("kla"),
                ],
                vec![
                    "dut".to_owned(),
                    "klama".to_owned(),
                    "baj".to_owned(),
                    "kla".to_owned(),
                ],
                // The typed reader keeps the genuine B head in either domain.
                true,
            ),
        ];
        for (parts, expected_texts, cmevla_agrees) in cases {
            assert!(
                parts[1].permitted_roles().iter().any(|kind| matches!(
                    kind,
                    crate::RafsiFormKind::Extended { .. } | crate::RafsiFormKind::FinalFuhivla
                )),
                "{parts:?} is an extended rafsi"
            );
            let bonded =
                bond_lujvo_build_parts(&parts).unwrap_or_else(|| panic!("{parts:?} bonds"));
            let hyphen = &bonded[1];
            assert!(
                crate::BondingHyphen::from_text(hyphen)
                    .is_some_and(crate::BondingHyphen::is_y_family),
                "{bonded:?} takes a y-family hyphen at the joint"
            );
            let word = bonded.concat();
            // The lujvo reader splits the bonded word into the built
            // pieces with that hyphen between the first two.
            let parsed = crate::parse_lujvo_word_parts(&word)
                .unwrap_or_else(|| panic!("{word} parses as a lujvo"));
            let parsed_texts = parsed
                .iter()
                .filter(|part| matches!(part, crate::LujvoPart::Rafsi(_)))
                .map(|part| crate::canonicalize_text(part.phonemes().as_str()))
                .collect::<Vec<_>>();
            assert_eq!(parsed_texts, expected_texts, "{word}");
            // The cmevla reader agrees: one of its candidate splits
            // has the same pieces.
            let token = CancellationToken::never();
            let parsed_word = single_bare_word(&word, &token).unwrap().unwrap();
            let cmevla_texts = crate::brivla_rafsi_plan_from_word(&parsed_word, &token)
                .unwrap()
                .into_iter()
                .filter_map(|plan| plan.as_plan().parts())
                .map(|candidate| {
                    candidate
                        .iter()
                        .filter(|part| matches!(part, crate::LujvoPart::Rafsi(_)))
                        .map(|part| crate::canonicalize_text(part.phonemes().as_str()))
                        .collect::<Vec<_>>()
                })
                .collect::<Vec<_>>();
            assert!(
                !cmevla_agrees || cmevla_texts.contains(&expected_texts),
                "{word} splits as {expected_texts:?} in the cmevla reader: {cmevla_texts:?}"
            );
        }
        // An ordinary rafsi after a short rafsi takes no `y` hyphen
        // at this joint: the rule is only before an extended rafsi.
        // `bang` is an ordinary CVC rafsi, not a fu'ivla rafsi, even
        // though a fu'ivla could share its letters.
        let ordinary = vec![rafsi("dut"), rafsi("kla")];
        assert!(!ordinary[1].permitted_roles().iter().any(|kind| matches!(
            kind,
            crate::RafsiFormKind::Extended { .. } | crate::RafsiFormKind::FinalFuhivla
        )));
        assert_eq!(
            bond_lujvo_build_parts(&ordinary),
            Some(vec!["dut".to_owned(), "kla".to_owned()])
        );
        let ordinary = vec![rafsi("loj"), rafsi("bang")];
        assert!(!ordinary[1].permitted_roles().iter().any(|kind| matches!(
            kind,
            crate::RafsiFormKind::Extended { .. } | crate::RafsiFormKind::FinalFuhivla
        )));
        assert_eq!(
            bond_lujvo_build_parts(&ordinary),
            Some(vec!["loj".to_owned(), "bang".to_owned()])
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn inserts_y_for_impermissible_consonant_pair() {
        assert_eq!(
            bond_rafsis(&["jbon".to_owned(), "bau".to_owned()]),
            Some(vec!["jbon".to_owned(), "y".to_owned(), "bau".to_owned()])
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn textual_lujvo_helpers_reject_empty_parts() {
        assert_eq!(bond_rafsis(&[String::new(), "jbo".to_owned()]), None);
        assert_eq!(
            choose_best_lujvo_candidate(
                LujvoBuildMode::Lujvo,
                &[vec![String::new(), "jbo".to_owned()]],
            ),
            None
        );
        assert!(
            propose_raw_rafsi(
                String::new(),
                (),
                crate::RafsiOrigin::Pinned,
                crate::NameHyphenConstraint::Generated
            )
            .is_none()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_lujvo_candidates_need_valid_lujvo_shape() {
        assert!(is_valid_lujvo_candidate_word("jbogri"));
        assert!(is_valid_lujvo_candidate_word("soirsai"));
        assert!(is_valid_lujvo_candidate_word("ro'inre'o"));
        assert!(is_valid_lujvo_candidate_word("jetcybolxada"));
        assert!(!is_valid_lujvo_candidate_word("babau"));
        assert!(!is_valid_lujvo_candidate_word("soisai"));
        assert!(!is_valid_lujvo_candidate_word("xlamkai"));
        assert!(!is_valid_lujvo_candidate_word("xlaglymlu"));
        assert!(!is_valid_lujvo_candidate_word("kerlyu'ukerlo"));
    }

    #[requires(true)]
    #[ensures(true)]
    fn short_rafsi_spellings(gismu: &str) -> Vec<String> {
        possible_short_rafsi_forms(gismu)
            .into_iter()
            .map(|form| form.into_data().form)
            .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn derives_every_cvccv_short_rafsi() {
        // CLL 4.6: `sakli` yields both CVC forms, the CV'V form, the
        // apostrophe-free `ai` diphthong form, and both permissible CCV forms.
        assert_eq!(
            short_rafsi_spellings("sakli"),
            vec!["kli", "sa'i", "sai", "sak", "sal", "ska"]
        );
        assert_eq!(
            possible_short_rafsi_forms("sakli")
                .into_iter()
                .map(|form| form.shape)
                .collect::<Vec<_>>(),
            vec![
                ShortRafsiShape::Ccv,
                ShortRafsiShape::Cvv,
                ShortRafsiShape::Cvv,
                ShortRafsiShape::Cvc,
                ShortRafsiShape::Cvc,
                ShortRafsiShape::Ccv,
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn derives_every_ccvcv_short_rafsi() {
        // Either initial consonant heads a CVC and a CV'V form, and the
        // initial cluster itself heads one CCV form.
        assert_eq!(
            short_rafsi_spellings("bridi"),
            vec!["bi'i", "bid", "bri", "ri'i", "rid"]
        );
        // `blaci` additionally yields apostrophe-free forms, since `ai` is one
        // of the four diphthongs that need no apostrophe.
        assert_eq!(
            short_rafsi_spellings("blaci"),
            vec!["ba'i", "bac", "bai", "bla", "la'i", "lac", "lai"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn skips_ccv_forms_with_impermissible_initial_clusters() {
        // `banli` yields neither `nli` nor `bna`: `nl` and `bn` may not begin a
        // Lojban word, so no lujvo could ever use those rafsi.
        assert_eq!(
            short_rafsi_spellings("banli"),
            vec!["ba'i", "bai", "bal", "ban"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn non_gismu_shapes_derive_no_short_rafsi() {
        for word in [
            "",
            "sakl",
            "sakliu",
            "coi",
            "jetcybolxada",
            "sákli",
            "sa,kli",
            // `rafsi_shape` alone would read this as CVCCV and stop at the
            // space; a gismu is exactly five letters.
            "toldu ",
            "toldu!",
            "not lojban at all",
        ] {
            assert!(
                possible_short_rafsi_forms(word).is_empty(),
                "{word} is not a gismu"
            );
            assert_eq!(GismuShape::classify(word), None, "{word} is not a gismu");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn short_rafsi_shapes_validate_the_whole_spelling() {
        for (shape, form) in [
            (ShortRafsiShape::Cvc, "sal"),
            (ShortRafsiShape::Ccv, "ska"),
            (ShortRafsiShape::Cvv, "sa'i"),
            (ShortRafsiShape::Cvv, "sai"),
            (ShortRafsiShape::Cvv, "sei"),
            (ShortRafsiShape::Cvv, "soi"),
            (ShortRafsiShape::Cvv, "sau"),
        ] {
            assert!(shape.matches_form(form), "{shape:?} should accept {form}");
        }

        for (shape, form) in [
            // Trailing text must be rejected: `rafsi_shape` alone stops at the
            // first character it does not recognize.
            (ShortRafsiShape::Cvc, "sal!"),
            (ShortRafsiShape::Cvc, "sal!!!!"),
            (ShortRafsiShape::Cvv, "sa'i "),
            // Only ai, ei, oi, and au need no apostrophe.
            (ShortRafsiShape::Cvv, "sae"),
            (ShortRafsiShape::Cvv, "sia"),
            // Wrong length.
            (ShortRafsiShape::Cvc, "sa"),
            (ShortRafsiShape::Cvc, "salk"),
            (ShortRafsiShape::Ccv, ""),
            // A CCV rafsi may begin a lujvo, so its cluster must be initial.
            (ShortRafsiShape::Ccv, "nra"),
            (ShortRafsiShape::Ccv, "bna"),
            // Wrong letter classes for the declared shape.
            (ShortRafsiShape::Cvc, "ska"),
            (ShortRafsiShape::Ccv, "sal"),
            (ShortRafsiShape::Cvv, "sal"),
            (ShortRafsiShape::Cvc, "sái"),
        ] {
            assert!(!shape.matches_form(form), "{shape:?} should reject {form}");
        }

        assert!(
            try_new!(ShortRafsiForm {
                form: "sal!".to_owned(),
                shape: ShortRafsiShape::Cvc,
            })
            .is_err()
        );
        assert!(
            try_new!(ShortRafsiForm {
                form: "sae".to_owned(),
                shape: ShortRafsiShape::Cvv,
            })
            .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn classifies_both_gismu_shapes() {
        assert_eq!(GismuShape::classify("sakli"), Some(GismuShape::Cvccv));
        assert_eq!(GismuShape::classify("blaci"), Some(GismuShape::Ccvcv));
        // Derivation is pure phonotactics: a well-shaped word that no
        // dictionary lists still yields its short rafsi.
        assert_eq!(GismuShape::classify("toldu"), Some(GismuShape::Cvccv));
        assert_eq!(short_rafsi_spellings("toldu"), vec!["to'u", "tod", "tol"]);
    }
}
