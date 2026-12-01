#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_invariant, invariant, new, requires};
use jbotci_interrupt::CancellationToken;
use serde::{Deserialize, Serialize};

pub use crate::segment::ConsonantPairClass;

crate::define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum LujvoBuildMode {
        Lujvo => ("LUJVO", "lujvo"),
        Cmevla => ("CMEVLA", "cmevla"),
    }
}

#[invariant(!word.is_empty())]
#[invariant(!parts.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LujvoCandidate {
    pub word: String,
    pub parts: Vec<String>,
    pub score: i32,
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

#[invariant(true)]
#[invariant(::Rafsi(text) => !text.is_empty())]
#[invariant(::BrivlaCore(text) => !text.is_empty())]
// `hyphen_for_build_part_pair` adds the hyphen after a stem with no test:
// `y` after a consonant and `'y` after a vowel. So a stem must be one that
// the morphology reads as a fu'ivla rafsi before that hyphen. That
// check runs the recognizer, so it is expensive. bityzba allows one invariant
// for each variant, so the cheap non-empty check is part of this one.
#[expensive_invariant(::FuhivlaStem(text) => !text.is_empty() && crate::is_fuhivla_rafsi_form(text))]
#[invariant(::RafsiWithHyphen { text, hyphen } => !text.is_empty() && is_bonding_hyphen(hyphen), "a prescribed hyphen is a bonding hyphen after a non-empty rafsi")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum LujvoBuildPart {
    Rafsi(String),
    FuhivlaStem(String),
    BrivlaCore(String),
    /// A rafsi whose following hyphen is prescribed, not chosen by the
    /// bonding rules. It copies a joint that an existing lujvo already
    /// wrote, so the built word keeps that joint exactly.
    RafsiWithHyphen {
        text: String,
        hyphen: String,
    },
}

impl LujvoBuildPart {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn as_text(&self) -> &str {
        match self.as_data() {
            data!(LujvoBuildPart::Rafsi(text))
            | data!(LujvoBuildPart::FuhivlaStem(text))
            | data!(LujvoBuildPart::BrivlaCore(text)) => text,
            data!(LujvoBuildPart::RafsiWithHyphen { text, .. }) => text,
        }
    }

    /// The hyphen this part prescribes after itself, when it carries one.
    #[requires(true)]
    #[ensures(ret.is_none_or(|hyphen| is_bonding_hyphen(hyphen)))]
    fn prescribed_hyphen(&self) -> Option<&str> {
        match self.as_data() {
            data!(LujvoBuildPart::RafsiWithHyphen { hyphen, .. }) => Some(hyphen),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_brivla_core(&self) -> bool {
        matches!(self.as_data(), data!(LujvoBuildPart::BrivlaCore(_)))
    }
}

#[requires(true)]
#[ensures(choices.iter().flatten().any(|text| text.is_empty()) -> ret.is_none())]
pub fn choose_best_lujvo_candidate(
    mode: LujvoBuildMode,
    choices: &[Vec<String>],
) -> Option<LujvoCandidate> {
    if choices.iter().flatten().any(|text| text.is_empty()) {
        return None;
    }
    let typed_choices = choices
        .iter()
        .map(|choice| {
            choice
                .iter()
                .cloned()
                .map(|text| new!(LujvoBuildPart::Rafsi(text)))
                .collect::<Vec<_>>()
        })
        .collect::<Vec<_>>();
    // Callers of this text API have no deadline. The jvozba builder passes its
    // own token into `choose_best_lujvo_candidate_from_parts`.
    choose_best_lujvo_candidate_from_parts(mode, &typed_choices, &CancellationToken::never())
        .expect("a token that no owner can set stays clear")
}

#[requires(true)]
#[ensures(true)]
pub fn choose_best_lujvo_candidate_from_parts(
    mode: LujvoBuildMode,
    choices: &[Vec<LujvoBuildPart>],
    cancellation: &CancellationToken,
) -> Result<Option<LujvoCandidate>, crate::MorphologyError> {
    choose_best_lujvo_candidate_from_parts_with_filter(mode, choices, cancellation, |_| true)
}

/// Filter parsed parts after they match the joined candidate. In
/// cmevla mode the parts are the name reader's decomposition of the
/// candidate, so a name the builder returns always decomposes back
/// into the parts that built it.
#[requires(true)]
#[ensures(true)]
pub fn choose_best_lujvo_candidate_from_parts_with_filter(
    mode: LujvoBuildMode,
    choices: &[Vec<LujvoBuildPart>],
    cancellation: &CancellationToken,
    mut accept: impl FnMut(&[crate::LujvoPart]) -> bool,
) -> Result<Option<LujvoCandidate>, crate::MorphologyError> {
    choose_best_candidate_from_parts(
        mode,
        choices,
        &mut Vec::new(),
        None,
        cancellation,
        &mut accept,
    )
}

#[requires(true)]
#[ensures(true)]
fn choose_best_candidate_from_parts<'a>(
    mode: LujvoBuildMode,
    choices: &'a [Vec<LujvoBuildPart>],
    selected: &mut Vec<&'a LujvoBuildPart>,
    best: Option<LujvoCandidate>,
    cancellation: &CancellationToken,
    accept: &mut impl FnMut(&[crate::LujvoPart]) -> bool,
) -> Result<Option<LujvoCandidate>, crate::MorphologyError> {
    let Some((next_choices, rest)) = choices.split_first() else {
        let Some(bonded) = bond_lujvo_build_part_refs(selected) else {
            return Ok(best);
        };
        let word = bonded.concat();
        let candidate = new!(LujvoCandidate {
            score: lujvo_score(&bonded),
            parts: bonded,
            word,
        });
        let is_valid = match mode {
            LujvoBuildMode::Lujvo => is_valid_lujvo_candidate(&candidate, cancellation, accept)?,
            LujvoBuildMode::Cmevla => is_valid_cmevla_candidate(&candidate, cancellation, accept)?,
        };
        if !is_valid {
            return Ok(best);
        }
        return Ok(Some(select_better_candidate(mode, best, candidate)));
    };

    let mut current_best = best;
    for choice in next_choices {
        selected.push(choice);
        current_best = choose_best_candidate_from_parts(
            mode,
            rest,
            selected,
            current_best,
            cancellation,
            accept,
        )?;
        selected.pop();
    }
    Ok(current_best)
}

#[requires(true)]
#[ensures(true)]
fn select_better_candidate(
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

#[requires(true)]
#[ensures(rafsis.iter().any(|text| text.is_empty()) -> ret.is_none())]
pub fn bond_rafsis(rafsis: &[String]) -> Option<Vec<String>> {
    if rafsis.iter().any(|text| text.is_empty()) {
        return None;
    }
    let parts = rafsis
        .iter()
        .cloned()
        .map(|text| new!(LujvoBuildPart::Rafsi(text)))
        .collect::<Vec<_>>();
    bond_lujvo_build_parts(&parts)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|parts| parts.len() >= 2))]
pub(crate) fn bond_lujvo_build_parts(parts: &[LujvoBuildPart]) -> Option<Vec<String>> {
    let part_refs = parts.iter().collect::<Vec<_>>();
    bond_lujvo_build_part_refs(&part_refs)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|parts| parts.len() >= 2))]
fn bond_lujvo_build_part_refs(parts: &[&LujvoBuildPart]) -> Option<Vec<String>> {
    if parts.len() < 2 {
        return None;
    }
    // A prescribed hyphen belongs to a following part. In the last
    // position there is none, so the prescription cannot be honored.
    if parts
        .last()
        .is_some_and(|part| part.prescribed_hyphen().is_some())
    {
        return None;
    }
    let first_part = *parts.first()?;
    let first = first_part.as_text();
    let second = parts.get(1)?.as_text();
    let mut bonded = Vec::with_capacity(parts.len() * 2);
    bonded.push(first.to_owned());
    // A prescribed hyphen is the joint the parts already carry, so the
    // first-pair CVV rule does not also fire for that joint. Nor does
    // it fire before an extended rafsi: the BPFK joint rule requires
    // a `y`-family hyphen there, which the pair rule below writes, and
    // the two hyphens cannot both stand.
    if first_part.prescribed_hyphen().is_none()
        && !first_part.is_brivla_core()
        && !parts.get(1).is_some_and(|next| part_is_extended_rafsi(next, parts.len() == 2))
        && should_insert_cvv_hyphen(first, second, parts.len())
    {
        bonded.push(if second.starts_with('r') {
            "n".to_owned()
        } else {
            "r".to_owned()
        });
    }
    for (index, pair) in parts.windows(2).enumerate() {
        let previous = pair[0];
        let next = pair[1];
        // A prescribed hyphen wins over the pair rules for its joint.
        let hyphen = previous
            .prescribed_hyphen()
            .map(str::to_owned)
            .or_else(|| {
                hyphen_for_build_part_pair(previous, next, index + 2 == parts.len())
                    .map(str::to_owned)
            });
        if let Some(hyphen) = hyphen {
            bonded.push(hyphen);
        }
        bonded.push(next.as_text().to_owned());
    }
    // A joint that already carries a hyphen is not a tosmabru joint.
    if tosmabru(&bonded) && !bonded.get(1).is_some_and(|part| is_bonding_hyphen(part)) {
        bonded.insert(1, "y".to_owned());
    }
    Some(bonded)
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
    let options = crate::MorphologyOptions::default().with_cancellation(cancellation);
    let words = match crate::segment_words_with_modifiers_with_options_and_source_id(
        text, &options, None,
    ) {
        Ok(words) => words,
        Err(error) if error.is_interrupted() => return Err(error),
        Err(_) => return Ok(None),
    };
    let [word_like] = words.as_slice() else {
        return Ok(None);
    };
    Ok(word_like.bare_word().cloned())
}

#[requires(true)]
#[ensures(ret -> !word_text.is_empty())]
pub fn is_valid_lujvo_candidate_word(word_text: &str) -> bool {
    matches!(
        single_bare_word(word_text, &CancellationToken::never()),
        Ok(Some(word)) if word.kind() == crate::WordKind::Lujvo
    )
}

#[requires(!candidate.word.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|valid| !valid || !candidate.parts.is_empty()) || ret.is_err())]
fn is_valid_lujvo_candidate(
    candidate: &LujvoCandidate,
    cancellation: &CancellationToken,
    accept: &mut impl FnMut(&[crate::LujvoPart]) -> bool,
) -> Result<bool, crate::MorphologyError> {
    // An interrupt is not an invalid spelling. The search must stop instead
    // of treating the flag as "try the next candidate".
    let Some(word) = single_bare_word(&candidate.word, cancellation)? else {
        return Ok(false);
    };
    if word.kind() != crate::WordKind::Lujvo {
        return Ok(false);
    }
    Ok(word.lujvo_parts().is_some_and(|parts| {
        lujvo_parts_match(parts.as_slice(), &candidate.parts) && accept(parts.as_slice())
    }))
}

/// Whether a candidate is exactly one bare cmevla, as the segmenter
/// decides, and its base decomposes through the cmevla reader into
/// exactly the parts that built it, accepted by the caller's filter.
/// The segmenter check uses the word the builder returns, so it
/// includes the `s` that `ensure_cmevla_word` adds to a vowel-final
/// base; the decomposition check uses the base itself, since an
/// added-`s` name is the one name that need not decompose.
#[requires(true)]
#[ensures(true)]
fn is_valid_cmevla_candidate(
    candidate: &LujvoCandidate,
    cancellation: &CancellationToken,
    accept: &mut impl FnMut(&[crate::LujvoPart]) -> bool,
) -> Result<bool, crate::MorphologyError> {
    let word_text = ensure_cmevla_word(&candidate.word);
    if !single_bare_word(&word_text, cancellation)?
        .is_some_and(|word| word.kind() == crate::WordKind::Cmevla)
    {
        return Ok(false);
    }
    Ok(
        crate::parse_cmevla_lujvo_word_part_candidates(&candidate.word)
            .iter()
            .any(|parts| lujvo_parts_match(parts, &candidate.parts) && accept(parts)),
    )
}

#[requires(true)]
#[ensures(true)]
fn lujvo_parts_match(actual: &[crate::LujvoPart], expected: &[String]) -> bool {
    actual.len() == expected.len()
        && actual
            .iter()
            .zip(expected)
            .all(|(part, expected)| crate::canonical_text_eq(part.phonemes().as_str(), expected))
}

#[requires(true)]
#[ensures(true)]
pub fn ensure_cmevla_word(word_text: &str) -> String {
    if is_cmevla(word_text) {
        word_text.to_owned()
    } else {
        format!("{word_text}s")
    }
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
pub fn is_bonding_hyphen(part: &str) -> bool {
    matches!(part, "y" | "y'" | "'y" | "'y'" | "r" | "n")
}

#[requires(true)]
#[ensures(ret == matches!(part, "y" | "y'" | "'y" | "'y'"))]
pub(crate) fn is_y_bonding_hyphen(part: &str) -> bool {
    matches!(part, "y" | "y'" | "'y" | "'y'")
}

#[requires(true)]
#[ensures(true)]
pub fn syllables_pattern(text: &str) -> Option<String> {
    text.chars().map(classify_syllable_char).collect()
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
pub fn is_cmevla(text: &str) -> bool {
    text.chars()
        .last()
        .is_some_and(|value| !matches!(value, 'a' | 'e' | 'i' | 'o' | 'u' | 'y' | '\''))
}

#[requires(true)]
#[ensures(true)]
pub fn consonant_pair_class(first: char, second: char) -> Option<ConsonantPairClass> {
    crate::segment::consonant_pair_class(first, second)
}

#[requires(true)]
#[ensures(ret == consonant_pair_class(first, second).is_some_and(ConsonantPairClass::is_permissible))]
pub fn permissible_consonant_pair(first: char, second: char) -> bool {
    consonant_pair_class(first, second).is_some_and(ConsonantPairClass::is_permissible)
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
fn needs_y_hyphen(previous: &str, next: &str) -> bool {
    let previous_shape = rafsi_shape(previous);
    let previous_tail = previous.chars().last();
    let next_head = next.chars().next();
    matches!(previous_shape, RafsiShape::Cvcc | RafsiShape::Ccvc)
        || matches!(
            (previous_tail, next_head),
            (Some(left), Some(right))
                if is_consonant(left)
                    && is_consonant(right)
                    && consonant_pair_class(left, right) == Some(ConsonantPairClass::Forbidden)
        )
        || (previous_tail == Some('n')
            && (next.starts_with("ts")
                || next.starts_with("tc")
                || next.starts_with("dz")
                || next.starts_with("dj")))
}

#[requires(true)]
#[ensures(ret.is_none_or(|hyphen| is_bonding_hyphen(hyphen)))]
fn y_hyphen_for_pair(previous: &str, next: &str) -> Option<&'static str> {
    let previous_tail = previous.chars().last();
    let needs_hyphen = needs_y_hyphen(previous, next)
        || previous_tail.is_some_and(is_consonant) && starts_with_vowel_or_glide(next);
    needs_hyphen.then(|| {
        if starts_with_vowel_nucleus_after_y(next) {
            "y'"
        } else {
            "y"
        }
    })
}

/// Whether a build part is an extended rafsi or a borrowing in the
/// BPFK sense: a fu'ivla stem, a final fu'ivla, a fu'ivla rafsi, or an
/// extended brivla rafsi (a brivla head that will stand before `'y`).
/// A stem is an extended rafsi by kind. A brivla core is an extended
/// brivla rafsi where it does not end the word (it stands before its
/// own `'y`), and a fu'ivla where it does end the word: a final gismu
/// or lujvo core is a plain brivla core, not an extended rafsi, which
/// the fu'ivla rafsi form test on its text decides. A plain rafsi
/// is an extended rafsi only when the same predicate the readers use
/// (`is_fuhivla_rafsi_form`, over `is_fuhivla_rafsi_stem` and
/// `is_fuhivla_rafsi_head_before_apostrophe_y`) reads it as a fu'ivla
/// rafsi and its shape is no ordinary rafsi shape: an extended rafsi
/// is never CVC, CCV, CVV, CV'V or a long rafsi, so an ordinary rafsi
/// like `bang` is not one even though a fu'ivla could share its
/// letters. Bonding and the readers therefore cannot classify the
/// same joint differently.
#[requires(true)]
#[ensures(true)]
pub(crate) fn part_is_extended_rafsi(part: &LujvoBuildPart, is_final: bool) -> bool {
    match part.as_data() {
        data!(LujvoBuildPart::FuhivlaStem(_)) => true,
        data!(LujvoBuildPart::BrivlaCore(text)) => {
            !is_final || crate::is_fuhivla_rafsi_form(text)
        }
        data!(LujvoBuildPart::Rafsi(text)) => {
            crate::is_fuhivla_rafsi_form(text) && rafsi_shape(text) == RafsiShape::Other
        }
        data!(LujvoBuildPart::RafsiWithHyphen { text, .. }) => {
            crate::is_fuhivla_rafsi_form(text) && rafsi_shape(text) == RafsiShape::Other
        }
    }
}

/// Whether a build part is a short rafsi (CVC, CCV, CVV or CV'V):
/// the `y-less-rafsi` body of the BPFK grammar, a rafsi that carries
/// no `y` hyphen of its own.
#[requires(true)]
#[ensures(true)]
fn part_is_short_rafsi(part: &LujvoBuildPart) -> bool {
    matches!(
        part.as_data(),
        data!(LujvoBuildPart::Rafsi(_)) | data!(LujvoBuildPart::RafsiWithHyphen { .. })
    ) && matches!(
        rafsi_shape(part.as_text()),
        RafsiShape::Cvc | RafsiShape::Ccv | RafsiShape::Cvv | RafsiShape::CvhV
    )
}

/// The hyphen between two built parts.
///
/// First the left part chooses its hyphen: a consonant-final fu'ivla stem
/// takes `y`, and a vowel-final stem or full brivla core takes `'y`
/// (CLL 4.16). Then the BPFK joint rule: a short rafsi directly before
/// an extended rafsi or a borrowing takes a `y`-family hyphen. The
/// authority is the gencmu BPFK grammar's `initial-rafsi` rule
/// (grammars/lojban/bpfk/morphology.md, from camxes.peg at ilmentufa
/// 778ea138f7, printed in CLL 1.3.4 appendix A2):
/// `initial_rafsi <- extended_rafsi / y_rafsi / !any_extended_rafsi
/// y_less_rafsi !any_extended_rafsi`, with `any_extended_rafsi <-
/// fuhivla / extended_rafsi / stressed_extended_rafsi` — a short
/// unhyphenated rafsi cannot start or directly precede an extended
/// rafsi or borrowing. The cmevla reader's gate in `segment.rs` is
/// the same rule read backwards: a fu'ivla piece starts only at the
/// word start or after a `y`-family hyphen. Other parts follow the
/// rafsi pair rules. Then one rule applies to every hyphen that ends
/// in `y`: when the next part starts with a vowel nucleus, an
/// apostrophe follows the `y` (`spageti'y'enri`). A glide does not
/// start a nucleus, so `nel` + `y` + `iismu` takes none.
#[requires(true)]
#[ensures(ret.is_none_or(|hyphen| is_bonding_hyphen(hyphen)))]
#[ensures(ret.is_some_and(|hyphen| hyphen.ends_with('y')) -> !starts_with_vowel_nucleus_after_y(next.as_text()))]
fn hyphen_for_build_part_pair(
    previous: &LujvoBuildPart,
    next: &LujvoBuildPart,
    next_is_final: bool,
) -> Option<&'static str> {
    let previous_ends_with_vowel = previous.as_text().chars().last().is_some_and(is_vowel);
    let hyphen = if matches!(previous.as_data(), data!(LujvoBuildPart::FuhivlaStem(_))) {
        Some(if previous_ends_with_vowel { "'y" } else { "y" })
    } else if previous.is_brivla_core() && previous_ends_with_vowel {
        Some("'y")
    } else if part_is_short_rafsi(previous) && part_is_extended_rafsi(next, next_is_final) {
        Some(if previous_ends_with_vowel { "'y" } else { "y" })
    } else {
        y_hyphen_for_pair(previous.as_text(), next.as_text())
    };
    hyphen.map(|hyphen| apostrophe_after_y(hyphen, next.as_text()))
}

/// Add the apostrophe that a vowel nucleus needs after a `y` hyphen.
#[requires(is_bonding_hyphen(hyphen))]
#[ensures(is_bonding_hyphen(ret))]
fn apostrophe_after_y(hyphen: &'static str, next: &str) -> &'static str {
    if !starts_with_vowel_nucleus_after_y(next) {
        return hyphen;
    }
    match hyphen {
        "y" => "y'",
        "'y" => "'y'",
        other => other,
    }
}

#[requires(true)]
#[ensures(true)]
fn starts_with_vowel_or_glide(text: &str) -> bool {
    text.chars().next().is_some_and(is_vowel)
}

#[requires(true)]
#[ensures(true)]
fn starts_with_vowel_nucleus_after_y(text: &str) -> bool {
    let mut chars = text.chars();
    let Some(first) = chars.next() else {
        return false;
    };
    if !is_vowel(first) {
        return false;
    }
    !matches!(first, 'i' | 'u') || !chars.next().is_some_and(is_vowel)
}

#[requires(true)]
#[ensures(true)]
fn should_insert_cvv_hyphen(first_rafsi: &str, second: &str, rafsi_count: usize) -> bool {
    matches!(rafsi_shape(first_rafsi), RafsiShape::Cvv | RafsiShape::CvhV)
        && (rafsi_count > 2 || rafsi_shape(second) != RafsiShape::Ccv)
}

#[requires(true)]
#[ensures(true)]
fn tosmabru(parts: &[String]) -> bool {
    let Some(last_part) = parts.last() else {
        return false;
    };
    if is_cmevla(last_part) {
        return false;
    }
    // The first y-hyphen ends the leading joints. Before a vowel nucleus
    // the same hyphen is spelled "y'", so both spellings end the scan.
    if let Some(y_index) = parts
        .iter()
        .position(|part| matches!(part.as_str(), "y" | "y'"))
    {
        let heads = &parts[..y_index];
        return heads.len() > 1
            && heads
                .iter()
                .all(|part| rafsi_shape(part) == RafsiShape::Cvc)
            && heads
                .windows(2)
                .all(|pair| consonant_pair_is_rank_two(&pair[0], &pair[1]));
    }
    if rafsi_shape(last_part) == RafsiShape::Cvccv {
        let chars = last_part.chars().collect::<Vec<_>>();
        if chars.len() >= 4
            && is_consonant(chars[2])
            && is_consonant(chars[3])
            && consonant_pair_class(chars[2], chars[3]) == Some(ConsonantPairClass::Initial)
        {
            let heads = &parts[..parts.len().saturating_sub(1)];
            return !heads.is_empty()
                && heads
                    .iter()
                    .all(|part| rafsi_shape(part) == RafsiShape::Cvc)
                && parts
                    .windows(2)
                    .all(|pair| consonant_pair_is_rank_two(&pair[0], &pair[1]));
        }
    }
    false
}

#[requires(true)]
#[ensures(true)]
fn consonant_pair_is_rank_two(left: &str, right: &str) -> bool {
    matches!(
        (left.chars().last(), right.chars().next()),
        (Some(left_tail), Some(right_head))
            if is_consonant(left_tail)
                && is_consonant(right_head)
                && consonant_pair_class(left_tail, right_head) == Some(ConsonantPairClass::Initial)
    )
}

#[requires(true)]
#[ensures(true)]
fn lujvo_score(rafsi_sequence: &[String]) -> i32 {
    let lujvo_text = rafsi_sequence.concat();
    let total_length = lujvo_text.chars().count() as i32;
    let apostrophe_count = lujvo_text.chars().filter(|value| *value == '\'').count() as i32;
    let hyphen_count = rafsi_sequence
        .iter()
        .filter(|part| is_bonding_hyphen(part))
        .count() as i32;
    let rafsi_shape_score = rafsi_sequence
        .iter()
        .map(|part| rafsi_shape(part).score())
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
            new!(LujvoBuildPart::Rafsi("kla".to_owned())),
            new!(LujvoBuildPart::RafsiWithHyphen {
                text: "dut".to_owned(),
                hyphen: "y".to_owned(),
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
        let parts = vec![
            parts[1].clone(),
            new!(LujvoBuildPart::Rafsi("kla".to_owned())),
        ];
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
        let rafsi = |text: &str| new!(LujvoBuildPart::Rafsi(text.to_owned()));
        let cases: Vec<(Vec<LujvoBuildPart>, Vec<String>, bool)> = vec![
            // A fu'ivla stem: `dut` before `ku'ark`.
            (
                vec![
                    rafsi("dut"),
                    new!(LujvoBuildPart::FuhivlaStem("ku'ark".to_owned())),
                    rafsi("kla"),
                ],
                vec!["dut".to_owned(), "ku'ark".to_owned(), "kla".to_owned()],
                true,
            ),
            // A final fu'ivla: `baj` before `ba'alto`.
            (
                vec![
                    rafsi("baj"),
                    new!(LujvoBuildPart::BrivlaCore("ba'alto".to_owned())),
                ],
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
                    new!(LujvoBuildPart::BrivlaCore("klama".to_owned())),
                    rafsi("baj"),
                    rafsi("kla"),
                ],
                vec![
                    "dut".to_owned(),
                    "klama".to_owned(),
                    "baj".to_owned(),
                    "kla".to_owned(),
                ],
                // The cmevla reader has no medial full-gismu piece:
                // a name never contains one, so only the lujvo
                // reader agreement applies to this kind.
                false,
            ),
        ];
        for (parts, expected_texts, cmevla_agrees) in cases {
            assert!(
                part_is_extended_rafsi(&parts[1], parts.len() == 2),
                "{parts:?} is an extended rafsi"
            );
            let bonded = bond_lujvo_build_parts(&parts)
                .unwrap_or_else(|| panic!("{parts:?} bonds"));
            let hyphen = &bonded[1];
            assert!(
                is_y_bonding_hyphen(hyphen),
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
            let cmevla_texts = crate::parse_cmevla_lujvo_word_part_candidates(&word)
                .iter()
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
        assert!(!part_is_extended_rafsi(&ordinary[1], true));
        assert_eq!(
            bond_lujvo_build_parts(&ordinary),
            Some(vec!["dut".to_owned(), "kla".to_owned()])
        );
        let ordinary = vec![rafsi("loj"), rafsi("bang")];
        assert!(!part_is_extended_rafsi(&ordinary[1], true));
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
        assert!(try_new!(LujvoBuildPart::Rafsi(String::new())).is_err());
        assert!(try_new!(LujvoBuildPart::BrivlaCore(String::new())).is_err());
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
