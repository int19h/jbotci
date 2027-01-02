//! Lujvo composition and decomposition.

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, expensive_invariant, invariant, new, requires};
#[cfg(test)]
use jbotci_dictionary::normalize_lookup_query;
use jbotci_dictionary::{
    Dictionary, DictionaryLujvoSegmentKind, DictionaryLujvoSource, EntryIndex, LookupKey,
    LookupPatternError, RafsiSource, StoredKey, StoredKeyKind, WordType, fuivla_stem_rafsi,
};
use jbotci_interrupt::CancellationToken;
use jbotci_morphology::{
    BondingHyphen, GismuShape, LujvoBuildMode, LujvoCandidate, LujvoCandidateSegment,
    LujvoCandidateSegmentData, LujvoPart, MorphologyRecognitionCache, NameHyphenConstraint,
    RafsiCandidate, RafsiDomain, RafsiFormKind, RafsiOrigin, RafsiPlan, RafsiProposalErrorData,
    RafsiSpellingSession, RecognizedRafsiPlan, Word, WordData, WordKind, canonicalize_text,
    ends_with_consonant, is_fuhivla_rafsi_form, is_separator_character,
    normalize_lojban_input_text, propose_raw_rafsi, single_bare_word,
};
#[cfg(test)]
use jbotci_morphology::{brivla_rafsi_plan_from_word, find_name_rafsi_plan};
use serde::{Deserialize, Serialize};
use thiserror::Error;

/// A candidate names a requested source before occurrence qualification.
#[invariant(::Dictionary => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum CandidateSource {
    Dictionary { entry_index: EntryIndex },
    UnlistedGismuStem,
    UnlistedWord,
    ExplicitPinned,
}

type LujvoBuildPart = RafsiCandidate<CandidateSource>;

mod failure;
mod kept_joints;
mod name_source;
pub use failure::{
    CandidateFailure, CandidateFailureData, CoreFailure, CoreRule, FailedInput, FailedRule,
    FailureWitness, HyphenMismatch, JvozbaFailure, JvozbaFailureData, LeftFailure, LeftRule,
    OfferedForm, OrdinaryMismatch, PieceRule, RightFailure, RuleGroup, SearchSummary,
    SourceMismatch, SourceMismatchKind, SourceRule, UnreadEntry, WitnessPiece, WordKindMismatch,
    WordRule, role_name,
};
use failure::{RejectionLog, WitnessContext};
#[cfg(test)]
mod round16_tests;
#[cfg(test)]
use name_source::resolve_name_final_source;
use name_source::{NameSourcePolicy, SourceBinding};

#[invariant(::Lujvo => true)]
#[invariant(::Cmevla => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JvozbaMode {
    Lujvo,
    Cmevla,
}

impl From<JvozbaMode> for LujvoBuildMode {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: JvozbaMode) -> Self {
        match value {
            JvozbaMode::Lujvo => Self::Lujvo,
            JvozbaMode::Cmevla => Self::Cmevla,
        }
    }
}

#[invariant(::Word(_) => true)]
#[invariant(::DictionaryWord { .. } => true)]
#[invariant(::FixedRafsi(_) => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind", content = "value")]
pub enum JvozbaInput {
    Word(String),
    /// A word selected from this dictionary's results.
    DictionaryWord {
        entry_index: EntryIndex,
        word: String,
    },
    FixedRafsi(String),
}

#[invariant(!word.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JvozbaBuildResult {
    pub word: String,
    pub segments: Vec<JvozbaSegment>,
}

#[invariant(!text.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct JvozbaSegment {
    pub kind: JvozbaSegmentKind,
    pub text: String,
}

#[invariant(::Rafsi => true)]
#[invariant(::Hyphen => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JvozbaSegmentKind {
    Rafsi,
    Hyphen,
}

#[invariant(::RequiresAtLeastTwoInputs => true)]
#[invariant(::FixedRafsiEmpty => true)]
#[invariant(::FixedRafsiNotOneWord { .. } => true)]
#[invariant(::InvalidCharacter { .. } => true)]
#[invariant(::WordEmpty => true)]
#[invariant(::NonFinalUniversalLongRafsi { .. } => true)]
#[invariant(::NoFormForPosition { .. } => true)]
#[invariant(::NoDictionaryEntry { .. } => true)]
#[invariant(::AmbiguousFuivlaRafsi { .. } => true)]
#[invariant(::LujvoPartWithoutSource { .. } => true)]
#[invariant(::TooMuchWork { .. } => true)]
#[invariant(::Rejected { .. } => true)]
#[invariant(::NameStemAtLujvoEnd { .. } => true)]
#[invariant(::NoLojbanReading { .. } => true)]
#[invariant(::MissingGismuStem { .. } => true)]
#[invariant(::Interrupted => true)]
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum JvozbaError {
    #[error("jvozba requires at least two rafsi-producing inputs.")]
    RequiresAtLeastTwoInputs,
    #[error("Fixed rafsi cannot be empty.")]
    FixedRafsiEmpty,
    /// A fixed rafsi has a word break, such as the period in `kla.a`. A rafsi
    /// is part of one word.
    #[error("Fixed rafsi `{offending}` is more than one word.")]
    FixedRafsiNotOneWord { offending: String },
    /// A typed word or fixed rafsi has a character that gentufa rejects, such
    /// as `â` in `klâma` or `#` in `klama#`. The error names it, as vlacku
    /// does, rather than reading the text without it.
    #[error("Invalid Lojban word: {word} (unsupported character `{character}`).")]
    InvalidCharacter { word: String, character: char },
    #[error("A word input cannot be empty.")]
    WordEmpty,
    #[error("Fixed rafsi `{offending}` can only appear at the end of a lujvo.")]
    NonFinalUniversalLongRafsi { offending: String },
    /// A selected dictionary entry gives no form for this position: it has
    /// no listed rafsi with a reading that fits here, and its headword gives
    /// no form here either. The consonant-final advice does not apply,
    /// because a name build has no form to use either.
    #[error("{message}", message = render_no_form_message(word, *final_position))]
    NoFormForPosition { word: String, final_position: bool },
    /// A selected dictionary entry has no Lojban reading and no listed rafsi
    /// with one, so it gives no form in any position or mode.
    #[error("{message}", message = failure::render_unread_entry(entry))]
    NoLojbanReading { entry: UnreadEntry },
    #[error("The word `{word}` has no rafsi `{stem}`.")]
    MissingGismuStem { word: String, stem: String },
    #[error("More than one fu'ivla entry has the rafsi `{stem}`. Enter the full source word.")]
    AmbiguousFuivlaRafsi { stem: String },
    /// A lujvo input has a rafsi that names no dictionary word, so the build
    /// cannot expand the input into its source words.
    #[error("The rafsi `{part}` in `{word}` names no dictionary word.")]
    LujvoPartWithoutSource { word: String, part: String },
    #[error("No dictionary entry for `{offending}`.")]
    NoDictionaryEntry { offending: String },
    #[error(
        "Building a word from these inputs needs {amount} {}, above this build's limit of {limit}. Use fewer or shorter pieces.",
        measure.description()
    )]
    TooMuchWork {
        measure: JvozbaWorkMeasure,
        amount: u64,
        limit: u64,
    },
    /// The search ran to its end and found no word. `failure` says why.
    #[error("{message}", message = failure::render_failure(*mode, failure))]
    Rejected {
        mode: JvozbaMode,
        failure: JvozbaFailure,
    },
    /// A name ending in a bare gismu stem cannot end a lujvo: the stem
    /// has no final vowel, and guessing one would name a different word.
    #[error("The name stem `{part}` cannot end a lujvo, because its final vowel is unknown.")]
    NameStemAtLujvoEnd { part: String },
    /// The cancellation flag stopped morphology for one input piece.
    #[error("computation interrupted")]
    Interrupted,
}

/// What a refused build measured too much of.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum JvozbaWorkMeasure {
    /// Pieces to combine, after dictionary lujvo expand into their own.
    Pieces,
    /// Letters in the longest spelling the search could assemble.
    SpellingLetters,
    /// One placement is one piece of one complete candidate spelling.
    Placements,
}

impl JvozbaWorkMeasure {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn description(self) -> &'static str {
        match self {
            Self::Pieces => "pieces to combine",
            Self::SpellingLetters => "letters in one candidate word",
            Self::Placements => "spelling comparisons",
        }
    }
}

/// How much work one build may perform. Every figure is read from the plan
/// the shared candidate expansion produces, so it counts the real search
/// rather than the input's length: dictionary lujvo expand into their own
/// pieces, and a word contributes as many candidates as it has usable rafsi.
///
/// The caller chooses the figures. [`JvozbaBuildLimits::unlimited`] is what
/// [`build_best_jvozba_detailed`] has always done, searching whatever it is
/// given; a service answering within a deadline picks finite figures from its
/// own measurements instead. Even an unlimited build refuses a space whose
/// size overflows a 64-bit count, because such a search cannot finish.
#[invariant(*max_pieces >= 2)]
#[invariant(*max_placements > 0)]
#[invariant(*max_spelling_letters > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct JvozbaBuildLimits {
    pub max_pieces: usize,
    pub max_placements: u64,
    pub max_spelling_letters: usize,
}

impl JvozbaBuildLimits {
    /// No limit the caller cares about.
    #[requires(true)]
    #[ensures(ret.max_placements == u64::MAX)]
    pub fn unlimited() -> Self {
        new!(JvozbaBuildLimits {
            max_pieces: usize::MAX,
            max_placements: u64::MAX,
            max_spelling_letters: usize::MAX,
        })
    }
}

/// Preflight counts the longest offered bodies and one letter per joint.
/// The search also counts each actual ending, link, and added `s`.
/// `None` means that the preflight count overflows.
#[requires(true)]
#[ensures(choices.is_empty() -> ret == Some(0))]
fn preflight_spelling_letters(choices: &[Vec<LujvoBuildPart>]) -> Option<usize> {
    let hyphens = choices.len().saturating_sub(1);
    choices.iter().try_fold(hyphens, |letters, choice| {
        let longest = choice
            .iter()
            .map(|part| part.as_text().chars().count())
            .max()
            .unwrap_or(0);
        letters.checked_add(longest)
    })
}

/// Whether searching `choices` exhaustively would exceed `limit` placements.
/// The product is built with early exit, so an astronomically large space is
/// recognized without computing its size.
#[requires(limit > 0)]
#[ensures(choices.is_empty() -> !ret)]
fn placements_exceed_limit(choices: &[Vec<LujvoBuildPart>], limit: u64) -> bool {
    if choices.is_empty() {
        return false;
    }
    let mut placements = choices.len() as u64;
    for choice in choices {
        placements = match placements.checked_mul(choice.len() as u64) {
            Some(placements) if placements <= limit => placements,
            _ => return true,
        };
    }
    false
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|result| !result.word.is_empty()) || ret.is_err())]
pub fn build_best_jvozba_detailed(
    mode: JvozbaMode,
    dictionary: &Dictionary<'_>,
    raw_inputs: &[JvozbaInput],
    cancellation: &CancellationToken,
) -> Result<JvozbaBuildResult, JvozbaError> {
    build_best_jvozba_detailed_within(
        mode,
        dictionary,
        raw_inputs,
        JvozbaBuildLimits::unlimited(),
        cancellation,
    )
}

/// Build the best word `raw_inputs` can spell, doing no more work than
/// `limits` allows. The whole request is refused before the search starts,
/// because the search must visit every spelling before it can name the best
/// one: a half-searched space would yield a winner that is not the winner.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|result| !result.word.is_empty()) || ret.is_err())]
pub fn build_best_jvozba_detailed_within(
    mode: JvozbaMode,
    dictionary: &Dictionary<'_>,
    raw_inputs: &[JvozbaInput],
    limits: JvozbaBuildLimits,
    cancellation: &CancellationToken,
) -> Result<JvozbaBuildResult, JvozbaError> {
    build_best_jvozba_with_evaluator(
        mode,
        dictionary,
        raw_inputs,
        limits,
        cancellation,
        |mode, choices, context, limits, recognition| {
            kept_joints::search_with_local_switches(mode, context, choices, limits, recognition)
        },
    )
}

#[requires(true)]
#[ensures(true)]
fn build_best_jvozba_with_evaluator(
    mode: JvozbaMode,
    dictionary: &Dictionary<'_>,
    raw_inputs: &[JvozbaInput],
    limits: JvozbaBuildLimits,
    cancellation: &CancellationToken,
    evaluate: impl Fn(
        JvozbaMode,
        &[Vec<LujvoBuildPart>],
        &WitnessContext<'_, '_>,
        JvozbaBuildLimits,
        &RafsiSpellingSession<'_>,
    ) -> Result<jbotci_morphology::LujvoCandidate, JvozbaError>,
) -> Result<JvozbaBuildResult, JvozbaError> {
    let recognition = RafsiSpellingSession::new(cancellation);
    let plan_stage =
        jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new("jvozba.plan"));
    let mut plans = Vec::with_capacity(raw_inputs.len().min(limits.max_pieces));
    let mut count = Some(0usize);
    for (ordinal, input) in raw_inputs.iter().enumerate() {
        // One piece can be long enough that morphology, not the piece cap,
        // is the work. Stop before that segmentation when the flag is already set.
        if cancellation.is_cancelled_entry() {
            return Err(JvozbaError::Interrupted);
        }
        let plan = match plan_expansion_with_session(
            dictionary,
            input,
            limits.max_spelling_letters,
            &recognition,
        ) {
            Ok(plan) => plan,
            Err(JvozbaError::Interrupted) => return Err(JvozbaError::Interrupted),
            Err(error) => {
                // When the earlier inputs are over the piece limit, their
                // candidates are not made, and the plan error stands.
                if count.is_none_or(|count| count > limits.max_pieces) {
                    return Err(error);
                }
                return Err(first_error_before_failed_plan(
                    mode,
                    dictionary,
                    raw_inputs,
                    plans,
                    error,
                    &recognition,
                ));
            }
        };
        // One input is planned. Stop before counting it when the flag
        // was set during its planning; as a post-item boundary poll it
        // must not claim productive work of its own.
        if cancellation.is_cancelled_exit() {
            return Err(JvozbaError::Interrupted);
        }
        count = count.and_then(|count| count.checked_add(plan.piece_count()));
        // Count every occurrence for the exact refusal reason. Retain a plan
        // only while the eventual expansion can still fit the piece limit.
        if count.is_some_and(|count| count <= limits.max_pieces) {
            plans.push(PlannedInput { ordinal, plan });
        }
    }
    drop(plan_stage);
    let Some(count) = count.filter(|count| *count <= limits.max_pieces) else {
        return Err(JvozbaError::TooMuchWork {
            measure: JvozbaWorkMeasure::Pieces,
            amount: count.unwrap_or(usize::MAX) as u64,
            limit: limits.max_pieces as u64,
        });
    };
    if count < 2 {
        return Err(JvozbaError::RequiresAtLeastTwoInputs);
    }
    let mut expanded_inputs = Vec::with_capacity(count);
    let mut origins = Vec::with_capacity(count);
    for planned in plans {
        planned.append_to(&mut expanded_inputs, &mut origins);
    }
    let context = new!(WitnessContext {
        dictionary,
        raw_inputs,
        origins: &origins,
        inputs: &expanded_inputs,
    });
    let candidate_lists = build_candidate_lists(mode, &context, &recognition)?;
    // A short choice list can still carry long pieces, and every spelling is
    // assembled and scored in full, so the spelling's own size is bounded
    // apart from how many spellings there are.
    check_spelling_limit(&candidate_lists, limits)?;
    if placements_exceed_limit(&candidate_lists, limits.max_placements) {
        return Err(JvozbaError::TooMuchWork {
            measure: JvozbaWorkMeasure::Placements,
            // The product is not computed past the limit, so report the limit
            // itself as the figure exceeded rather than invent a total.
            amount: limits.max_placements.saturating_add(1),
            limit: limits.max_placements,
        });
    }
    // The piece loop already loaded the flag. This load covers the search
    // that scores every spelling, which is the work the piece cap does not bound.
    if cancellation.is_cancelled_entry() {
        return Err(JvozbaError::Interrupted);
    }
    let candidate = evaluate(mode, &candidate_lists, &context, limits, &recognition)?;
    Ok(build_result_for_mode(mode, candidate))
}

#[requires(true)]
#[ensures(true)]
pub fn word_can_enter_jvozba_pane(
    dictionary: &Dictionary<'_>,
    word_text: &str,
    cancellation: &CancellationToken,
) -> Result<bool, JvozbaError> {
    // A word with a character that gentufa rejects cannot enter the pane.
    let Ok(input) = ExpandedInput::for_word(dictionary, word_text) else {
        return Ok(false);
    };
    input_can_enter_jvozba_pane(dictionary, word_text, input, cancellation)
}

/// Test the exact dictionary entry carried by a result card.
#[requires(true)]
#[ensures(true)]
pub fn entry_can_enter_jvozba_pane(
    dictionary: &Dictionary<'_>,
    entry_index: EntryIndex,
    cancellation: &CancellationToken,
) -> Result<bool, JvozbaError> {
    let Some(entry) = dictionary.entry_for_index(entry_index) else {
        return Ok(false);
    };
    input_can_enter_jvozba_pane(
        dictionary,
        entry.word,
        ExpandedInput::DictionaryWord(entry_index),
        cancellation,
    )
}

/// Whether the jvozba pane admits a rafsi that the pane adds as a fixed
/// rafsi input. The input reads its text by the typed rule, so a form that
/// rule gives no key, such as a stored listed rafsi `#`, or a key of several
/// words, such as `kla a`, can only fail and is not admitted. The position
/// rules still apply when the pane builds.
#[requires(true)]
#[ensures(true)]
pub fn fixed_rafsi_can_enter_jvozba_pane(text: &str) -> bool {
    LookupKey::from_typed(text).is_ok_and(|key| !key.is_empty() && !key.as_str().contains(' '))
}

/// Whether the jvozba pane admits a word.
///
/// A word is admitted when it gives a candidate in some position, as before
/// #1149. A word with no candidate is also admitted when the morphology reads
/// it as a lujvo, even when a build with it can only fail, for example when
/// one of its rafsi names no dictionary word (`lefkroli`). The owner ruled so
/// on 2026-11-26: the user sees why the word cannot build, which is better
/// than a hidden word, and the pane build then shows the error that names the
/// rafsi. Do not make this test refuse such a word. The ruling keeps these
/// words admitted and adds no others: a cmevla that the build expands into
/// source words (`lojban`, `moskov`) has no candidate of its own, so it stays
/// out, as before.
#[requires(true)]
#[ensures(true)]
fn input_can_enter_jvozba_pane(
    dictionary: &Dictionary<'_>,
    word_text: &str,
    input: ExpandedInput<'_>,
    cancellation: &CancellationToken,
) -> Result<bool, JvozbaError> {
    let recognition = RafsiSpellingSession::new(cancellation);
    for is_last_input in [false, true] {
        if pane_candidate_available(candidate_list_for_input(
            JvozbaMode::Lujvo,
            dictionary,
            is_last_input,
            input.clone(),
            &recognition,
        ))? {
            return Ok(true);
        }
    }
    is_morphology_lujvo(word_text, &recognition)
}

/// Whether the morphology reads `raw_word` as one lujvo.
///
/// This is the one test for "lujvo form" in jvozba. A cmevla that reads as a
/// compound of known words is not a lujvo here, though
/// `decompose_lujvo_like` also decomposes it.
#[requires(true)]
#[ensures(true)]
fn is_morphology_lujvo(
    raw_word: &str,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<bool, JvozbaError> {
    let normalized = normalize_lujvo_like_input(raw_word);
    if normalized.is_empty() {
        return Ok(false);
    }
    Ok(recognition
        .single_bare_word(&normalized)
        .map_err(interrupted)?
        .is_some_and(|word| word.lujvo_parts().is_some()))
}

/// A missing rafsi is "no", and a set flag is an interrupt. The two must not share one answer.
#[requires(true)]
#[ensures(true)]
fn pane_candidate_available(
    result: Result<Vec<LujvoBuildPart>, CandidateListError>,
) -> Result<bool, JvozbaError> {
    match result {
        Ok(_) => Ok(true),
        Err(error) => match error.as_data() {
            data!(CandidateListError::Refused(JvozbaError::Interrupted)) => {
                Err(JvozbaError::Interrupted)
            }
            _ => Ok(false),
        },
    }
}

/// A morphology recognition helper fails only when the cancellation flag
/// stops it. Any other error is a defect in the helper, so the contract
/// rejects it rather than report it as a cancellation.
#[requires(error.is_interrupted(), "a recognition helper fails only on an interruption")]
#[ensures(ret == JvozbaError::Interrupted)]
fn interrupted(error: jbotci_morphology::MorphologyError) -> JvozbaError {
    let _ = error;
    JvozbaError::Interrupted
}

#[requires(true)]
#[ensures(true)]
pub fn decompose_lujvo_like<'borrow, 'dictionary>(
    dictionary: &'borrow Dictionary<'dictionary>,
    raw_word: &str,
    cancellation: &CancellationToken,
) -> Result<Option<LujvoDecomposition<'dictionary>>, JvozbaError> {
    decompose_lujvo_like_with_session(
        dictionary,
        raw_word,
        &RafsiSpellingSession::new(cancellation),
    )
}

#[requires(true)]
#[ensures(true)]
fn decompose_lujvo_like_with_session<'borrow, 'dictionary>(
    dictionary: &'borrow Dictionary<'dictionary>,
    raw_word: &str,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<Option<LujvoDecomposition<'dictionary>>, JvozbaError> {
    let cancellation = recognition.cancellation();
    let normalized = normalize_lujvo_like_input(raw_word);
    if normalized.is_empty() {
        return Ok(None);
    }

    let Some(word) = recognition
        .single_bare_word(&normalized)
        .map_err(interrupted)?
    else {
        return Ok(None);
    };
    decompose_word_with_session(dictionary, &word, cancellation, recognition)
}

/// Decompose a word the caller already parsed, without parsing text again.
///
/// `spelling` is the query spelling the caller wants decomposed: the caller
/// parses its query once and hands the parsed word over with that spelling
/// and the recognition cache the parse filled. This function normalizes the
/// spelling itself, so callers may pass the raw or key form.
///
/// The rafsi plan reads the canonical phonemes of the word, and it looks its
/// tables up by exact spelling. A cache keyed by a stressed or decorated
/// spelling, or by a query with pauses or other words, cannot serve that
/// plan. The plan therefore adopts the parse's cache only when the cache
/// holds the word's canonical phonemes. Otherwise the normalized spelling
/// gets its own single pass through the session, exactly as the text path
/// would parse it.
#[requires(true)]
#[ensures(ret.is_err() || (ret.as_ref().is_ok_and(|decomposition| decomposition.is_some()) -> matches!(word.kind(), WordKind::Lujvo | WordKind::Cmevla)))]
pub fn decompose_lujvo_word<'borrow, 'dictionary>(
    dictionary: &'borrow Dictionary<'dictionary>,
    word: &Word,
    spelling: &str,
    cache: Option<&MorphologyRecognitionCache>,
    cancellation: &CancellationToken,
) -> Result<Option<LujvoDecomposition<'dictionary>>, JvozbaError> {
    // Only lujvo carry rafsi parts and only cmevla carry name plans: a word
    // of any other kind decomposes to nothing without touching the session,
    // so a known gismu or cmavo costs no second parse however it is spelled.
    if !matches!(word.kind(), WordKind::Lujvo | WordKind::Cmevla) {
        return Ok(None);
    }
    let recognition = RafsiSpellingSession::new(cancellation);
    let canonical: Vec<char> = word.canonical_phonemes().chars().collect();
    match cache {
        Some(cache) if cache.chars() == canonical.as_slice() => {
            recognition.adopt_cache(cache);
            decompose_word_with_session(dictionary, word, cancellation, &recognition)
        }
        _ => decompose_lujvo_like_with_session(
            dictionary,
            &canonicalize_text(&normalize_lujvo_like_input(spelling)),
            &recognition,
        ),
    }
}

#[requires(cancellation == recognition.cancellation())]
#[ensures(ret.is_err() || (ret.as_ref().is_ok_and(|decomposition| decomposition.is_some()) -> matches!(word.kind(), WordKind::Lujvo | WordKind::Cmevla)))]
#[expensive_ensures(
    word.kind() != WordKind::Cmevla
        || match (&ret, name_source::reference_name_decomposition(dictionary, &word.canonical_phonemes(), recognition)) {
            (Ok(actual), Ok(expected)) => *actual == expected,
            _ => true,
        },
    "a name decomposes as the callback search of every plan decomposes it"
)]
fn decompose_word_with_session<'borrow, 'dictionary>(
    dictionary: &'borrow Dictionary<'dictionary>,
    word: &Word,
    cancellation: &CancellationToken,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<Option<LujvoDecomposition<'dictionary>>, JvozbaError> {
    if let Some(plan) = recognition
        .brivla_plan_from_word(word)
        .map_err(interrupted)?
    {
        // The first parse already supplies the marked stress and glides.
        let data!(Word::Lujvo { parts, .. }) = word.as_data() else {
            unreachable!("a brivla rafsi plan comes from a parsed lujvo");
        };
        return Ok(decomposition_from_parts(
            dictionary,
            &plan.as_plan(),
            parts.as_slice(),
            None,
        ));
    }
    if word.kind() != WordKind::Cmevla {
        return Ok(None);
    }

    // The first name plan whose decomposition gives pieces. The policy makes
    // the decision of `decomposition_pieces` one piece at a time, so the
    // search never builds a plan or a decomposition before the winner. The
    // search reads the word that the morphology recognized, never the query
    // text: a query can hold pauses, punctuation or other words around the
    // name.
    let spelling = word.canonical_phonemes();
    let mut policy = NameSourcePolicy::new(dictionary, &spelling, cancellation);
    Ok(recognition
        .find_qualified_name_plan(&spelling, &mut policy, |plan, binding| {
            decomposition_from_parts(dictionary, plan, &plan.parts()?, Some(binding))
        })
        .map_err(interrupted)?
        .flatten())
}

#[invariant(segments
    .iter()
    .filter(|segment| matches!(segment.segment, LujvoPart::Rafsi(_)))
    .count()
    >= 2)]
// Validation-only and it allocates a set, so it is not worth paying for on
// every decomposition the dictionary build performs.
#[expensive_invariant(
    {
        let mut seen = std::collections::HashSet::new();
        source_words.iter().all(|word| seen.insert(*word))
    },
    "source words name each word once; per-occurrence work reads the segments"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LujvoDecomposition<'a> {
    pub segments: Vec<LujvoSegmentInfo<'a>>,
    pub source_words: Vec<&'a str>,
    /// Which path read this word: the morphology as a lujvo, or the
    /// cmevla fallback for a name built from rafsi.
    pub origin: LujvoDecompositionOrigin,
}

/// Which path read a decomposition: the morphology as a lujvo, or the
/// cmevla fallback for a name built from rafsi.
#[invariant(::Lujvo => true)]
#[invariant(::Cmevla => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LujvoDecompositionOrigin {
    Lujvo,
    Cmevla,
}

#[invariant(matches!(segment, LujvoPart::Rafsi(_)) == kind.is_rafsi())]
#[invariant(kind.is_rafsi() || sources.is_empty())]
#[invariant(kind.is_rafsi() == role.is_some())]
#[invariant(*kind != DictionaryLujvoSegmentKind::FuivlaRafsi || matches!(role, Some(RafsiFormKind::Extended { .. } | RafsiFormKind::NameFuhivlaStem)))]
#[invariant(kind == &DictionaryLujvoSegmentKind::FuivlaRafsi || sources.len() <= 1)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LujvoSegmentInfo<'a> {
    pub role: Option<RafsiFormKind>,
    pub segment: LujvoPart,
    pub kind: DictionaryLujvoSegmentKind,
    pub sources: Vec<DictionaryLujvoSource<'a>>,
}

/// How the final part of an input lujvo behaves in each position.
///
/// A gismu form (`lefmo`, `bangu`) is the full word finally and its long
/// (4-letter) rafsi non-finally. A dictionary fu'ivla form (`spageti`)
/// is the full word in both positions: finally it ends the lujvo, and
/// non-finally the bonding adds `'y` (CLL 4.16). A self-sourced fu'ivla
/// form (`iismu`) is the full word only finally; non-finally it is
/// refused, in `candidate_list_for_input`. A short rafsi (`bau`, `si'o`)
/// is one rafsi in both positions.
#[invariant(::Gismu => true)]
#[invariant(::GismuStem => true)]
#[invariant(::FullBrivla => true)]
#[invariant(::Rafsi => true)]
#[invariant(::NameRafsi => true)]
#[invariant(::NameBorrowingStem => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FinalPartKind {
    Gismu,
    /// The long stem of an unlisted gismu, as the final piece of a
    /// name (`frak` in `kladotfrak`). The gismu's final vowel is
    /// unknown, so the stem is its own source: it is the name form
    /// finally, and its long form (`fraky`) non-finally.
    GismuStem,
    FullBrivla,
    Rafsi,
    /// The consonant-final rafsi that ends a cmevla name (`bang` in
    /// `lojbang`). It is kept in every non-final position; it takes the
    /// source word's scored forms only when it must end a lujvo.
    NameRafsi,
    NameBorrowingStem,
}

/// A non-final rafsi of an input lujvo, kept in the form the input used.
///
/// The form is the surface the morphology decomposition produced, so the
/// builder offers it as the only candidate and the scorer cannot
/// re-choose a different rafsi of the source word. `source` is the
/// dictionary entry the rafsi names, when it names one. With no source
/// the form is a long gismu rafsi pinned by its written `y` hyphen
/// (`golf` in `golfyjvi`): without a dictionary entry the gismu's final
/// vowel is unknown, but the 4-letter form is one valid rafsi whatever
/// the gismu is. A fu'ivla stem is always followed by its hyphen
/// segment, so a sourced fu'ivla stem always has `hyphen_after` set.
#[invariant(!form.is_empty())]
#[invariant(!matches!(role, RafsiFormKind::FinalGismu | RafsiFormKind::FinalFuhivla | RafsiFormKind::NameFuhivlaStem))]
#[invariant(match role {
    RafsiFormKind::Extended { kind: jbotci_morphology::ExtendedRafsiKind::BrivlaHead } => matches!(hyphen_after, Some(BondingHyphen::ApostropheY | BondingHyphen::ApostropheYApostrophe)),
    RafsiFormKind::Extended { kind: jbotci_morphology::ExtendedRafsiKind::FuhivlaOnset } => matches!(hyphen_after, Some(BondingHyphen::Y | BondingHyphen::YApostrophe)),
    _ => true,
})]
#[invariant(source.is_some() || (*role == RafsiFormKind::Long && matches!(hyphen_after, Some(BondingHyphen::Y | BondingHyphen::YApostrophe))), "a sourceless kept rafsi is a pinned long gismu rafsi before its y hyphen")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct KeptRafsi {
    role: RafsiFormKind,
    form: String,
    source: Option<EntryIndex>,
    /// The hyphen the input wrote after this rafsi, when it wrote one.
    /// The joint between two kept parts of one input is copied as the
    /// input wrote it; the builder chooses hyphens only between inputs.
    hyphen_after: Option<BondingHyphen>,
}

/// The final part of an input lujvo, kept in the form the input used
/// (see [`FinalPartKind`]).
///
/// `source` is the dictionary entry the part names. With no source the
/// part is its own source: the form is a valid gismu or fu'ivla, so it
/// can end a lujvo as itself.
#[invariant(!form.is_empty())]
#[invariant(*kind != FinalPartKind::Gismu || GismuShape::classify(form).is_some(), "a gismu final part is a gismu form")]
#[invariant(source.is_some() || (*kind != FinalPartKind::Rafsi && *kind != FinalPartKind::NameRafsi), "a self-sourced final part is a full word form")]
#[invariant(!matches!(kind, FinalPartKind::NameRafsi | FinalPartKind::NameBorrowingStem) || source.is_some(), "a name rafsi names a dictionary word")]
#[invariant(*kind != FinalPartKind::NameBorrowingStem || ends_with_consonant(form))]
#[invariant(*kind != FinalPartKind::GismuStem || (source.is_none() && is_long_gismu_stem(form)), "a gismu stem final part is a sourceless long stem")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct FinalPart {
    form: String,
    kind: FinalPartKind,
    source: Option<EntryIndex>,
}

/// The source chosen before the builder generates any candidate spellings.
#[invariant(::FixedRafsi(_) => true)]
#[invariant(::UnlistedWord(_) => true)]
#[invariant(::DictionaryWord(_) => true)]
#[invariant(::KeptRafsi(_) => true)]
#[invariant(::FinalPart(_) => true)]
#[derive(Debug, Clone)]
enum ExpandedInput<'a> {
    FixedRafsi(&'a str),
    UnlistedWord(&'a str),
    DictionaryWord(EntryIndex),
    KeptRafsi(KeptRafsi),
    FinalPart(FinalPart),
}

impl<'a> ExpandedInput<'a> {
    /// The input for a typed word. The word is keyed with the typed-query
    /// rule, so a character that gentufa rejects is an error that names it.
    /// A word with no key character, such as `,`, is an unlisted word, and
    /// its error names it as typed.
    #[requires(true)]
    #[ensures(ret.as_ref().is_err_and(|error| matches!(error, JvozbaError::InvalidCharacter { .. })) || ret.is_ok())]
    fn for_word(dictionary: &Dictionary<'_>, word: &'a str) -> Result<Self, JvozbaError> {
        match LookupKey::from_typed(word) {
            Ok(key) => Ok(dictionary
                .lookup_word_index(&key)
                .map_or(Self::UnlistedWord(word), Self::DictionaryWord)),
            Err(error) => typed_input_error(word, &error).map_or(Ok(Self::UnlistedWord(word)), Err),
        }
    }
}

/// The error for typed text that the typed-query key rejects, or `None` when
/// the text only has no key character, which the caller reports itself.
#[requires(true)]
#[ensures(ret.is_some() == error.invalid_character().is_some())]
fn typed_input_error(text: &str, error: &LookupPatternError) -> Option<JvozbaError> {
    error
        .invalid_character()
        .map(|character| JvozbaError::InvalidCharacter {
            word: text.trim().to_owned(),
            character,
        })
}

/// A borrowed input, or the pieces of its decomposition, before expanded
/// strings are allocated.
#[invariant(::Plain { .. } => true)]
#[invariant(::Decomposed { pieces } => pieces.len() >= 2, "a decomposed input has a piece for each of its two or more rafsi")]
#[derive(Debug)]
enum ExpansionPlan<'input> {
    Plain {
        input: ExpandedInput<'input>,
    },
    /// One piece for each rafsi of the input, in order, with repeats. Each
    /// piece keeps the rafsi form the input used, so no part is dropped and
    /// none is re-chosen.
    Decomposed {
        pieces: Vec<ExpandedInput<'input>>,
    },
}
impl<'input> ExpansionPlan<'input> {
    #[requires(true)]
    #[ensures(ret > 0)]
    fn piece_count(&self) -> usize {
        match self.as_data() {
            data!(ExpansionPlan::Plain { .. }) => 1,
            data!(ExpansionPlan::Decomposed { pieces }) => pieces.len(),
        }
    }
    #[requires(true)]
    #[ensures(destination.len() == old(destination.len()) + old(self.piece_count()))]
    fn append_to(self, destination: &mut Vec<ExpandedInput<'input>>) {
        match self.into_data() {
            data!(ExpansionPlan::Plain { input }) => destination.push(input),
            data!(ExpansionPlan::Decomposed { pieces }) => destination.extend(pieces),
        }
    }
}

/// The plan of one input, with the index of that input in the request.
#[invariant(true)]
#[derive(Debug)]
struct PlannedInput<'input> {
    ordinal: usize,
    plan: ExpansionPlan<'input>,
}

impl<'input> PlannedInput<'input> {
    /// Append the pieces, and the input index of each piece, so that a
    /// later failure can name the input that the user wrote.
    #[requires(destination.len() == origins.len())]
    #[ensures(destination.len() == origins.len())]
    #[expensive_ensures(origins[old(origins.len())..].iter().all(|origin| *origin == self.ordinal))]
    fn append_to(self, destination: &mut Vec<ExpandedInput<'input>>, origins: &mut Vec<usize>) {
        self.plan.append_to(destination);
        origins.resize(destination.len(), self.ordinal);
    }
}
/// The error to report when the plan of one input fails.
///
/// jvozba reports the error of the first failing input, in the order that the
/// user wrote, as before #1149. A plan error of a later input must not hide a
/// candidate error of an earlier one (`djan lefkroli` names `djan`). So the
/// earlier inputs get their candidates first. Each of them is followed by the
/// failing input, so none of them is the last input. The caller calls this
/// only when the earlier inputs fit the piece limit. A caller that finds them
/// over the limit keeps the plan error and does not call.
///
/// An interruption of the plan stops the build before this call, so the plan
/// error is never `Interrupted`.
#[requires(!matches!(plan_error, JvozbaError::Interrupted))]
#[ensures(true)]
fn first_error_before_failed_plan(
    mode: JvozbaMode,
    dictionary: &Dictionary<'_>,
    raw_inputs: &[JvozbaInput],
    earlier: Vec<PlannedInput<'_>>,
    plan_error: JvozbaError,
    recognition: &RafsiSpellingSession<'_>,
) -> JvozbaError {
    let mut expanded = Vec::new();
    let mut origins = Vec::new();
    for planned in earlier {
        planned.append_to(&mut expanded, &mut origins);
    }
    for (piece, input) in expanded.iter().enumerate() {
        if let Err(error) =
            candidate_list_for_input(mode, dictionary, false, input.clone(), recognition)
        {
            return error.into_error(mode, || {
                failure::failed_input(
                    dictionary,
                    origins[piece],
                    &raw_inputs[origins[piece]],
                    Some(input),
                )
            });
        }
    }
    plan_error
}

#[requires(true)]
#[ensures(true)]
#[cfg(test)]
fn plan_expansion<'input>(
    dictionary: &Dictionary<'_>,
    input: &'input JvozbaInput,
    max_spelling_letters: usize,
    cancellation: &CancellationToken,
) -> Result<ExpansionPlan<'input>, JvozbaError> {
    plan_expansion_with_session(
        dictionary,
        input,
        max_spelling_letters,
        &RafsiSpellingSession::new(cancellation),
    )
}

#[requires(true)]
#[ensures(true)]
fn plan_expansion_with_session<'input>(
    dictionary: &Dictionary<'_>,
    input: &'input JvozbaInput,
    max_spelling_letters: usize,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<ExpansionPlan<'input>, JvozbaError> {
    let cancellation = recognition.cancellation();
    let (input, word_text) = match input {
        // A word of spaces only names nothing. A word of other characters that
        // normalize to nothing keeps its typed spelling in the error.
        JvozbaInput::Word(text) if text.trim().is_empty() => return Err(JvozbaError::WordEmpty),
        JvozbaInput::Word(text) => (ExpandedInput::for_word(dictionary, text)?, Some(text)),
        JvozbaInput::DictionaryWord { entry_index, word } => {
            if !dictionary
                .entry_for_index(*entry_index)
                .is_some_and(|entry| entry.word == word)
            {
                return Err(JvozbaError::NoDictionaryEntry {
                    offending: word.clone(),
                });
            }
            (ExpandedInput::DictionaryWord(*entry_index), Some(word))
        }
        JvozbaInput::FixedRafsi(text) => (ExpandedInput::FixedRafsi(text), None),
    };
    if max_spelling_letters != usize::MAX
        && let Some(text) = word_text
    {
        let letters = normalized_spelling(text)
            .chars()
            .filter(|ch| !jbotci_morphology::is_separator_character(*ch))
            .count();
        if letters > max_spelling_letters {
            return Err(JvozbaError::TooMuchWork {
                measure: JvozbaWorkMeasure::SpellingLetters,
                amount: letters as u64,
                limit: max_spelling_letters as u64,
            });
        }
    }
    if let Some(text) = word_text
        && let Some(decomposition) =
            decompose_lujvo_like_with_session(dictionary, text, recognition)?
    {
        Ok(new!(ExpansionPlan::Decomposed {
            pieces: decomposition_pieces(dictionary, text, &decomposition, cancellation)?,
        }))
    } else {
        Ok(new!(ExpansionPlan::Plain { input }))
    }
}

/// One piece for each rafsi of a decomposed input, in order.
///
/// A lujvo-form input always expands, and every rafsi becomes exactly one
/// piece, so the build never drops a part. Each piece keeps the form the
/// input used. A rafsi that names a dictionary word keeps that form: its
/// source is recorded, but the scorer gets the one form, not every rafsi
/// of the source word. The final part needs no dictionary word when it is
/// a valid gismu or fu'ivla, because it is its own source. A non-final
/// 4-letter rafsi before a `y` hyphen needs none either, because that long
/// form is valid whatever the gismu is. Any other rafsi with no source is
/// an error that names it (`bolvii'ybau` has no source for `bolvii`, and
/// `lefkroli` names `lef`). A fu'ivla rafsi whose sources have more than
/// one lookup key is ambiguous. Sources that share a lookup key are one
/// word.
#[requires(true)]
#[ensures(match &ret {
    Ok(pieces) => pieces.len() == decomposition.segments.iter().filter(|segment| segment.kind.is_rafsi()).count()
        && pieces.iter().take(pieces.len().saturating_sub(1)).all(|piece| !is_final_part_piece(piece))
        && pieces.last().is_none_or(|piece| !piece_carries_prescribed_hyphen(piece)),
    Err(error) => matches!(error, JvozbaError::LujvoPartWithoutSource { .. } | JvozbaError::AmbiguousFuivlaRafsi { .. } | JvozbaError::Interrupted),
})]
fn decomposition_pieces(
    dictionary: &Dictionary<'_>,
    word: &str,
    decomposition: &LujvoDecomposition<'_>,
    cancellation: &CancellationToken,
) -> Result<Vec<ExpandedInput<'static>>, JvozbaError> {
    let segments = &decomposition.segments;
    let last_rafsi = segments.iter().rposition(|segment| segment.kind.is_rafsi());
    let mut pieces = Vec::new();
    for (index, segment) in segments.iter().enumerate() {
        if !segment.kind.is_rafsi() {
            continue;
        }
        // The hyphen the input wrote after this rafsi, for a rafsi that is
        // not the last one. The last rafsi has no internal joint: the joint
        // after it joins a different input and the builder chooses it.
        let position = if Some(index) == last_rafsi {
            PiecePosition::Last
        } else {
            PiecePosition::Inner {
                hyphen_after: match segments.get(index + 1) {
                    Some(next) => match &next.segment {
                        LujvoPart::Hyphen(phonemes) => BondingHyphen::from_text(phonemes.as_str()),
                        LujvoPart::Rafsi(_) => None,
                    },
                    None => None,
                },
            }
        };
        let piece = decomposition_piece(
            dictionary,
            segment,
            position,
            decomposition.origin,
            cancellation,
        )
        .map_err(|refusal| match refusal.into_data() {
            data!(PieceRefusal::WithoutSource { part }) => JvozbaError::LujvoPartWithoutSource {
                word: offending_spelling(word, &normalized_spelling(word)),
                part,
            },
            data!(PieceRefusal::AmbiguousFuivla { stem }) => {
                JvozbaError::AmbiguousFuivlaRafsi { stem }
            }
            data!(PieceRefusal::Interrupted) => JvozbaError::Interrupted,
        })?;
        pieces.push(piece);
    }
    Ok(pieces)
}

/// Where a rafsi of a decomposed input stands.
#[invariant(::Last => true)]
#[invariant(::Inner { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PiecePosition {
    /// The last rafsi. Its input has no internal joint after it.
    Last,
    /// Another rafsi follows, after the hyphen that the input wrote, if any.
    Inner { hyphen_after: Option<BondingHyphen> },
}

/// Why one rafsi of a decomposed input gives no piece.
#[invariant(::WithoutSource { part } => !part.is_empty())]
#[invariant(::AmbiguousFuivla { stem } => !stem.is_empty())]
#[invariant(::Interrupted => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum PieceRefusal {
    /// The rafsi names no dictionary word and is not its own source.
    WithoutSource {
        part: String,
    },
    /// The fu'ivla rafsi has sources with more than one lookup key.
    AmbiguousFuivla {
        stem: String,
    },
    Interrupted,
}

/// The piece of one rafsi of a decomposed input (see
/// `decomposition_pieces`). The decision reads only this rafsi, its
/// position and hyphen, and the origin of the decomposition. The name search
/// relies on that: it decides each piece of a name once with this function.
#[requires(segment.kind.is_rafsi() && segment.role.is_some())]
#[ensures(match &ret {
    Ok(piece) => is_final_part_piece(piece) == (position == PiecePosition::Last)
        && (position != PiecePosition::Last || !piece_carries_prescribed_hyphen(piece)),
    Err(_) => true,
})]
fn decomposition_piece(
    dictionary: &Dictionary<'_>,
    segment: &LujvoSegmentInfo<'_>,
    position: PiecePosition,
    origin: LujvoDecompositionOrigin,
    cancellation: &CancellationToken,
) -> Result<ExpandedInput<'static>, PieceRefusal> {
    let form = canonicalize_text(segment.segment.phonemes().as_str());
    #[cfg(test)]
    name_source::record_name_source_letters(form.len());
    let role = segment.role.expect("a rafsi has a role");
    let hyphen_after = match position {
        PiecePosition::Last => None,
        PiecePosition::Inner { hyphen_after } => hyphen_after,
    };
    if segment.kind == DictionaryLujvoSegmentKind::FuivlaRafsi {
        let Some(first) = segment.sources.first() else {
            // An unlisted fu'ivla is accepted only as the final part of a
            // lujvo, as the word itself. Inside a lujvo it is in a non-final
            // position, so it still names no dictionary word (`bolvii`,
            // `gamseti`).
            return Err(new!(PieceRefusal::WithoutSource { part: form }));
        };
        if single_word_key(&segment.sources).is_none() {
            return Err(new!(PieceRefusal::AmbiguousFuivla { stem: form }));
        }
        return Ok(match position {
            PiecePosition::Last => ExpandedInput::FinalPart(new!(FinalPart {
                form,
                kind: FinalPartKind::NameBorrowingStem,
                source: Some(first.entry_index),
            })),
            PiecePosition::Inner { .. } => ExpandedInput::KeptRafsi(new!(KeptRafsi {
                role,
                form,
                source: Some(first.entry_index),
                hyphen_after,
            })),
        });
    }
    if position == PiecePosition::Last {
        let entry = segment
            .sources
            .first()
            .and_then(|source| dictionary.entry_for_index(source.entry_index));
        let kind = if segment.role == Some(RafsiFormKind::FinalGismu) {
            // The brivla reader already matched the full gismu shape. Its
            // consonants separate both vowels and its consonant pair is
            // allowed. The standalone parser reads it as one gismu.
            if cancellation.is_cancelled() {
                return Err(new!(PieceRefusal::Interrupted));
            }
            FinalPartKind::Gismu
        } else {
            match final_part_kind(&form, entry, cancellation) {
                Ok(kind) => kind,
                Err(error) => {
                    debug_assert_eq!(error, JvozbaError::Interrupted);
                    return Err(new!(PieceRefusal::Interrupted));
                }
            }
        };
        if origin == LujvoDecompositionOrigin::Cmevla
            && kind == FinalPartKind::Rafsi
            && segment.sources.is_empty()
            && is_long_gismu_stem(&form)
        {
            // The last piece of a name can be the long stem of an unlisted
            // gismu (`frak` in `kladotfrak`, owner ruling 2026-11-29): it
            // names no dictionary word, exactly as a non-final `fraky`
            // names none, so it is accepted as a piece with no source.
            return Ok(ExpandedInput::FinalPart(new!(FinalPart {
                form,
                kind: FinalPartKind::GismuStem,
                source: None,
            })));
        }
        if origin == LujvoDecompositionOrigin::Cmevla && kind == FinalPartKind::Rafsi {
            // The last rafsi of a name is a name rafsi: kept in every
            // non-final position, with a dictionary source required.
            let Some(first) = segment.sources.first() else {
                return Err(new!(PieceRefusal::WithoutSource { part: form }));
            };
            return Ok(ExpandedInput::FinalPart(new!(FinalPart {
                form,
                kind: FinalPartKind::NameRafsi,
                source: Some(first.entry_index),
            })));
        }
        return match segment.sources.first() {
            Some(first) => Ok(ExpandedInput::FinalPart(new!(FinalPart {
                form,
                kind,
                source: Some(first.entry_index),
            }))),
            None => {
                // An unsourced final part is its own source only as a full
                // gismu or fu'ivla form. A form that is itself a dictionary
                // word names that entry as its source (`rimna` inside
                // `gimrafrimna`), so the claimed-stem refusal for unlisted
                // gismu does not fire for it.
                if kind != FinalPartKind::Gismu && kind != FinalPartKind::FullBrivla {
                    return Err(new!(PieceRefusal::WithoutSource { part: form }));
                }
                let source = dictionary.lookup_word_index(&LookupKey::from_stored(&form));
                Ok(ExpandedInput::FinalPart(new!(FinalPart {
                    form,
                    kind,
                    source,
                })))
            }
        };
    }
    match segment.sources.first() {
        Some(first) => Ok(ExpandedInput::KeptRafsi(new!(KeptRafsi {
            role,
            form,
            source: Some(first.entry_index),
            hyphen_after,
        }))),
        None => {
            let y_hyphen = hyphen_after
                .filter(|hyphen| matches!(hyphen, BondingHyphen::Y | BondingHyphen::YApostrophe));
            if y_hyphen.is_some() && is_long_gismu_stem(&form) {
                Ok(ExpandedInput::KeptRafsi(new!(KeptRafsi {
                    role,
                    form,
                    source: None,
                    hyphen_after: y_hyphen,
                })))
            } else {
                Err(new!(PieceRefusal::WithoutSource { part: form }))
            }
        }
    }
}

/// Whether a piece is a final part of its input.
#[requires(true)]
#[ensures(true)]
fn is_final_part_piece(piece: &ExpandedInput<'_>) -> bool {
    matches!(piece, ExpandedInput::FinalPart(_))
}

/// Whether a piece carries a prescribed hyphen. Only a kept rafsi can:
/// a final part is the last piece of its input, so it has no internal
/// joint after it.
#[requires(true)]
#[ensures(true)]
fn piece_carries_prescribed_hyphen(piece: &ExpandedInput<'_>) -> bool {
    match piece {
        ExpandedInput::KeptRafsi(kept) => kept.hyphen_after.is_some(),
        _ => false,
    }
}

/// The kind of a final part, from the morphology alone: a gismu form,
/// a fu'ivla form, or one rafsi otherwise. The dictionary supplies only
/// the source. The one exception is a form the morphology reads as a
/// whole lujvo: when it is the source word itself, it is that word's
/// full brivla form.
#[requires(true)]
#[ensures(match &ret { Ok(kind) => kind != &FinalPartKind::Gismu || GismuShape::classify(form).is_some(), Err(_) => true })]
fn final_part_kind(
    form: &str,
    entry: Option<&jbotci_dictionary::DictionaryEntry<'_>>,
    cancellation: &CancellationToken,
) -> Result<FinalPartKind, JvozbaError> {
    Ok(match word_kind_of_form(form, cancellation)? {
        Some(WordKind::Gismu) => FinalPartKind::Gismu,
        Some(WordKind::Fuhivla) => FinalPartKind::FullBrivla,
        Some(WordKind::Lujvo)
            if entry.is_some_and(|entry| {
                StoredKey::of(entry.word) == StoredKey::of(form)
                    && word_type_is_direct_brivla(entry.word_type)
            }) =>
        {
            FinalPartKind::FullBrivla
        }
        _ => FinalPartKind::Rafsi,
    })
}

/// Whether `form` is the 4-letter long rafsi of some gismu.
///
/// The final vowel is unknown, so the test classifies the stem with a
/// vowel after it through the morphology shape classifier: only a gismu
/// shape passes.
#[requires(true)]
#[ensures(!ret || form.chars().count() == 4)]
fn is_long_gismu_stem(form: &str) -> bool {
    form.chars().count() == 4 && GismuShape::classify(&format!("{form}a")).is_some()
}

/// Whether a dictionary gismu claims this long rafsi as its own: the
/// rafsi index holds a universal-short claimant for it.
#[requires(true)]
#[ensures(true)]
fn dictionary_gismu_claims_long_stem(dictionary: &Dictionary<'_>, stem: &str) -> bool {
    dictionary
        .lookup_rafsi(&LookupKey::from_stored(stem))
        .any(|matched| matched.source == RafsiSource::UniversalShort)
}

/// Whether `form` is an unknown fu'ivla rafsi: a fu'ivla rafsi form
/// (a full fu'ivla word, or a stem that the morphology reads as a
/// fu'ivla rafsi before its hyphen) that the decomposition's one
/// predicate, `fuivla_rafsi_source_set`, finds no dictionary fu'ivla
/// for. Such a form cannot round-trip without a dictionary entry.
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(match &ret { Ok(unknown) => !unknown || fuivla_rafsi_source_set(dictionary, form).is_empty(), Err(_) => true })]
fn is_unknown_fuhivla_form(
    dictionary: &Dictionary<'_>,
    form: &str,
    cancellation: &CancellationToken,
) -> Result<bool, JvozbaError> {
    let is_fuhivla_form = is_fuhivla_rafsi_form(form)
        || word_kind_of_form(form, cancellation)? == Some(WordKind::Fuhivla);
    Ok(is_fuhivla_form && fuivla_rafsi_source_set(dictionary, form).is_empty())
}

/// The morphology kind of one word form, or `None` when it is not one word.
#[requires(true)]
#[ensures(true)]
fn word_kind_of_form(
    form: &str,
    cancellation: &CancellationToken,
) -> Result<Option<WordKind>, JvozbaError> {
    // The morphology helper errors only on an interrupt.
    let word = single_bare_word(form, cancellation).map_err(interrupted)?;
    Ok(word.map(|word| word.kind()))
}

/// The long (4-letter) rafsi of a gismu form: the form without its final
/// vowel. The form is a gismu, so it has five letters and the first four
/// are the rafsi.
#[requires(GismuShape::classify(form).is_some())]
#[ensures(ret.chars().count() == 4)]
fn long_gismu_stem(form: &str) -> String {
    form.chars().take(4).collect()
}

/// The candidates a final part offers in each position.
///
/// A gismu form is the full word finally and its long rafsi non-finally;
/// in cmevla mode the long rafsi is the form in both positions, because a
/// cmevla ends in a consonant. A short rafsi is itself in both positions.
/// A fu'ivla form is the full word finally; non-finally a sourced part
/// offers both of its positional forms, the stem and the full word
/// (CLL 4.16), when `stem` is one of them. A self-sourced part is
/// refused non-finally in `candidate_list_for_input`, so the only
/// self-sourced candidate made here is the final full word. Both forms
/// of a sourced part are the same kept part, so the scorer still cannot
/// re-choose a different rafsi.
#[requires(part.kind != FinalPartKind::Gismu || GismuShape::classify(&part.form).is_some())]
#[ensures(!ret.is_empty())]
fn final_part_candidates(
    part: &FinalPart,
    is_last_input: bool,
    stem: Option<String>,
    mode: JvozbaMode,
) -> Vec<LujvoBuildPart> {
    let form = &part.form;
    match (part.kind, is_last_input, mode) {
        (FinalPartKind::Gismu, _, JvozbaMode::Cmevla)
        | (FinalPartKind::Gismu, false, JvozbaMode::Lujvo) => {
            vec![raw_candidate(long_gismu_stem(form))]
        }
        (FinalPartKind::Gismu, true, JvozbaMode::Lujvo) => {
            vec![raw_candidate(form.to_owned())]
        }
        // A gismu stem is the plain stem in every position this
        // function serves: bonding computes the joint's `y`-family
        // hyphen from the pair, since the stem's final vowel is
        // unknown and must not be guessed. The lujvo-final case is
        // refused by name in `candidate_list_for_input` before this
        // is reached, so no candidate here needs to parse as a
        // lujvo ending.
        (FinalPartKind::GismuStem, _, _) => {
            vec![raw_candidate(form.to_owned())]
        }
        (FinalPartKind::NameBorrowingStem, false, _) => {
            vec![raw_candidate(form.to_owned())]
        }
        (FinalPartKind::NameBorrowingStem, true, _) => {
            vec![raw_candidate(form.to_owned())]
        }
        (FinalPartKind::FullBrivla, false, _) => stem
            .map(|stem| raw_candidate(stem))
            .into_iter()
            .chain(std::iter::once(raw_candidate(form.to_owned())))
            .collect(),
        (FinalPartKind::FullBrivla, true, _) => {
            vec![raw_candidate(form.to_owned())]
        }
        // A kept rafsi, and a name rafsi outside the one case the caller
        // handles (ending a lujvo), are themselves in every position.
        (FinalPartKind::Rafsi | FinalPartKind::NameRafsi, _, _) => {
            vec![raw_candidate(form.to_owned())]
        }
    }
}

/// The stem a sourced kept fu'ivla final part may use non-finally, when
/// it still names the same word: the dictionary stem that names its
/// entry. A self-sourced part has no stem candidate at all.
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().is_none_or(|stem| fuivla_rafsi_names_entry(dictionary, stem, source)))]
fn kept_fuivla_stem(dictionary: &Dictionary<'_>, form: &str, source: EntryIndex) -> Option<String> {
    let stem = fuivla_stem_rafsi(form)?;
    fuivla_rafsi_names_entry(dictionary, &stem, source).then_some(stem)
}

#[requires(true)]
#[ensures(true)]
fn check_spelling_limit(
    choices: &[Vec<LujvoBuildPart>],
    limits: JvozbaBuildLimits,
) -> Result<(), JvozbaError> {
    let letters = preflight_spelling_letters(choices);
    if letters.is_none_or(|letters| letters > limits.max_spelling_letters) {
        Err(JvozbaError::TooMuchWork {
            measure: JvozbaWorkMeasure::SpellingLetters,
            amount: letters.unwrap_or(usize::MAX) as u64,
            limit: limits.max_spelling_letters as u64,
        })
    } else {
        Ok(())
    }
}

#[requires(!text.is_empty())]
#[ensures(ret.origin() == RafsiOrigin::Pinned)]
fn raw_candidate(text: String) -> LujvoBuildPart {
    propose_raw_rafsi(
        text,
        CandidateSource::ExplicitPinned,
        RafsiOrigin::Pinned,
        NameHyphenConstraint::Generated,
    )
    .expect("a nonempty form supplies proposed roles")
}

#[invariant(*binding != CandidateSource::ExplicitPinned || *origin == RafsiOrigin::Pinned)]
struct CandidateProvenance {
    binding: CandidateSource,
    origin: RafsiOrigin,
}

#[requires(true)]
#[ensures(true)]
fn input_provenance(input: &ExpandedInput<'_>) -> CandidateProvenance {
    let source = match input {
        ExpandedInput::DictionaryWord(index) => Some(*index),
        ExpandedInput::KeptRafsi(kept) => kept.source,
        ExpandedInput::FinalPart(part) => part.source,
        _ => None,
    };
    let binding = if let Some(entry_index) = source {
        CandidateSource::Dictionary { entry_index }
    } else {
        match input {
            ExpandedInput::FixedRafsi(_) => CandidateSource::ExplicitPinned,
            ExpandedInput::KeptRafsi(_) => CandidateSource::UnlistedGismuStem,
            ExpandedInput::FinalPart(part) if part.kind == FinalPartKind::GismuStem => {
                CandidateSource::UnlistedGismuStem
            }
            _ => CandidateSource::UnlistedWord,
        }
    };
    let origin = match input {
        ExpandedInput::FixedRafsi(_) => RafsiOrigin::Pinned,
        ExpandedInput::KeptRafsi(_) | ExpandedInput::FinalPart(_) => RafsiOrigin::Kept,
        _ => RafsiOrigin::Offered,
    };
    new!(CandidateProvenance { binding, origin })
}

#[requires(context.origins.len() == context.inputs.len())]
#[ensures(ret.as_ref().is_ok_and(|lists| lists.len() == context.inputs.len()) || ret.is_err())]
fn build_candidate_lists(
    mode: JvozbaMode,
    context: &WitnessContext<'_, '_>,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<Vec<Vec<LujvoBuildPart>>, JvozbaError> {
    let total_count = context.inputs.len();
    context
        .inputs
        .iter()
        .enumerate()
        .map(|(index, input)| {
            candidate_list_for_input(
                mode,
                context.dictionary,
                index + 1 == total_count,
                input.clone(),
                recognition,
            )
            .map_err(|error| error.into_error(mode, || context.failed_input(index)))
        })
        .collect()
}

/// Why one piece has no candidate list.
#[invariant(::Refused(_) => true)]
#[invariant(::KeptRoleRejected { form, .. } => !form.is_empty())]
#[derive(Debug)]
enum CandidateListError {
    /// A refusal that names its own input, or an interruption.
    Refused(JvozbaError),
    /// A kept form has a parsed role that the form cannot take. The caller
    /// knows which input the piece came from.
    KeptRoleRejected { form: String, role: RafsiFormKind },
}

impl From<JvozbaError> for CandidateListError {
    #[requires(true)]
    #[ensures(true)]
    fn from(error: JvozbaError) -> Self {
        new!(CandidateListError::Refused(error))
    }
}

impl CandidateListError {
    #[requires(true)]
    #[ensures(true)]
    fn into_error(self, mode: JvozbaMode, input: impl FnOnce() -> FailedInput) -> JvozbaError {
        match self.into_data() {
            data!(CandidateListError::Refused(error)) => error,
            data!(CandidateListError::KeptRoleRejected { form, role }) => JvozbaError::Rejected {
                mode,
                failure: new!(JvozbaFailure::KeptRoleRejected {
                    input: input(),
                    form,
                    role,
                }),
            },
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|candidates| !candidates.is_empty()) || ret.is_err())]
fn candidate_list_for_input(
    mode: JvozbaMode,
    dictionary: &Dictionary<'_>,
    is_last_input: bool,
    input: ExpandedInput<'_>,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<Vec<LujvoBuildPart>, CandidateListError> {
    let cancellation = recognition.cancellation();
    let provenance = input_provenance(&input);
    let candidates = match input {
        ExpandedInput::FixedRafsi(typed) => {
            // A typed rafsi goes through the same typed-query rule as a typed
            // word, so `--rafsi кла` reads as `kla`, and `--rafsi klâ` is an
            // error that names `â`.
            let rafsi_text = match LookupKey::from_typed(typed) {
                Ok(key) => key.as_str().to_owned(),
                Err(error) => {
                    return Err(typed_input_error(typed, &error)
                        .unwrap_or(JvozbaError::FixedRafsiEmpty)
                        .into());
                }
            };
            if rafsi_text.is_empty() {
                return Err(JvozbaError::FixedRafsiEmpty.into());
            }
            // The space is the only word separator of a lookup key. A fixed
            // rafsi of several words, such as `kla.a`, is no form in any
            // position. It must not reach the universal forms, which cut a
            // key, or the search, which would read it as a borrowing.
            if rafsi_text.contains(' ') {
                return Err(JvozbaError::FixedRafsiNotOneWord {
                    offending: typed.trim().to_owned(),
                }
                .into());
            }
            if !is_last_input && is_fixed_universal_long_gismu_rafsi(dictionary, &rafsi_text) {
                return Err(JvozbaError::NonFinalUniversalLongRafsi {
                    offending: rafsi_text,
                }
                .into());
            }
            // A pinned rafsi whose form is an unknown fu'ivla is refused
            // non-finally, like any other unlisted fu'ivla: without a
            // dictionary entry it cannot round-trip reliably. A form
            // that names a dictionary fu'ivla (`actce` names `actce'o`
            // by its stem) is known, and it still works.
            if !is_last_input && is_unknown_fuhivla_form(dictionary, &rafsi_text, cancellation)? {
                return Err(JvozbaError::NoDictionaryEntry {
                    offending: rafsi_text,
                }
                .into());
            }
            Ok(vec![raw_candidate(rafsi_text)])
        }
        ExpandedInput::DictionaryWord(index) => {
            let entry = dictionary
                .entry_for_index(index)
                .expect("resolved entry index");
            candidate_list_for_entry(mode, dictionary, is_last_input, index, entry)
                .map_err(CandidateListError::from)
        }
        ExpandedInput::KeptRafsi(kept) => {
            let data!(KeptRafsi {
                role,
                form,
                source,
                hyphen_after,
            }) = kept.into_data();
            // CLL 4.11 selects r/n from the position in the result, so an
            // imported r/n never becomes a prescription. Lujvo builds keep
            // written y-family joints. Name builds regenerate ordinary
            // joints for the reader's canonical re-bonding convention.
            let hyphen_after = hyphen_after.filter(|hyphen| {
                hyphen.is_y_family()
                    && (mode == JvozbaMode::Lujvo
                        || source.is_none()
                        || matches!(role, RafsiFormKind::Extended { .. }))
            });
            let constraint = hyphen_after.map_or(NameHyphenConstraint::Generated, |hyphen| {
                NameHyphenConstraint::Prescribed { hyphen }
            });
            // `KeptRafsi` guarantees a nonempty form, and this call offers
            // exactly one role, so the role policy is the only refusal that
            // can occur. A kept CV'V form can take its parsed extended role.
            // Other short forms keep their ordinary role.
            match RafsiCandidate::try_propose(
                form,
                vec![role],
                provenance.binding,
                RafsiOrigin::Kept,
                constraint,
            ) {
                Ok(candidate) => Ok(vec![candidate]),
                Err(error) => match error.into_data() {
                    data!(RafsiProposalError::RoleNotPermitted { text, .. }) => {
                        Err(new!(CandidateListError::KeptRoleRejected {
                            form: text,
                            role
                        }))
                    }
                    data!(RafsiProposalError::EmptyText) | data!(RafsiProposalError::NoRoles) => {
                        unreachable!("a kept form is nonempty and has one role")
                    }
                },
            }
        }
        ExpandedInput::FinalPart(part) => {
            // A name ending in a bare gismu stem cannot end a lujvo:
            // the stem has no final vowel, and guessing one would name
            // a different word, so the refusal names the stem.
            if part.kind == FinalPartKind::GismuStem && is_last_input && mode == JvozbaMode::Lujvo {
                return Err(JvozbaError::NameStemAtLujvoEnd {
                    part: part.form.clone(),
                }
                .into());
            }
            // An unlisted fu'ivla is accepted only as the final part, as
            // the word itself. In a non-final position it is refused as a
            // word with no dictionary entry.
            if part.source.is_none() && part.kind == FinalPartKind::FullBrivla && !is_last_input {
                return Err(JvozbaError::NoDictionaryEntry {
                    offending: part.form.clone(),
                }
                .into());
            }
            // An unlisted gismu whose long rafsi is a dictionary gismu's
            // long rafsi reads back as that gismu, so it is refused
            // wherever it would supply the long rafsi.
            if part.source.is_none()
                && part.kind == FinalPartKind::Gismu
                && (mode == JvozbaMode::Cmevla || !is_last_input)
                && dictionary_gismu_claims_long_stem(dictionary, &long_gismu_stem(&part.form))
            {
                return Err(JvozbaError::NoDictionaryEntry {
                    offending: part.form.clone(),
                }
                .into());
            }
            // A name rafsi that must end a lujvo takes the source word's
            // scored final forms, as a dictionary piece does.
            if matches!(
                part.kind,
                FinalPartKind::NameRafsi | FinalPartKind::NameBorrowingStem
            ) && is_last_input
                && mode == JvozbaMode::Lujvo
            {
                let source = part.source.expect("a name rafsi names a dictionary word");
                let entry = dictionary
                    .entry_for_index(source)
                    .expect("resolved entry index");
                return candidate_list_for_entry(mode, dictionary, true, source, entry)
                    .map_err(CandidateListError::from);
            }
            if part.kind == FinalPartKind::Gismu
                && (mode == JvozbaMode::Cmevla || !is_last_input)
                && let Some(source) = part.source
            {
                let stem = long_gismu_stem(&part.form);
                if !rafsi_part_names_entry(dictionary, &stem, source) {
                    return Err(JvozbaError::MissingGismuStem {
                        word: part.into_data().form,
                        stem,
                    }
                    .into());
                }
            }
            let stem = match part.source {
                Some(source) if part.kind == FinalPartKind::FullBrivla && !is_last_input => {
                    kept_fuivla_stem(dictionary, &part.form, source)
                }
                _ => None,
            };
            let mut candidates = final_part_candidates(&part, is_last_input, stem, mode);
            // The F2 exception applies only to the last input in name mode.
            // Local switches use their own full-context certificate.
            if part.source.is_some()
                && part.kind == FinalPartKind::Rafsi
                && mode == JvozbaMode::Cmevla
                && is_last_input
            {
                let source = part.source.expect("a kept rafsi names a source");
                let entry = dictionary
                    .entry_for_index(source)
                    .expect("resolved entry index");
                candidates.extend(candidate_list_for_entry(
                    mode,
                    dictionary,
                    is_last_input,
                    source,
                    entry,
                )?);
                candidates = unique_preserving_order(candidates);
            }
            Ok(candidates)
        }
        ExpandedInput::UnlistedWord(word_text) => {
            let canonical_word = normalized_spelling(word_text);
            let offending = offending_spelling(word_text, &canonical_word);
            non_dictionary_word_candidates(
                mode,
                dictionary,
                is_last_input,
                &canonical_word,
                recognition,
            )?
            .ok_or(CandidateListError::from(JvozbaError::NoDictionaryEntry {
                offending,
            }))
        }
    }?;
    Ok(candidates
        .into_iter()
        .map(|candidate| {
            // Dictionary proposals, including the final-name alternatives,
            // keep the origin assigned when the builder offered them.
            if candidate.origin() == RafsiOrigin::Offered {
                candidate
            } else {
                candidate.with_provenance(provenance.binding, provenance.origin)
            }
        })
        .collect())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|candidates| !candidates.is_empty()) || ret.is_err())]
fn candidate_list_for_entry(
    mode: JvozbaMode,
    dictionary: &Dictionary<'_>,
    is_last_input: bool,
    entry_index: EntryIndex,
    entry: &jbotci_dictionary::DictionaryEntry<'_>,
) -> Result<Vec<LujvoBuildPart>, JvozbaError> {
    // Only a stored spelling with a Lojban reading is a pronounceable form.
    // A headword or a listed rafsi without one, such as `語` or `#`, gives
    // no candidate in any position. The entry still offers each listed rafsi
    // that has a reading.
    let reading = stored_reading(entry.word);
    // A form is part of one word. A reading with a word break, such as the
    // headword `abu zei sance`, gives no form, and the universal forms would
    // cut it. The reading still counts as a reading, so the entry does not
    // take the no-reading refusal. The refusal names the stored headword.
    let form_reading = reading
        .as_deref()
        .filter(|reading| has_no_word_break(reading));
    // A fu'ivla keeps the same forms in both modes: the full word, and
    // non-finally its stem when the stem still names this word.
    let stem = if !is_last_input && entry.word_type.is_fuivla_like() {
        fuivla_stem_rafsi(entry.word)
    } else {
        None
    };
    let mut unread_rafsi = Vec::new();
    let listed_rafsi = entry
        .rafsi
        .iter()
        .filter_map(|rafsi| {
            let reading = stored_reading(rafsi.form);
            if reading.is_none() {
                unread_rafsi.push(rafsi.form.to_owned());
            }
            reading
        })
        .filter(|rafsi| has_no_word_break(rafsi) && stem.as_deref() != Some(rafsi))
        .collect::<Vec<_>>();
    let gismu_extras = match form_reading {
        Some(reading) if entry.word_type.is_gismu_like() => {
            jbotci_dictionary::universal_gismu_rafsi_forms(reading)
                .into_iter()
                .map(|(rafsi, _)| rafsi)
                .filter(|rafsi| is_last_input || rafsi != reading)
                .collect::<Vec<_>>()
        }
        _ => Vec::new(),
    };
    let mut all_candidates = listed_rafsi
        .into_iter()
        .chain(gismu_extras)
        .map(|candidate| raw_candidate(candidate))
        .collect::<Vec<_>>();
    if let Some(reading) = form_reading
        && is_last_input
        && word_type_allows_final_brivla_core(entry.word_type)
        && (mode == JvozbaMode::Lujvo || entry.word_type.is_fuivla_like())
    {
        all_candidates.push(raw_candidate(reading.to_owned()));
    }
    if !is_last_input && entry.word_type.is_fuivla_like() {
        // The full form stays in the candidate list when it names only this
        // word. A shorter valid rafsi has the better score and wins.
        if let Some(reading) = form_reading
            && fuivla_rafsi_names_entry(dictionary, reading, entry_index)
        {
            all_candidates.push(raw_candidate(reading.to_owned()));
        }
        if let Some(stem) = stem
            && fuivla_rafsi_names_entry(dictionary, &stem, entry_index)
        {
            all_candidates.push(raw_candidate(stem));
        }
    }
    let all_candidates = unique_preserving_order(all_candidates);
    let candidates = match (mode, is_last_input) {
        (JvozbaMode::Lujvo, true) => all_candidates,
        (JvozbaMode::Cmevla, true) => {
            let consonant_final_candidates = all_candidates
                .iter()
                .filter(|candidate| ends_with_consonant(candidate.as_text()))
                .cloned()
                .collect::<Vec<_>>();
            if consonant_final_candidates.is_empty() {
                all_candidates
            } else {
                consonant_final_candidates
            }
        }
        _ => all_candidates,
    };
    if candidates.is_empty() {
        if reading.is_none() {
            // No rule can name a spelling that has no reading, so the error
            // names the missing readings themselves.
            return Err(JvozbaError::NoLojbanReading {
                entry: new!(UnreadEntry {
                    word: entry.word.to_owned(),
                    unread_rafsi,
                }),
            });
        }
        // The entry gives no form for this position in either mode. A final
        // lujvo refusal must not advise a name build, because the name build
        // has no form to use either.
        Err(JvozbaError::NoFormForPosition {
            word: entry.word.to_owned(),
            final_position: is_last_input,
        })
    } else {
        let binding = CandidateSource::Dictionary { entry_index };
        Ok(candidates
            .into_iter()
            .map(|candidate| candidate.with_provenance(binding, RafsiOrigin::Offered))
            .collect())
    }
}

#[requires(true)]
#[ensures(match &ret {
    Ok(Some(candidates)) => !candidates.is_empty(),
    Ok(None) | Err(_) => true,
})]
fn non_dictionary_word_candidates(
    mode: JvozbaMode,
    dictionary: &Dictionary<'_>,
    is_last_input: bool,
    canonical_word: &str,
    recognition: &RafsiSpellingSession<'_>,
) -> Result<Option<Vec<LujvoBuildPart>>, JvozbaError> {
    let Some(word) = recognition
        .single_bare_word(canonical_word)
        .map_err(interrupted)?
    else {
        return Ok(None);
    };
    // In a build, a lujvo never comes here, because it always expands into
    // its pieces (see `decomposition_pieces`). The pane admission test does
    // send one here: it gets no candidate, and `is_morphology_lujvo` then
    // decides. Only a gismu or a fu'ivla has a form that is predictable
    // without the dictionary: the full word finally, the long rafsi of a
    // gismu non-finally and in cmevla mode, and the full fu'ivla in the
    // final position (an unlisted fu'ivla is accepted only there).
    let full = canonicalize_text(word.phonemes().as_str());
    // An unlisted gismu whose long rafsi is a dictionary gismu's long
    // rafsi reads back as that gismu, so it supplies no stem candidate
    // and is refused as a word with no dictionary entry by the caller.
    if word.kind() == WordKind::Gismu
        && (mode == JvozbaMode::Cmevla || !is_last_input)
        && dictionary_gismu_claims_long_stem(dictionary, &long_gismu_stem(&full))
    {
        return Ok(None);
    }
    let candidate = match word.kind() {
        WordKind::Gismu if mode == JvozbaMode::Cmevla || !is_last_input => {
            raw_candidate(long_gismu_stem(&full))
        }
        WordKind::Gismu => raw_candidate(full),
        // An unlisted fu'ivla is accepted only as the final part, as the
        // word itself; a non-final one has no candidate here and is
        // refused as a word with no dictionary entry by the caller.
        WordKind::Fuhivla if is_last_input => raw_candidate(full),
        _ => return Ok(None),
    };
    Ok(Some(vec![candidate]))
}

#[requires(true)]
#[ensures(true)]
fn unique_preserving_order<T: PartialEq>(values: Vec<T>) -> Vec<T> {
    let mut unique = Vec::new();
    for value in values {
        if !unique.contains(&value) {
            unique.push(value);
        }
    }
    unique
}

#[requires(true)]
#[ensures(true)]
fn word_type_is_direct_brivla(word_type: WordType) -> bool {
    matches!(
        word_type,
        WordType::Gismu
            | WordType::ExperimentalGismu
            | WordType::Lujvo
            | WordType::Fuivla
            | WordType::ObsoleteFuivla
    )
}

#[requires(true)]
#[ensures(ret -> word_type_is_direct_brivla(word_type))]
fn word_type_allows_final_brivla_core(word_type: WordType) -> bool {
    word_type_is_direct_brivla(word_type)
}

#[requires(true)]
#[ensures(true)]
fn build_result_for_mode(mode: JvozbaMode, candidate: LujvoCandidate) -> JvozbaBuildResult {
    let candidate = candidate.into_data();
    let mut segments = jvozba_segments_from_parts(candidate.parts);
    let mut word = candidate.word;
    if mode == JvozbaMode::Cmevla && candidate.domain == RafsiDomain::Brivla {
        word.push('s');
        segments.push(new!(JvozbaSegment {
            kind: JvozbaSegmentKind::Hyphen,
            text: "s".to_owned(),
        }));
    }
    new!(JvozbaBuildResult { word, segments })
}

#[requires(true)]
#[ensures(ret.len() == old(parts.len()))]
fn jvozba_segments_from_parts(parts: Vec<LujvoCandidateSegment>) -> Vec<JvozbaSegment> {
    parts
        .into_iter()
        .map(|part| match part.into_data() {
            data!(LujvoCandidateSegment::Rafsi { text, .. }) => new!(JvozbaSegment {
                kind: JvozbaSegmentKind::Rafsi,
                text,
            }),
            data!(LujvoCandidateSegment::Hyphen { hyphen }) => new!(JvozbaSegment {
                kind: JvozbaSegmentKind::Hyphen,
                text: hyphen.as_str().to_owned(),
            }),
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn render_no_form_message(word: &str, final_position: bool) -> String {
    if final_position {
        format!(
            "The dictionary word `{word}` gives no form that can end a word, so jvozba cannot use it."
        )
    } else {
        format!(
            "The dictionary word `{word}` gives no form that can start or continue a word, so jvozba cannot use it."
        )
    }
}

#[requires(true)]
#[ensures(true)]
fn is_fixed_universal_long_gismu_rafsi(dictionary: &Dictionary<'_>, rafsi_text: &str) -> bool {
    is_universal_gismu_long_rafsi(rafsi_text)
        && dictionary
            .lookup_word(&LookupKey::from_stored(rafsi_text))
            .is_some_and(|entry| {
                matches!(
                    entry.word_type,
                    WordType::Gismu | WordType::ExperimentalGismu
                )
            })
}

#[requires(true)]
#[ensures(true)]
fn is_universal_gismu_long_rafsi(rafsi_text: &str) -> bool {
    jbotci_dictionary::universal_gismu_rafsi_forms(rafsi_text)
        .iter()
        .any(|(rafsi, source)| rafsi == rafsi_text && *source == RafsiSource::UniversalLong)
}

#[requires(true)]
#[ensures(true)]
fn normalize_lujvo_like_input(raw_word: &str) -> String {
    normalized_spelling(raw_word)
}

/// The Lojban reading of a stored dictionary spelling, if it has one.
///
/// A stored spelling is data, and the dictionary gives it a typed key: a
/// literal key when the lookup converter reads no letter from it. A literal
/// spelling is never a pronounceable form. A spelling with a canonical key
/// has a reading only when the input normalization reads it as Lojban
/// letters. A spelling without a reading gives `None`. It never falls back
/// to `canonicalize_text`, which keeps unread characters and would offer `語`
/// or `#` as a form.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|reading| !reading.is_empty()))]
#[expensive_ensures(StoredKey::of(stored).is_none_or(|key| key.kind() == StoredKeyKind::Literal) -> ret.is_none(), "a literal spelling is never a pronounceable form")]
fn stored_reading(stored: &str) -> Option<String> {
    if StoredKey::of(stored).is_none_or(|key| key.kind() == StoredKeyKind::Literal) {
        return None;
    }
    normalize_lojban_input_text(stored.trim().trim_matches('.')).filter(|text| !text.is_empty())
}

/// Whether normalized Lojban text has no word break. A form must have none.
#[requires(true)]
#[ensures(true)]
fn has_no_word_break(text: &str) -> bool {
    !text.chars().any(is_separator_character)
}

#[requires(true)]
#[ensures(true)]
fn normalized_spelling(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('.');
    normalize_lojban_input_text(trimmed).unwrap_or_else(|| canonicalize_text(trimmed))
}

#[requires(true)]
#[ensures(!raw.trim().is_empty() -> !ret.is_empty())]
#[ensures(!normalized.is_empty() -> ret == normalized)]
fn offending_spelling(raw: &str, normalized: &str) -> String {
    if !normalized.is_empty() {
        return normalized.to_owned();
    }
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        normalized.to_owned()
    } else {
        trimmed.to_owned()
    }
}

#[requires((plan.domain == RafsiDomain::DirectName) == final_source.is_some())]
#[ensures(true)]
fn decomposition_from_parts<'a>(
    dictionary: &Dictionary<'a>,
    plan: &RafsiPlan<'_>,
    parts: &[LujvoPart],
    final_source: Option<SourceBinding>,
) -> Option<LujvoDecomposition<'a>> {
    let mut roles = plan.pieces.iter().peekable();
    let mut segments = Vec::with_capacity(parts.len());
    for segment in parts {
        let role = if matches!(segment, LujvoPart::Rafsi(_)) {
            Some(roles.next().expect("the plan supplies each rafsi").kind)
        } else {
            None
        };
        let binding = final_source.filter(|_| role.is_some() && roles.peek().is_none());
        segments.push(segment_with_sources(dictionary, segment, role, binding)?);
    }
    // A set keeps the first occurrence of each word in input order. A
    // search of the list for each word would grow with the square of the
    // number of words.
    let mut seen = std::collections::HashSet::new();
    let source_words = segments
        .iter()
        .flat_map(|segment| segment.sources.iter().map(|source| source.word))
        .filter(|word| seen.insert(*word))
        .collect();
    Some(new!(LujvoDecomposition {
        segments,
        source_words,
        origin: match plan.domain {
            RafsiDomain::Brivla => LujvoDecompositionOrigin::Lujvo,
            RafsiDomain::DirectName => LujvoDecompositionOrigin::Cmevla,
        },
    }))
}

#[requires(matches!(segment, LujvoPart::Rafsi(_)) == role.is_some())]
#[ensures(true)]
fn segment_with_sources<'a>(
    dictionary: &Dictionary<'a>,
    segment: &LujvoPart,
    role: Option<RafsiFormKind>,
    final_source: Option<SourceBinding>,
) -> Option<LujvoSegmentInfo<'a>> {
    let (kind, sources) = match (&segment, role) {
        (LujvoPart::Hyphen(_), None) => (DictionaryLujvoSegmentKind::Hyphen, Vec::new()),
        (LujvoPart::Rafsi(phonemes), Some(role)) => {
            // The shape query below selects the source index. The plan supplies the role.
            if let Some(binding) = final_source {
                match binding {
                    SourceBinding::UniqueBorrowing { .. } => (
                        DictionaryLujvoSegmentKind::FuivlaRafsi,
                        fuivla_rafsi_source_set(dictionary, phonemes.as_str()),
                    ),
                    SourceBinding::Ordinary { entry_index } => (
                        DictionaryLujvoSegmentKind::Rafsi,
                        vec![DictionaryLujvoSource {
                            entry_index,
                            word: dictionary.entry_for_index(entry_index)?.word,
                        }],
                    ),
                    SourceBinding::UnlistedGismuStem => {
                        (DictionaryLujvoSegmentKind::Rafsi, Vec::new())
                    }
                }
            } else if matches!(role, RafsiFormKind::Extended { .. })
                && is_fuhivla_rafsi_form(phonemes.as_str())
            {
                (
                    DictionaryLujvoSegmentKind::FuivlaRafsi,
                    fuivla_rafsi_source_set(dictionary, phonemes.as_str()),
                )
            } else {
                (
                    DictionaryLujvoSegmentKind::Rafsi,
                    primary_rafsi_source_text(dictionary, phonemes.as_str())
                        .into_iter()
                        .collect(),
                )
            }
        }
        _ => unreachable!("segment and occurrence agree"),
    };
    Some(new!(LujvoSegmentInfo {
        segment: segment.clone(),
        role,
        kind,
        sources
    }))
}

#[requires(true)]
#[ensures(true)]
fn primary_rafsi_source_text<'a>(
    dictionary: &Dictionary<'a>,
    surface: &str,
) -> Option<DictionaryLujvoSource<'a>> {
    if let Some(matched) = dictionary
        .lookup_rafsi(&LookupKey::from_stored(surface))
        .find(|matched| matched.source != RafsiSource::FuivlaStem)
    {
        return Some(DictionaryLujvoSource {
            entry_index: matched.entry_index,
            word: matched.entry.word,
        });
    }
    let entry_index = dictionary.lookup_word_index(&LookupKey::from_stored(surface))?;
    let entry = dictionary.entry_for_index(entry_index)?;
    word_type_is_direct_brivla(entry.word_type).then_some(DictionaryLujvoSource {
        entry_index,
        word: entry.word,
    })
}

/// The fu'ivla that a fu'ivla rafsi part comes from, ranked by score from
/// high to low. Entries with the same score are ordered by definition ID,
/// as in `lookup_words` and `lookup_rafsi`.
///
/// CLL 4.16 gives two forms. The full form is a fu'ivla itself before `'y`,
/// and it names that fu'ivla alone (owner rule, #1136): when fu'ivla entries
/// have the part's lookup key, they are the sources. Otherwise the sources
/// are the short forms, the derived stems in the rafsi index (`ierx` from
/// `ierxi`, `actce` from `actce'o`). Two short forms can still share a part,
/// and then the part names no single word.
#[requires(true)]
#[ensures(ret.iter().all(|source| source.entry_index.0 < dictionary.entries().len()))]
#[ensures(ret.windows(2).all(|pair| {
    let order = dictionary.entries()[pair[0].entry_index.0]
        .score
        .get()
        .total_cmp(&dictionary.entries()[pair[1].entry_index.0].score.get());
    order.is_gt() || (order.is_eq() && {
        let left = &dictionary.entries()[pair[0].entry_index.0];
        let right = &dictionary.entries()[pair[1].entry_index.0];
        (left.definition_id.0, pair[0].entry_index) < (right.definition_id.0, pair[1].entry_index)
    })
}), "the sources are ranked by score, then by definition ID")]
fn fuivla_rafsi_source_set<'a>(
    dictionary: &Dictionary<'a>,
    part: &str,
) -> Vec<DictionaryLujvoSource<'a>> {
    let full_forms = dictionary
        .lookup_words(&LookupKey::from_stored(part))
        .filter(|entry| entry.word_type.is_fuivla_like())
        .filter_map(|entry| {
            dictionary
                .entry_index_for_entry(entry)
                .map(|entry_index| DictionaryLujvoSource {
                    entry_index,
                    word: entry.word,
                })
        })
        .collect::<Vec<_>>();
    if !full_forms.is_empty() {
        return full_forms;
    }
    dictionary
        .lookup_rafsi(&LookupKey::from_stored(part))
        .filter(|matched| matched.source == RafsiSource::FuivlaStem)
        .map(|matched| DictionaryLujvoSource {
            entry_index: matched.entry_index,
            word: matched.entry.word,
        })
        .collect()
}

/// The lookup key of the one word that a set of fu'ivla rafsi sources names.
///
/// Entries that share a lookup key are one word, for example `onji` and
/// `.onji`. The part is ambiguous when its sources have more than one key:
/// two fu'ivla whose short forms are equal, such as `eska` and `esku`, which
/// both shorten to `esk`. Then the part names no word, and jvozba does not
/// offer it. A full form never has this problem, because it names only the
/// entries with its own key.
#[requires(true)]
#[ensures(true)]
fn single_word_key(sources: &[DictionaryLujvoSource<'_>]) -> Option<StoredKey> {
    let mut keys = sources.iter().map(|source| StoredKey::of(source.word));
    let first = keys.next()??;
    keys.all(|key| key.as_ref() == Some(&first))
        .then_some(first)
}

/// True when the fu'ivla rafsi part names exactly the word of `expected`.
#[requires(true)]
#[ensures(true)]
fn fuivla_rafsi_names_entry(dictionary: &Dictionary<'_>, part: &str, expected: EntryIndex) -> bool {
    fuivla_rafsi_mismatch(dictionary, part, expected).is_none()
}

/// `None` when the fu'ivla rafsi part names exactly the word of `expected`,
/// or else how it fails.
///
/// One source set answers both questions: whether the part names one word,
/// and whether that word includes `expected`.
#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.is_none() -> fuivla_rafsi_source_set(dictionary, part).iter().any(|source| source.entry_index == expected))]
fn fuivla_rafsi_mismatch(
    dictionary: &Dictionary<'_>,
    part: &str,
    expected: EntryIndex,
) -> Option<SourceMismatchKind> {
    #[cfg(test)]
    failure::SOURCE_LOOKUPS.set(failure::SOURCE_LOOKUPS.get() + 1);
    let sources = fuivla_rafsi_source_set(dictionary, part);
    if sources.is_empty() {
        Some(SourceMismatchKind::Missing)
    } else if single_word_key(&sources).is_none() {
        Some(SourceMismatchKind::Ambiguous)
    } else if !sources.iter().any(|source| source.entry_index == expected) {
        Some(SourceMismatchKind::Different)
    } else {
        None
    }
}

/// True when the sources of an ordinary rafsi part include the entry at
/// `expected`.
///
/// The sources are the entries that list or derive the form as a rafsi. When
/// no entry does, the part is a full word, and its sources are the direct
/// brivla entries with that lookup key. The part does not have to rank the
/// entry first: `lengu` and `lenga` share the form `leng`, so `lengykla` is a
/// valid build from `lengu`.
#[requires(true)]
#[ensures(true)]
fn rafsi_part_names_entry(
    dictionary: &Dictionary<'_>,
    surface: &str,
    expected: EntryIndex,
) -> bool {
    rafsi_part_mismatch(dictionary, surface, expected).is_none()
}

/// The detail of [`rafsi_part_names_entry`]: `None` when the part names the
/// entry, or else how it fails.
/// A part that is no listed rafsi and no direct brivla names no word.
#[requires(true)]
#[ensures(true)]
fn rafsi_part_mismatch(
    dictionary: &Dictionary<'_>,
    surface: &str,
    expected: EntryIndex,
) -> Option<OrdinaryMismatch> {
    #[cfg(test)]
    failure::SOURCE_LOOKUPS.set(failure::SOURCE_LOOKUPS.get() + 1);
    let mut rafsi_sources = dictionary
        .lookup_rafsi(&LookupKey::from_stored(surface))
        .filter(|matched| matched.source != RafsiSource::FuivlaStem)
        .peekable();
    if rafsi_sources.peek().is_some() {
        return (!rafsi_sources.any(|matched| matched.entry_index == expected))
            .then_some(OrdinaryMismatch::Different);
    }
    let key = StoredKey::of(surface);
    if dictionary.entry_for_index(expected).is_some_and(|entry| {
        word_type_is_direct_brivla(entry.word_type) && StoredKey::of(entry.word) == key
    }) {
        return None;
    }
    let names_brivla = dictionary
        .lookup_words(&LookupKey::from_stored(surface))
        .any(|entry| word_type_is_direct_brivla(entry.word_type));
    Some(if names_brivla {
        OrdinaryMismatch::Different
    } else {
        OrdinaryMismatch::Missing
    })
}

/// Source qualification does not depend on successful joining or whole-word parsing.
#[requires(true)]
#[ensures(true)]
fn form_names_input(
    dictionary: &Dictionary<'_>,
    input: &ExpandedInput<'_>,
    kind: RafsiFormKind,
    surface: &str,
) -> bool {
    form_source_mismatch(dictionary, input, kind, surface).is_none()
}

/// How a form fails to name the source of its input: the rule, and the
/// entry that the piece must name when it has one. It copies nothing. The
/// witness of a group copies the headword of the entry, once per rule.
#[invariant(*rule == SourceRule::Kept -> expected.is_none(), "a kept form with no source names no entry")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceFault {
    pub(crate) rule: SourceRule,
    pub(crate) expected: Option<EntryIndex>,
}

impl SourceFault {
    /// The typed mismatch of a witness, with the headword of the entry.
    #[requires(true)]
    #[ensures(ret.rule == self.rule)]
    pub(crate) fn mismatch(&self, dictionary: &Dictionary<'_>) -> SourceMismatch {
        #[cfg(test)]
        failure::HEADWORD_COPIES.set(failure::HEADWORD_COPIES.get() + 1);
        new!(SourceMismatch {
            rule: self.rule,
            required: self
                .expected
                .and_then(|expected| dictionary.entry_for_index(expected))
                .map(|entry| entry.word.to_owned())
                .filter(|word| !word.is_empty()),
        })
    }
}

/// `None` when the form names the source of `input`, or else how it fails.
#[requires(true)]
#[ensures(true)]
fn form_source_mismatch(
    dictionary: &Dictionary<'_>,
    input: &ExpandedInput<'_>,
    kind: RafsiFormKind,
    surface: &str,
) -> Option<SourceFault> {
    // Use the shape only to select the dictionary source index. The caller supplies the role.
    let names_entry = |expected: EntryIndex| {
        let borrowing = kind == RafsiFormKind::NameFuhivlaStem
            || (matches!(kind, RafsiFormKind::Extended { .. }) && is_fuhivla_rafsi_form(surface));
        let rule = if borrowing {
            SourceRule::Borrowing {
                kind: fuivla_rafsi_mismatch(dictionary, surface, expected)?,
            }
        } else {
            SourceRule::Ordinary {
                kind: rafsi_part_mismatch(dictionary, surface, expected)?,
            }
        };
        Some(new!(SourceFault {
            rule,
            expected: Some(expected),
        }))
    };
    let kept_differs = || {
        Some(new!(SourceFault {
            rule: SourceRule::Kept,
            expected: None,
        }))
    };
    match input {
        ExpandedInput::DictionaryWord(expected) => names_entry(*expected),
        ExpandedInput::KeptRafsi(kept) => match kept.source {
            Some(source) => names_entry(source),
            None if surface == kept.form => None,
            None => kept_differs(),
        },
        ExpandedInput::FinalPart(part) => match part.source {
            Some(source) => names_entry(source),
            None if surface == part.form
                || (part.kind == FinalPartKind::Gismu
                    && surface == long_gismu_stem(&part.form)) =>
            {
                None
            }
            None => kept_differs(),
        },
        ExpandedInput::FixedRafsi(_) | ExpandedInput::UnlistedWord(_) => None,
    }
}

/// Every recognized form must retain its requested source. The search uses
/// [`first_source_mismatch`]. Tests use this projection.
#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn sources_match(
    dictionary: &Dictionary<'_>,
    inputs: &[ExpandedInput<'_>],
    parsed: &RecognizedRafsiPlan<'_>,
) -> bool {
    inputs.len() == parsed.parts().len()
        && first_source_mismatch(dictionary, inputs, parsed).is_none()
}

/// The first recognized form that does not name its source, with its piece
/// index.
#[requires(inputs.len() == parsed.parts().len(), "a recognized plan has one part for each piece")]
#[ensures(ret.as_ref().is_none_or(|(piece, _)| *piece < inputs.len()))]
fn first_source_mismatch(
    dictionary: &Dictionary<'_>,
    inputs: &[ExpandedInput<'_>],
    parsed: &RecognizedRafsiPlan<'_>,
) -> Option<(usize, SourceFault)> {
    inputs
        .iter()
        .zip(parsed.parts())
        .enumerate()
        .find_map(|(piece, (input, form))| {
            let surface = form.body().iter().collect::<String>();
            form_source_mismatch(dictionary, input, form.kind(), &surface)
                .map(|mismatch| (piece, mismatch))
        })
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    use super::*;
    use jbotci_interrupt::assert_exit_check;
    use jbotci_morphology::normalize_latin_apostrophe;

    #[requires(true)]
    #[ensures(true)]
    fn test_sources_match(
        dictionary: &Dictionary<'_>,
        inputs: &[ExpandedInput<'_>],
        parts: &[LujvoPart],
    ) -> bool {
        let text = parts
            .iter()
            .map(|part| part.phonemes().as_str())
            .collect::<String>();
        let token = CancellationToken::never();
        let parts_match = |plan: &RafsiPlan<'_>| {
            plan.parts().is_some_and(|actual| {
                actual.len() == parts.len()
                    && actual.iter().zip(parts).all(|(actual, expected)| {
                        matches!(actual, LujvoPart::Rafsi(_))
                            == matches!(expected, LujvoPart::Rafsi(_))
                            && canonicalize_text(actual.phonemes().as_str())
                                == canonicalize_text(expected.phonemes().as_str())
                    })
            })
        };
        let canonical = canonicalize_text(&text);
        if single_bare_word(&canonical, &token)
            .unwrap()
            .is_some_and(|word| word.kind() == WordKind::Cmevla)
            && find_name_rafsi_plan(&canonical, &token, |plan, _| {
                // The reader proved every joint with the name reading convention.
                (parts_match(plan)
                    && inputs.len() == plan.pieces.len()
                    && inputs.iter().zip(plan.pieces).all(|(input, piece)| {
                        let surface = plan.phonemes[piece.start..piece.body_end]
                            .iter()
                            .collect::<String>();
                        form_names_input(dictionary, input, piece.kind, &surface)
                    }))
                .then_some(())
            })
            .unwrap()
            .is_some()
        {
            return true;
        }

        single_bare_word(&text, &token)
            .unwrap()
            .and_then(|word| brivla_rafsi_plan_from_word(&word, &token).unwrap())
            .is_some_and(|plan| {
                let view = plan.as_plan();
                parts_match(&view)
                    && jbotci_morphology::recognize_rafsi_plan(&view, &token)
                        .unwrap()
                        .is_some_and(|recognized| sources_match(dictionary, inputs, &recognized))
            })
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_cmevla_word(text: &str, cancellation: &CancellationToken) -> Result<bool, JvozbaError> {
        Ok(single_bare_word(text, cancellation)
            .map_err(interrupted)?
            .is_some_and(|word| word.kind() == WordKind::Cmevla))
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_expanded_gismu_error_names_its_missing_stem() {
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let inputs = [
            JvozbaInput::Word("selbroda".to_owned()),
            JvozbaInput::Word("klama".to_owned()),
        ];
        for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
            let error = build_best_jvozba_detailed(mode, dictionary, &inputs, &token).unwrap_err();
            assert_eq!(error.to_string(), "The word `broda` has no rafsi `brod`.");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejects_a_word_over_the_letter_limit_before_expansion() {
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = JvozbaInput::Word("ku'arky".repeat(96) + "klam");
        let error = build_best_jvozba_detailed_within(
            JvozbaMode::Cmevla,
            dictionary,
            &[word, JvozbaInput::Word("klama".to_owned())],
            new!(JvozbaBuildLimits {
                max_pieces: 2,
                max_placements: 1,
                max_spelling_letters: 256,
            }),
            &token,
        )
        .unwrap_err();
        assert_eq!(
            error,
            JvozbaError::TooMuchWork {
                measure: JvozbaWorkMeasure::SpellingLetters,
                amount: 676,
                limit: 256,
            }
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_fixed_rafsi_that_canonicalizes_to_nothing_is_empty() {
        let dictionary = jbotci_dictionary_data::english();
        for rafsi in [",", ",,", "\u{0301}"] {
            let error = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[
                    JvozbaInput::FixedRafsi(rafsi.to_owned()),
                    JvozbaInput::Word("klama".to_owned()),
                ],
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect_err("a rafsi with no letters");
            assert_eq!(error, JvozbaError::FixedRafsiEmpty, "{rafsi:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_typed_character_that_gentufa_rejects_is_named() {
        // A typed word or fixed rafsi is keyed with the typed-query rule, so a
        // non-stress diacritic or a symbol is an error that names it, as
        // vlacku reports it. The index rule, which would read `klâma` as
        // `klama`, is only for stored headwords.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let rafsi = |text: &str| JvozbaInput::FixedRafsi(text.to_owned());
        for (inputs, typed, character) in [
            (vec![word("klâma"), word("gasnu")], "klâma", 'â'),
            (vec![word("çmene"), word("gasnu")], "çmene", 'ç'),
            (vec![word("klämä"), word("gasnu")], "klämä", 'ä'),
            (vec![word("kľama"), word("gasnu")], "kľama", 'ľ'),
            (vec![word("gâsnu"), word("klâma")], "gâsnu", 'â'),
            (vec![word("klama#"), word("gasnu")], "klama#", '#'),
            (vec![word("klaqma"), word("gasnu")], "klaqma", 'q'),
            (vec![rafsi("klâ"), word("gasnu")], "klâ", 'â'),
        ] {
            let error = build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, &token)
                .expect_err("a rejected character");
            assert_eq!(
                error,
                JvozbaError::InvalidCharacter {
                    word: typed.to_owned(),
                    character,
                },
                "{inputs:?}"
            );
        }
        assert_eq!(
            build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[word("klâma"), word("gasnu")],
                &token
            )
            .unwrap_err()
            .to_string(),
            "Invalid Lojban word: klâma (unsupported character `â`)."
        );
        // The decomposed spelling is rejected too.
        let decomposed = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[word("kla\u{0302}ma"), word("gasnu")],
            &token,
        )
        .expect_err("a non-stress mark");
        assert!(
            matches!(decomposed, JvozbaError::InvalidCharacter { .. }),
            "{decomposed:?}"
        );
        // A fixed rafsi in another script converts as a word does.
        for inputs in [
            vec![word("клама"), word("gasnu")],
            vec![rafsi("кла"), word("gasnu")],
        ] {
            let result = build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, &token)
                .unwrap_or_else(|error| panic!("{inputs:?}: {error}"));
            assert_eq!(result.word, "klagau", "{inputs:?}");
        }
        // The pane does not admit such a word.
        assert_eq!(
            word_can_enter_jvozba_pane(dictionary, "klâma", &token),
            Ok(false)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_word_that_canonicalizes_to_nothing_has_no_dictionary_entry() {
        let dictionary = jbotci_dictionary_data::english();
        let error = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[
                JvozbaInput::Word(",".to_owned()),
                JvozbaInput::Word("klama".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect_err("a comma is not a dictionary word");
        assert_eq!(
            error,
            JvozbaError::NoDictionaryEntry {
                offending: ",".to_owned()
            }
        );
        assert_eq!(error.to_string(), "No dictionary entry for `,`.");
        // Spaces around removed marks do not make a name, and a word of
        // spaces only is empty.
        for (word, expected) in [
            (
                " , ",
                JvozbaError::NoDictionaryEntry {
                    offending: ",".to_owned(),
                },
            ),
            (
                " \u{0301} ",
                JvozbaError::NoDictionaryEntry {
                    offending: "\u{0301}".to_owned(),
                },
            ),
            ("   ", JvozbaError::WordEmpty),
            ("", JvozbaError::WordEmpty),
        ] {
            let error = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[
                    JvozbaInput::Word(word.to_owned()),
                    JvozbaInput::Word("klama".to_owned()),
                ],
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect_err("no letters");
            assert_eq!(error, expected, "{word:?}");
        }
    }

    /// The figures the Discord service uses, so the boundaries these tests
    /// pin are the ones a caller with a deadline actually applies.
    #[requires(true)]
    #[ensures(true)]
    fn bounded() -> JvozbaBuildLimits {
        new!(JvozbaBuildLimits {
            max_pieces: 24,
            max_placements: 8192,
            max_spelling_letters: 256,
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_bounded_build_refuses_an_oversized_search_before_it_starts() {
        let dictionary = jbotci_dictionary_data::english();
        // The final `klama` is now one proposal instead of two enum
        // variants. Nine words fit. Ten words exceed the placement limit
        // even if the final consonant stem is excluded: 10 * 2^10.
        let ordinary = (0..9)
            .map(|_| JvozbaInput::Word("klama".to_owned()))
            .collect::<Vec<_>>();
        assert_eq!(
            build_best_jvozba_detailed_within(
                JvozbaMode::Lujvo,
                dictionary,
                &ordinary,
                bounded(),
                &jbotci_interrupt::CancellationToken::never()
            )
            .expect("inside the limits")
            .word,
            "klaklaklaklaklaklaklaklakla"
        );
        // Ten words are past the placement limit before any spelling is scored.
        // The budget allows 32 completed spellings. A refusal scores none.
        // The charge panics when a search passes that budget.
        let (error, _) = jbotci_morphology::with_lujvo_search_budget(32, || {
            build_best_jvozba_detailed_within(
                JvozbaMode::Lujvo,
                dictionary,
                &(0..10)
                    .map(|_| JvozbaInput::Word("klama".to_owned()))
                    .collect::<Vec<_>>(),
                bounded(),
                &jbotci_interrupt::CancellationToken::never(),
            )
        });
        assert!(
            matches!(
                error,
                Err(JvozbaError::TooMuchWork {
                    measure: JvozbaWorkMeasure::Placements,
                    ..
                })
            ),
            "ten words must be refused for placements, got {error:?}"
        );

        // Sixty-four words are refused on the piece count, before a search.
        // The budget is zero. A search charges one and the budget panics.
        let explosive = (0..64)
            .map(|_| JvozbaInput::Word("klama".to_owned()))
            .collect::<Vec<_>>();
        let (error, _) = jbotci_morphology::with_lujvo_search_budget(0, || {
            build_best_jvozba_detailed_within(
                JvozbaMode::Lujvo,
                dictionary,
                &explosive,
                bounded(),
                &jbotci_interrupt::CancellationToken::never(),
            )
        });
        let error = error.expect_err("above the limits");
        let message = error.to_string();
        assert!(message.contains("pieces to combine"), "{message}");
        assert!(message.contains("Use fewer or shorter pieces"), "{message}");

        // Inputs that only grow once dictionary lujvo expand are refused on
        // the expanded count, not the count the user typed.
        // Dictionary expansion refuses on the piece count, before a search.
        // The budget is zero. A search charges one and the budget panics.
        let expanding = (0..20)
            .map(|_| JvozbaInput::Word("jbobau".to_owned()))
            .collect::<Vec<_>>();
        let (error, _) = jbotci_morphology::with_lujvo_search_budget(0, || {
            build_best_jvozba_detailed_within(
                JvozbaMode::Cmevla,
                dictionary,
                &expanding,
                bounded(),
                &jbotci_interrupt::CancellationToken::never(),
            )
        });
        assert_eq!(
            error,
            Err(JvozbaError::TooMuchWork {
                measure: JvozbaWorkMeasure::Pieces,
                amount: 40,
                limit: 24,
            })
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn each_limit_measures_its_own_part_of_the_work() {
        let piece = |text: &str| raw_candidate(text.to_owned());
        let single = vec![vec![piece("kla")], vec![piece("bajra")]];
        assert!(!placements_exceed_limit(&single, 2));
        assert_eq!(preflight_spelling_letters(&single), Some(9));

        // Three pieces of two candidates each: 8 spellings, 24 placements.
        let branching = vec![vec![piece("kla"), piece("klam")]; 3];
        assert!(!placements_exceed_limit(&branching, 24));
        assert!(placements_exceed_limit(&branching, 23));
        // The longest spelling counts the longest candidate of every piece
        // plus one hyphen per junction.
        assert_eq!(preflight_spelling_letters(&branching), Some(14));

        // A space too large to count answers without overflowing.
        let explosive = vec![vec![piece("kla"), piece("klam")]; 80];
        assert!(placements_exceed_limit(&explosive, u64::MAX - 1));

        // Few choices can still mean a long spelling, which is refused on
        // its own measure.
        let dictionary = jbotci_dictionary_data::english();
        let long = build_best_jvozba_detailed_within(
            JvozbaMode::Lujvo,
            dictionary,
            &[
                JvozbaInput::Word("klama".to_owned()),
                JvozbaInput::Word("bajra".to_owned()),
            ],
            new!(JvozbaBuildLimits {
                max_pieces: 24,
                max_placements: 8192,
                max_spelling_letters: 4,
            }),
            &jbotci_interrupt::CancellationToken::never(),
        );
        assert!(
            matches!(
                long,
                Err(JvozbaError::TooMuchWork {
                    measure: JvozbaWorkMeasure::SpellingLetters,
                    ..
                })
            ),
            "{long:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_unbounded_api_still_builds_what_a_bounded_caller_refuses() {
        // Twenty-five fixed rafsi are one spelling, so the search is cheap
        // however many pieces there are: the bounded caller still refuses it
        // on its piece count, and the long-standing entry point still builds
        // it, which is the behaviour that must not change.
        let dictionary = jbotci_dictionary_data::english();
        let pieces = (0..25)
            .map(|_| JvozbaInput::FixedRafsi("kla".to_owned()))
            .collect::<Vec<_>>();
        assert_eq!(
            build_best_jvozba_detailed_within(
                JvozbaMode::Lujvo,
                dictionary,
                &pieces,
                bounded(),
                &jbotci_interrupt::CancellationToken::never()
            ),
            Err(JvozbaError::TooMuchWork {
                measure: JvozbaWorkMeasure::Pieces,
                amount: 25,
                limit: 24,
            })
        );
        assert_eq!(
            build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &pieces,
                &jbotci_interrupt::CancellationToken::never()
            )
            .expect("no caller limit")
            .word,
            "kla".repeat(25)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_unbounded_build_refuses_a_search_it_cannot_even_count() {
        // No caller limit still leaves the arithmetic one: eighty ordinary
        // words offer more spellings than a 64-bit count can hold, and a
        // search whose size cannot be counted cannot be finished either. The
        // refusal is therefore part of the unbounded API, not only of the
        // bounded one, which is why every caller of it must handle it.
        let dictionary = jbotci_dictionary_data::english();
        let words = (0..80)
            .map(|_| JvozbaInput::Word("klama".to_owned()))
            .collect::<Vec<_>>();
        assert_eq!(
            build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &words,
                &jbotci_interrupt::CancellationToken::never()
            ),
            Err(JvozbaError::TooMuchWork {
                measure: JvozbaWorkMeasure::Placements,
                amount: u64::MAX,
                limit: u64::MAX,
            })
        );
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn with_source_dictionary(
        entries: &[jbotci_dictionary::DictionaryEntry<'_>],
        test: impl FnOnce(&Dictionary<'_>),
    ) {
        use jbotci_dictionary::{RafsiIndexEntry, WordIndexEntry, build_owned_indexes};

        let indexes = build_owned_indexes(entries).unwrap();
        let words = indexes
            .word_index
            .iter()
            .map(|entry| WordIndexEntry {
                key: entry.key.as_key_ref(),
                targets: &entry.targets,
            })
            .collect::<Vec<_>>();
        let rafsi = indexes
            .rafsi_index
            .iter()
            .map(|entry| RafsiIndexEntry {
                key: entry.key.as_key_ref(),
                targets: &entry.targets,
            })
            .collect::<Vec<_>>();
        let dictionary =
            Dictionary::from_static_slices(entries, &words, &rafsi, &[], &[], &[], &[], 0);
        test(&dictionary);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decomposition_and_expansion_keep_the_original_rafsi_entry() {
        use jbotci_dictionary::{DictionaryEntry, Rafsi, RafsiClaimKind, Score};

        let english = jbotci_dictionary_data::english();
        let listed = [Rafsi {
            form: "dat",
            standing: RafsiClaimKind::Official,
        }];
        let datni = DictionaryEntry {
            rafsi: &listed,
            ..*english
                .lookup_word(&LookupKey::from_stored("datni"))
                .unwrap()
        };
        let dat_ni = DictionaryEntry {
            word: "dat,ni",
            rafsi: &[],
            score: Score(datni.score.get() + 1.0),
            ..datni
        };
        let sidbo = *english
            .lookup_word(&LookupKey::from_stored("sidbo"))
            .unwrap();
        let token = CancellationToken::never();
        with_source_dictionary(&[datni, dat_ni, sidbo], |dictionary| {
            assert_eq!(
                dictionary
                    .lookup_word(&LookupKey::from_stored("datni"))
                    .unwrap()
                    .word,
                "dat,ni"
            );
            let decomposition = decompose_lujvo_like(dictionary, "datsi'o", &token)
                .unwrap()
                .unwrap();
            let source = &decomposition.segments[0].sources[0];
            assert_eq!(source.entry_index, EntryIndex(0));
            assert_eq!(source.word, "datni");
            let result = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[JvozbaInput::Word("datsi'o".to_owned())],
                &token,
            )
            .unwrap();
            assert_eq!(result.word, "datsi'o");
            let selected = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[
                    JvozbaInput::DictionaryWord {
                        entry_index: EntryIndex(0),
                        word: "datni".to_owned(),
                    },
                    JvozbaInput::Word("sidbo".to_owned()),
                ],
                &token,
            )
            .unwrap();
            assert_eq!(selected.word, "datsi'o");
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_selected_entry_with_no_readable_letters_keeps_its_listed_rafsi() {
        use jbotci_dictionary::{DictionaryEntry, Rafsi, RafsiClaimKind};

        let english = jbotci_dictionary_data::english();
        let listed = [Rafsi {
            form: "sel",
            standing: RafsiClaimKind::Official,
        }];
        let opaque = DictionaryEntry {
            word: "語",
            word_type: WordType::Fuivla,
            rafsi: &listed,
            ..*english
                .lookup_word(&LookupKey::from_stored("klama"))
                .unwrap()
        };
        let token = CancellationToken::never();
        with_source_dictionary(&[opaque], |dictionary| {
            let selected = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[
                    JvozbaInput::DictionaryWord {
                        entry_index: EntryIndex(0),
                        word: "語".to_owned(),
                    },
                    JvozbaInput::FixedRafsi("kla".to_owned()),
                ],
                &token,
            )
            .unwrap();
            assert_eq!(selected.word, "selkla");
            // The typed spelling still follows the strict rule: it has no
            // readable letters, so it names no word.
            assert!(
                build_best_jvozba_detailed(
                    JvozbaMode::Lujvo,
                    dictionary,
                    &[
                        JvozbaInput::Word("語".to_owned()),
                        JvozbaInput::FixedRafsi("kla".to_owned()),
                    ],
                    &token,
                )
                .is_err()
            );
        });
    }

    /// A selected entry whose headword or listed rafsi has no Lojban reading
    /// offers none of those spellings as a form, in either position and in
    /// either mode. When nothing with a reading is left, the refusal names
    /// the spellings that have no reading. It names no rule, because no
    /// spelling was built.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_spelling_with_no_reading_is_never_a_candidate() {
        use jbotci_dictionary::{DictionaryEntry, Rafsi, RafsiClaimKind};

        let english = jbotci_dictionary_data::english();
        let klama = english
            .lookup_word(&LookupKey::from_stored("klama"))
            .unwrap();
        let rafsi = |form| Rafsi {
            form,
            standing: RafsiClaimKind::Official,
        };
        let hash = [rafsi("#")];
        let hash_and_sel = [rafsi("#"), rafsi("sel")];
        let hash_and_kla = [rafsi("#"), rafsi("kla")];
        let entries = [
            // 0: no reading and no listed rafsi.
            DictionaryEntry {
                word: "語",
                word_type: WordType::Fuivla,
                rafsi: &[],
                ..*klama
            },
            // 1: no reading, and a listed rafsi with no reading.
            DictionaryEntry {
                word: "語",
                word_type: WordType::Fuivla,
                rafsi: &hash,
                ..*klama
            },
            // 2: no reading, and one listed rafsi with a reading.
            DictionaryEntry {
                word: "語",
                word_type: WordType::Fuivla,
                rafsi: &hash_and_sel,
                ..*klama
            },
            // 3: a gismu with a reading, and a listed rafsi with none.
            DictionaryEntry {
                word: "klama",
                word_type: WordType::Gismu,
                rafsi: &hash_and_kla,
                ..*klama
            },
        ];
        let token = CancellationToken::never();
        with_source_dictionary(&entries, |dictionary| {
            let recognition = RafsiSpellingSession::new(&token);
            let forms = |mode, index: usize, is_last_input| {
                candidate_list_for_input(
                    mode,
                    dictionary,
                    is_last_input,
                    ExpandedInput::DictionaryWord(EntryIndex(index)),
                    &recognition,
                )
                .map(|candidates| {
                    candidates
                        .iter()
                        .map(|candidate| candidate.as_text().to_owned())
                        .collect::<Vec<_>>()
                })
                .map_err(|error| match error.into_data() {
                    data!(CandidateListError::Refused(error)) => error,
                    other => panic!("unexpected candidate error {other:?}"),
                })
            };
            let unread = |unread_rafsi: &[&str]| JvozbaError::NoLojbanReading {
                entry: new!(UnreadEntry {
                    word: "語".to_owned(),
                    unread_rafsi: unread_rafsi.iter().map(|form| (*form).to_owned()).collect(),
                }),
            };
            let build = |mode, inputs: &[JvozbaInput]| {
                build_best_jvozba_detailed(mode, dictionary, inputs, &token)
            };
            let selected = |index: usize| JvozbaInput::DictionaryWord {
                entry_index: EntryIndex(index),
                word: entries[index].word.to_owned(),
            };
            let kla = || JvozbaInput::FixedRafsi("kla".to_owned());
            for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
                for is_last_input in [false, true] {
                    assert_eq!(forms(mode, 0, is_last_input), Err(unread(&[])));
                    assert_eq!(forms(mode, 1, is_last_input), Err(unread(&["#"])));
                    assert_eq!(forms(mode, 2, is_last_input), Ok(vec!["sel".to_owned()]));
                    let gismu = forms(mode, 3, is_last_input).unwrap();
                    assert!(!gismu.iter().any(|form| form.contains('#')), "{gismu:?}");
                    if mode == JvozbaMode::Cmevla && is_last_input {
                        // A name ends in a consonant when it can.
                        assert_eq!(gismu, ["klam"]);
                    } else {
                        assert!(gismu.contains(&"kla".to_owned()), "{gismu:?}");
                    }
                }
                for index in [0, 1] {
                    let expected = if index == 0 {
                        unread(&[])
                    } else {
                        unread(&["#"])
                    };
                    assert_eq!(
                        build(mode, &[selected(index), kla()]),
                        Err(expected.clone())
                    );
                    assert_eq!(build(mode, &[kla(), selected(index)]), Err(expected));
                }
            }
            assert_eq!(
                unread(&[]).to_string(),
                "The dictionary word `語` has no Lojban reading, so jvozba cannot use it."
            );
            assert_eq!(
                unread(&["#"]).to_string(),
                "The dictionary word `語` and its listed rafsi `#` have no Lojban reading, so jvozba cannot use them."
            );
            // The control: the listed reading still builds, first in lujvo
            // mode and last in name mode.
            assert_eq!(
                build(JvozbaMode::Lujvo, &[selected(2), kla()])
                    .unwrap()
                    .word,
                "selkla"
            );
            assert_eq!(
                build(JvozbaMode::Cmevla, &[kla(), selected(2)])
                    .unwrap()
                    .word,
                "klasel"
            );
            // The vlacku card admits an entry to the jvozba pane only when it
            // offers a form.
            let admitted =
                |index| entry_can_enter_jvozba_pane(dictionary, EntryIndex(index), &token);
            assert_eq!(admitted(0), Ok(false));
            assert_eq!(admitted(1), Ok(false));
            assert_eq!(admitted(2), Ok(true));
            assert_eq!(admitted(3), Ok(true));
            // A listed rafsi on the card gets an add action only when the
            // fixed rafsi input can read it.
            assert!(fixed_rafsi_can_enter_jvozba_pane("sel"));
            assert!(!fixed_rafsi_can_enter_jvozba_pane("#"));
            assert!(!fixed_rafsi_can_enter_jvozba_pane("語"));
        });
    }

    /// A fixed rafsi with a word break is several words. It gets one typed
    /// refusal in every position and mode. Before, a nonfinal one reached the
    /// universal forms, which cut `kla a` to `kla `.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_fixed_rafsi_of_several_words_is_refused_in_every_position() {
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let fixed = |text: &str| JvozbaInput::FixedRafsi(text.to_owned());
        for typed in ["kla a", "kla.a", "kla .a", "kla\ta", " kla.a "] {
            let refusal = JvozbaError::FixedRafsiNotOneWord {
                offending: typed.trim().to_owned(),
            };
            for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
                for inputs in [
                    vec![fixed(typed), word("klama")],
                    vec![word("klama"), fixed(typed)],
                    vec![word("klama"), fixed(typed), word("klama")],
                    vec![fixed(typed), fixed("kla")],
                ] {
                    assert_eq!(
                        build_best_jvozba_detailed(mode, dictionary, &inputs, &token),
                        Err(refusal.clone()),
                        "{mode:?} {inputs:?}"
                    );
                }
            }
            assert!(!fixed_rafsi_can_enter_jvozba_pane(typed), "{typed:?}");
        }
        assert_eq!(
            JvozbaError::FixedRafsiNotOneWord {
                offending: "kla.a".to_owned()
            }
            .to_string(),
            "Fixed rafsi `kla.a` is more than one word."
        );
        // The control: the same letters as one form still build.
        assert_eq!(
            build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[fixed("kla"), word("klama")],
                &token
            )
            .unwrap()
            .word,
            "klakla"
        );
    }

    /// An entry with no form for a position gets a refusal that names that
    /// cause in both modes. Before, the final lujvo case advised `--cmevla`
    /// and the other cases said only that no rafsi was available.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_entry_with_no_form_for_a_position_names_that_cause() {
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        for (inputs, expected) in [
            (
                vec![word("klama"), word("zei")],
                "The dictionary word `zei` gives no form that can end a word, so jvozba cannot use it.",
            ),
            (
                vec![word("zei"), word("klama")],
                "The dictionary word `zei` gives no form that can start or continue a word, so jvozba cannot use it.",
            ),
            (
                vec![word("klama"), word("abu zei sance")],
                "The dictionary word `abu zei sance` gives no form that can end a word, so jvozba cannot use it.",
            ),
        ] {
            for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
                let error = build_best_jvozba_detailed(mode, dictionary, &inputs, &token)
                    .expect_err("an entry with no form cannot build");
                assert_eq!(error.to_string(), expected, "{mode:?} {inputs:?}");
            }
        }
    }

    /// A stored headword or listed rafsi with a word break gives no form.
    /// Before, the universal forms cut a gismu headword `kla.a`, the whole
    /// reading was a final candidate, and a listed rafsi `se l` was a
    /// candidate.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stored_spelling_of_several_words_is_never_a_candidate() {
        use jbotci_dictionary::{DictionaryEntry, Rafsi, RafsiClaimKind};

        let english = jbotci_dictionary_data::english();
        let klama = english
            .lookup_word(&LookupKey::from_stored("klama"))
            .unwrap();
        let rafsi = |form| Rafsi {
            form,
            standing: RafsiClaimKind::Official,
        };
        let broken_and_sel = [rafsi("se l"), rafsi("sel")];
        let entries = [
            // 0: a gismu headword of two words with no listed rafsi.
            DictionaryEntry {
                word: "kla.a",
                word_type: WordType::Gismu,
                rafsi: &[],
                ..*klama
            },
            // 1: a fu'ivla headword of two words.
            DictionaryEntry {
                word: "tci la",
                word_type: WordType::Fuivla,
                rafsi: &[],
                ..*klama
            },
            // 2: a listed rafsi of two words beside one of one word.
            DictionaryEntry {
                word: "klama",
                word_type: WordType::Gismu,
                rafsi: &broken_and_sel,
                ..*klama
            },
        ];
        let token = CancellationToken::never();
        with_source_dictionary(&entries, |dictionary| {
            let recognition = RafsiSpellingSession::new(&token);
            let forms = |mode, index: usize, is_last_input| {
                candidate_list_for_input(
                    mode,
                    dictionary,
                    is_last_input,
                    ExpandedInput::DictionaryWord(EntryIndex(index)),
                    &recognition,
                )
                .map(|candidates| {
                    candidates
                        .iter()
                        .map(|candidate| candidate.as_text().to_owned())
                        .collect::<Vec<_>>()
                })
                .map_err(|error| match error.into_data() {
                    data!(CandidateListError::Refused(error)) => error,
                    other => panic!("unexpected candidate error {other:?}"),
                })
            };
            for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
                for is_last_input in [false, true] {
                    for index in [0, 1] {
                        let expected = JvozbaError::NoFormForPosition {
                            word: entries[index].word.to_owned(),
                            final_position: is_last_input,
                        };
                        assert_eq!(forms(mode, index, is_last_input), Err(expected));
                    }
                    let gismu = forms(mode, 2, is_last_input).unwrap();
                    assert!(
                        gismu.iter().all(|form| has_no_word_break(form)),
                        "{gismu:?}"
                    );
                    assert!(gismu.contains(&"sel".to_owned()), "{gismu:?}");
                }
            }
        });
    }

    /// The work counters since the last call, which resets them.
    #[requires(true)]
    #[ensures(true)]
    fn take_work_counts() -> (usize, usize, usize) {
        (
            failure::SOURCE_LOOKUPS.replace(0),
            failure::HEADWORD_COPIES.replace(0),
            failure::WITNESS_BUILDS.replace(0),
        )
    }

    /// Many refused spellings in one group cost a constant amount of
    /// diagnostic work each: at most one source lookup for each piece of a
    /// plan in each pass, one witness for the group, and one headword copy
    /// for a source group. The counters sit where the work happens: a
    /// source lookup inside the ordinary and the borrowing source searches,
    /// a headword copy inside the witness of a source group, and a witness
    /// build inside the log. The role of a refusal is read from the plan,
    /// so a refusal copies no roles. Before, the postcondition of each
    /// source check ran the same search again, and every source refusal
    /// copied its headword.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn many_refusals_in_one_group_add_constant_work_each() {
        use jbotci_dictionary::{DictionaryEntry, Rafsi, RafsiClaimKind};

        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let fixed = |text: &str| JvozbaInput::FixedRafsi(text.to_owned());
        let only_group = |error: JvozbaError| {
            let JvozbaError::Rejected { failure, .. } = &error else {
                panic!("{error:?}");
            };
            let data!(JvozbaFailure::Exhausted { summary }) = failure.as_data() else {
                panic!("{error:?}");
            };
            let [group] = summary.groups() else {
                panic!("{error:?}");
            };
            group.clone()
        };
        // A joint fails in every spelling, so no plan is recognized. The
        // group keeps one witness.
        take_work_counts();
        kept_joints::take_diagnosis_passes();
        for (copies, refused) in [(2, 8), (4, 32), (6, 128)] {
            let mut inputs = vec![fixed("kla"), word("onji")];
            inputs.extend(std::iter::repeat_n(word("klama"), copies));
            let group = only_group(
                build_best_jvozba_detailed(
                    JvozbaMode::Lujvo,
                    jbotci_dictionary_data::english(),
                    &inputs,
                    &token,
                )
                .unwrap_err(),
            );
            assert_eq!(group.count, refused, "{copies}");
            // The candidates of `onji` make 2 lookups. Then one diagnosis
            // pass checks each of the `copies + 1` dictionary pieces of each
            // plan once. The search looks up nothing.
            assert_eq!(
                take_work_counts(),
                (2 + (copies + 1) * refused, 0, 1),
                "{copies}"
            );
            assert_eq!(kept_joints::take_diagnosis_passes(), 1, "{copies}");
        }
        // The first piece of every recognized plan names no single word,
        // so each source check makes one lookup and stops. The headword is
        // copied once, for the witness.
        let english = jbotci_dictionary_data::english();
        let listed = [Rafsi {
            form: "ierx",
            standing: RafsiClaimKind::Experimental,
        }];
        let bahe = DictionaryEntry {
            rafsi: &listed,
            ..*english
                .lookup_word(&LookupKey::from_stored("ba'e"))
                .unwrap()
        };
        let ierxi = *english
            .lookup_word(&LookupKey::from_stored("ierxi"))
            .unwrap();
        let ierxa = DictionaryEntry {
            word: "ierxa",
            rafsi: &[],
            ..ierxi
        };
        let klama = *english
            .lookup_word(&LookupKey::from_stored("klama"))
            .unwrap();
        with_source_dictionary(&[bahe, ierxi, ierxa, klama], |dictionary| {
            let mut counts = Vec::new();
            for copies in 0..4 {
                let mut inputs = vec![word("ba'e")];
                inputs.extend(std::iter::repeat_n(word("klama"), copies));
                inputs.push(fixed("kla"));
                let group = only_group(
                    build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, &token)
                        .unwrap_err(),
                );
                assert_eq!(
                    group.rule,
                    FailedRule::Source {
                        rule: SourceRule::Borrowing {
                            kind: SourceMismatchKind::Ambiguous,
                        },
                    }
                );
                // One lookup in the search and one in the diagnosis pass
                // for each plan. Both stop at the first piece.
                assert_eq!(take_work_counts(), (2 * group.count, 1, 1), "{copies}");
                assert_eq!(kept_joints::take_diagnosis_passes(), 1, "{copies}");
                counts.push(group.count);
            }
            // The control: the group grows, so the counts above are not
            // constant by accident.
            assert!(
                counts.windows(2).all(|pair| pair[0] < pair[1]),
                "{counts:?}"
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_listed_rafsi_must_still_name_its_source_after_parsing() {
        use jbotci_dictionary::{DictionaryEntry, Rafsi, RafsiClaimKind};

        let english = jbotci_dictionary_data::english();
        let listed = [Rafsi {
            form: "ierx",
            standing: RafsiClaimKind::Experimental,
        }];
        let bahe = DictionaryEntry {
            rafsi: &listed,
            ..*english
                .lookup_word(&LookupKey::from_stored("ba'e"))
                .unwrap()
        };
        let ierxi = *english
            .lookup_word(&LookupKey::from_stored("ierxi"))
            .unwrap();
        let ierxa = DictionaryEntry {
            word: "ierxa",
            rafsi: &[],
            ..ierxi
        };
        let klama = *english
            .lookup_word(&LookupKey::from_stored("klama"))
            .unwrap();
        let token = CancellationToken::never();
        with_source_dictionary(&[bahe, ierxi, ierxa, klama], |dictionary| {
            let final_piece = JvozbaInput::FixedRafsi("kla".to_owned());
            // `ierxykla` passes its joints, but `ierx` is the stem of
            // both `ierxi` and `ierxa`, so it names no single word.
            let error = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[JvozbaInput::Word("ba'e".to_owned()), final_piece.clone()],
                &token,
            )
            .unwrap_err();
            let JvozbaError::Rejected { failure, .. } = &error else {
                panic!("{error:?}");
            };
            let data!(JvozbaFailure::Exhausted { summary }) = failure.as_data() else {
                panic!("{error:?}");
            };
            let [group] = summary.groups() else {
                panic!("{error:?}");
            };
            assert_eq!(
                (group.rule, group.count),
                (
                    FailedRule::Source {
                        rule: SourceRule::Borrowing {
                            kind: SourceMismatchKind::Ambiguous,
                        },
                    },
                    1
                )
            );
            assert_eq!(
                error.to_string(),
                "Input 1 (`ba'e`) uses the borrowing form `ierx`, which names more than one fu'ivla, so it does not identify `ba'e` in `ierxykla`.",
            );
            let literal = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[JvozbaInput::FixedRafsi("ierx".to_owned()), final_piece],
                &token,
            )
            .unwrap();
            assert_eq!(literal.word, "ierxykla");
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_shared_universal_rafsi_names_every_word_that_shares_it() {
        use jbotci_dictionary::{DictionaryEntry, Score};

        // `klam` is a universal form of both words. Its sources include the
        // lower-ranked `klami`, so `klamybajra` is a valid build from it.
        let english = jbotci_dictionary_data::english();
        let klama = DictionaryEntry {
            rafsi: &[],
            score: Score(2.0),
            ..*english
                .lookup_word(&LookupKey::from_stored("klama"))
                .unwrap()
        };
        let klami = DictionaryEntry {
            word: "klami",
            score: Score(1.0),
            ..klama
        };
        let token = CancellationToken::never();
        with_source_dictionary(&[klami, klama], |dictionary| {
            for word in ["klami", "klama"] {
                let result = build_best_jvozba_detailed(
                    JvozbaMode::Lujvo,
                    dictionary,
                    &[
                        JvozbaInput::Word(word.to_owned()),
                        JvozbaInput::FixedRafsi("bajra".to_owned()),
                    ],
                    &token,
                )
                .unwrap();
                assert_eq!(result.word, "klamybajra", "{word}");
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_lower_ranked_gismu_builds_through_a_shared_four_letter_form() {
        // `lenga` and `lengu` share `leng`, and `lenga` ranks higher. Main
        // built `lengykla` from `lengu`, and so does this rule.
        let result = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::Word("lengu".to_owned()),
                JvozbaInput::Word("klama".to_owned()),
            ],
            &CancellationToken::never(),
        )
        .unwrap();
        assert_eq!(result.word, "lengykla");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fuivla_rafsi_parts_follow_cll_4_16() {
        // Each row is a lujvo, its first part, and the fu'ivla that part comes
        // from in the shipped dictionary. The full form is the fu'ivla before
        // `'y`. The short form drops one final vowel, and an apostrophe right
        // before it. A diphthong-final fu'ivla has no short form, so `adz`
        // and `adza` are not stems of `adzau`.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        for (lujvo, part, sources) in [
            ("spageti'ykukte", "spageti", &["spageti"][..]),
            // The full form names `enri` alone. `enrio` would shorten to
            // `enri`, which is that full form, so it has no short form.
            ("enri'ykukte", "enri", &["enri"][..]),
            ("enrykukte", "enr", &["enri"][..]),
            ("actce'ybau", "actce", &["actce'o"][..]),
            ("adzau'ybau", "adzau", &["adzau"][..]),
            ("adza'ybau", "adza", &[][..]),
            ("adzybau", "adz", &[][..]),
        ] {
            let decomposition = decompose_lujvo_like(dictionary, lujvo, &token)
                .unwrap()
                .unwrap_or_else(|| panic!("{lujvo} decomposes"));
            let first = &decomposition.segments[0];
            assert_eq!(
                canonicalize_text(first.segment.phonemes().as_str()),
                part,
                "{lujvo}"
            );
            assert_eq!(
                first.kind,
                DictionaryLujvoSegmentKind::FuivlaRafsi,
                "{lujvo}"
            );
            assert_eq!(
                first
                    .sources
                    .iter()
                    .map(|source| source.word)
                    .collect::<Vec<_>>(),
                sources,
                "{lujvo}"
            );
        }
        for (first, second, expected) in [
            ("spageti", "kukte", "spageti'ykukte"),
            ("enri", "kukte", "enrykukte"),
            ("actce'o", "bangu", "actce'ybau"),
            ("adzau", "bangu", "adzau'ybau"),
        ] {
            let result = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[
                    JvozbaInput::Word(first.to_owned()),
                    JvozbaInput::Word(second.to_owned()),
                ],
                &token,
            )
            .unwrap_or_else(|error| panic!("{first} {second}: {error}"));
            assert_eq!(result.word, expected, "{first} {second}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decomposed_word_matches_decomposed_text() {
        // Vlacku parses its query once and hands the parsed word and its
        // cache over instead of parsing the same text again, so the word
        // path must answer what the text path answers for every spelling
        // below, including stressed and decorated spellings that take the
        // normalized single-word fallback.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let options = jbotci_morphology::MorphologyOptions::default();
        let long = format!("{}klama", "ku'arky".repeat(20));
        let queries = [
            "lojbangirzu",
            "baldakyxa'i",
            "ci'artai",
            "datsi'o",
            "mumymast",
            "lojban",
            "klama",
            "velski'y'esku",
            "kláma",
            "lójban",
            "MUMYMAST",
            ".mumymast.",
            "LOJBAN",
            "facyborselkaizilkanpyborselkaimau'yraunzu",
            long.as_str(),
        ];
        for query in queries {
            let (lexed, regions) =
                jbotci_morphology::lex_single_word_shape_with_cache(query, &options);
            let word = lexed
                .expect("clear cancellation")
                .unwrap_or_else(|| panic!("{query} parses as one word"));
            let span = word.span();
            let cache =
                jbotci_morphology::warm_cache_for_span(&regions, span.byte_start, span.byte_end);
            assert_eq!(
                decompose_lujvo_word(dictionary, &word, query, cache, &token),
                decompose_lujvo_like(dictionary, query, &token),
                "{query}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_string_of_ordinary_rafsi_before_y_is_not_a_fuivla_rafsi() {
        // These parts are ordinary rafsi strings or known lujvo, as on main
        // (#1139 review). They keep their ordinary sources.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        for (lujvo, part, sources) in [
            ("velski'y'esku", "velski", &["velski"][..]),
            ("jbobau'ybra", "jbobau", &["jbobau"][..]),
            ("jbokla'ybangu", "jbokla", &[][..]),
        ] {
            let decomposition = decompose_lujvo_like(dictionary, lujvo, &token)
                .unwrap()
                .unwrap_or_else(|| panic!("{lujvo} decomposes"));
            let first = &decomposition.segments[0];
            assert_eq!(
                canonicalize_text(first.segment.phonemes().as_str()),
                part,
                "{lujvo}"
            );
            assert_eq!(first.kind, DictionaryLujvoSegmentKind::Rafsi, "{lujvo}");
            assert_eq!(
                first
                    .sources
                    .iter()
                    .map(|source| source.word)
                    .collect::<Vec<_>>(),
                sources,
                "{lujvo}"
            );
        }
        let shipped = decompose_lujvo_like(
            dictionary,
            "facyborselkaizilkanpyborselkaimau'yraunzu",
            &token,
        )
        .unwrap()
        .unwrap();
        assert!(
            shipped
                .segments
                .iter()
                .all(|segment| segment.kind != DictionaryLujvoSegmentKind::FuivlaRafsi),
            "{shipped:?}"
        );
        // `bancu'e` is a string of ordinary rafsi, so `bancu'e'a` keeps its
        // full form, and a literal `jbobau` stays refused before `bratu`.
        let build = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, &token)
                .map(|result| result.word.clone())
        };
        assert_eq!(
            build(&[
                JvozbaInput::Word("bancu'e'a".to_owned()),
                JvozbaInput::Word("bangu".to_owned()),
            ])
            .as_deref(),
            Ok("bancu'e'a'ybau")
        );
        assert!(
            build(&[
                JvozbaInput::FixedRafsi("jbobau".to_owned()),
                JvozbaInput::Word("bratu".to_owned()),
            ])
            .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_full_form_names_its_fuivla_alone() {
        // Owner rules for round 8: F + `'y` names F alone, a short form that
        // equals a full form does not exist, and a short form that adds the
        // experimental CgV warning is refused.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        for (lujvo, sources) in [
            ("esku'ykukte", &["esku"][..]),
            ("enri'ykukte", &["enri"][..]),
            ("bolviia'ybau", &["bolviia"][..]),
        ] {
            let decomposition = decompose_lujvo_like(dictionary, lujvo, &token)
                .unwrap()
                .unwrap();
            assert_eq!(
                decomposition.segments[0]
                    .sources
                    .iter()
                    .map(|source| source.word)
                    .collect::<Vec<_>>(),
                sources,
                "{lujvo}"
            );
        }
        // Two short forms that collide still list both, and neither is used.
        let esky = decompose_lujvo_like(dictionary, "eskykukte", &token)
            .unwrap()
            .unwrap();
        let mut esky_sources = esky.segments[0]
            .sources
            .iter()
            .map(|source| source.word)
            .collect::<Vec<_>>();
        esky_sources.sort_unstable();
        assert_eq!(esky_sources, ["eska", "esku"]);
        for (first, second, expected) in [
            ("esku", "kukte", "esku'ykukte"),
            ("eskua", "kukte", "eskua'ykukte"),
            ("eska", "kukte", "eska'ykukte"),
            ("enri", "kukte", "enrykukte"),
            ("enrio", "kukte", "enrio'ykukte"),
            ("bolviia", "bangu", "bolviia'ybau"),
            // `abniena` has the warning itself, so its short form adds
            // nothing and stays.
            ("abniena", "kukte", "abnienykukte"),
            ("burjuia", "bangu", "burjuia'ybau"),
            ("cpikiui", "bangu", "cpikiui'ybau"),
            ("bantuuo", "bangu", "bantuuo'ybau"),
        ] {
            let result = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[
                    JvozbaInput::Word(first.to_owned()),
                    JvozbaInput::Word(second.to_owned()),
                ],
                &token,
            )
            .unwrap_or_else(|error| panic!("{first} {second}: {error}"));
            assert_eq!(result.word, expected, "{first} {second}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_glide_before_the_final_vowel_keeps_the_short_form() {
        // The morphology reads `barbekeiu` as `barbekéĭu`: the final nucleus is
        // `u`, after the glide `ĭ`, so the short form is `barbekei'y`.
        // `adzau` ends in the diphthong `aŭ` and has none.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let decomposition = decompose_lujvo_like(dictionary, "barbekei'ybau", &token)
            .unwrap()
            .unwrap();
        assert_eq!(
            decomposition.segments[0]
                .sources
                .iter()
                .map(|source| source.word)
                .collect::<Vec<_>>(),
            ["barbekeiu"]
        );
        for (first, expected) in [("barbekeiu", "barbekei'ybau"), ("adzau", "adzau'ybau")] {
            let result = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[
                    JvozbaInput::Word(first.to_owned()),
                    JvozbaInput::Word("bangu".to_owned()),
                ],
                &token,
            )
            .unwrap();
            assert_eq!(result.word, expected, "{first}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_vowel_nucleus_after_y_takes_an_apostrophe() {
        // One rule follows the left part's hyphen: before a vowel nucleus the
        // `y` takes an apostrophe. A glide is not a nucleus, so `iismu` takes
        // none. This covers full forms, short forms, consonant stems and
        // fixed rafsi.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        for (first, second, expected) in [
            ("spageti", "enri", "spageti'y'enri"),
            ("adzau", "enri", "adzau'y'enri"),
            ("actce'o", "enri", "actce'y'enri"),
            ("ierxi", "enri", "ierxy'enri"),
            ("spageti", "iismu", "spageti'yiismu"),
            ("actce'o", "iismu", "actce'yiismu"),
            ("ierxi", "iismu", "ierxyiismu"),
        ] {
            let result = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[
                    JvozbaInput::Word(first.to_owned()),
                    JvozbaInput::Word(second.to_owned()),
                ],
                &token,
            )
            .unwrap_or_else(|error| panic!("{first} {second}: {error}"));
            assert_eq!(result.word, expected, "{first} {second}");
        }
        let fixed = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[
                JvozbaInput::FixedRafsi("actce".to_owned()),
                JvozbaInput::Word("enri".to_owned()),
            ],
            &token,
        )
        .unwrap();
        assert_eq!(fixed.word, "actce'y'enri");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_full_form_shadows_an_equal_short_form() {
        use jbotci_dictionary::DictionaryEntry;

        // `actce` is the full form of a fu'ivla `actce`, and `actce'o` would
        // shorten to it. The full form names `actce` alone, so `actce'o` has
        // no short form (owner rules for round 8). Decomposition lists only
        // `actce`. `actce` builds with its own shorter form `actc`, and
        // `actce'o` keeps its full form.
        let english = jbotci_dictionary_data::english();
        let actceho = *english
            .lookup_word(&LookupKey::from_stored("actce'o"))
            .unwrap();
        let actce = DictionaryEntry {
            word: "actce",
            ..actceho
        };
        let bangu = *english
            .lookup_word(&LookupKey::from_stored("bangu"))
            .unwrap();
        let token = CancellationToken::never();
        with_source_dictionary(&[actceho, actce, bangu], |dictionary| {
            let decomposition = decompose_lujvo_like(dictionary, "actce'ybau", &token)
                .unwrap()
                .unwrap();
            assert_eq!(
                decomposition.segments[0]
                    .sources
                    .iter()
                    .map(|source| source.word)
                    .collect::<Vec<_>>(),
                ["actce"]
            );
            for (index, word, expected) in
                [(0, "actce'o", "actce'o'ybau"), (1, "actce", "actcybau")]
            {
                let result = build_best_jvozba_detailed(
                    JvozbaMode::Lujvo,
                    dictionary,
                    &[
                        JvozbaInput::DictionaryWord {
                            entry_index: EntryIndex(index),
                            word: word.to_owned(),
                        },
                        JvozbaInput::Word("bangu".to_owned()),
                    ],
                    &token,
                )
                .unwrap_or_else(|error| panic!("{word}: {error}"));
                assert_eq!(result.word, expected, "{word}");
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn entries_that_share_a_lookup_key_are_one_fuivla() {
        use jbotci_dictionary::DictionaryEntry;

        // `onji` and `.onji` are two entries for one word. Their shared stem
        // `onj` names that word, so it is not ambiguous, and either entry can
        // enter a build. The word input and both entry indexes give the same
        // result.
        let english = jbotci_dictionary_data::english();
        let onji = *english
            .lookup_word(&LookupKey::from_stored("onji"))
            .unwrap();
        let dotted = DictionaryEntry {
            word: ".onji",
            ..onji
        };
        let klama = *english
            .lookup_word(&LookupKey::from_stored("klama"))
            .unwrap();
        let token = CancellationToken::never();
        with_source_dictionary(&[onji, dotted, klama], |dictionary| {
            let decomposition = decompose_lujvo_like(dictionary, "onjykla", &token)
                .unwrap()
                .unwrap();
            assert_eq!(decomposition.segments[0].sources.len(), 2);
            let build = |first: JvozbaInput| {
                build_best_jvozba_detailed(
                    JvozbaMode::Lujvo,
                    dictionary,
                    &[first, JvozbaInput::Word("klama".to_owned())],
                    &token,
                )
                .map(|result| result.word.clone())
            };
            let from_word = build(JvozbaInput::Word("onji".to_owned()));
            assert_eq!(from_word.as_deref(), Ok("onjykla"));
            // The compound itself expands to `onji` and `klama` again.
            let expanded = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[JvozbaInput::Word("onjykla".to_owned())],
                &token,
            )
            .map(|result| result.word.clone());
            assert_eq!(expanded, from_word);
            for (index, word) in [(0, "onji"), (1, ".onji")] {
                assert_eq!(
                    build(JvozbaInput::DictionaryWord {
                        entry_index: EntryIndex(index),
                        word: word.to_owned(),
                    }),
                    from_word,
                    "{word}"
                );
            }
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_literal_fuivla_stem_takes_its_hyphen_by_rule() {
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        for (stem, expected) in [("tci'il", "tci'ilykla"), ("ierx", "ierxykla")] {
            let result = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[
                    JvozbaInput::FixedRafsi(stem.to_owned()),
                    JvozbaInput::Word("klama".to_owned()),
                ],
                &token,
            )
            .unwrap_or_else(|error| panic!("{stem}: {error}"));
            assert_eq!(result.word, expected);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn builds_simple_lujvo_from_dictionary_words() {
        let result = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::Word("lojbo".to_owned()),
                JvozbaInput::Word("bangu".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("jvozba result");
        assert_eq!(result.word, "jbobau");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cmevla_mode_allows_consonant_final_output() {
        let result = build_best_jvozba_detailed(
            JvozbaMode::Cmevla,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::Word("lojbo".to_owned()),
                JvozbaInput::FixedRafsi("bau".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("jvozba result");
        assert!(result.word.ends_with('s'));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_mode_rejects_candidates_rejected_by_morphology() {
        let error = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::FixedRafsi("kerl".to_owned()),
                JvozbaInput::FixedRafsi("u'u".to_owned()),
                JvozbaInput::Word("kerlo".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect_err("candidate must be rejected by full morphology validation");

        // The pinned `u'u` has only a final role, so the middle row has no
        // role and the search builds no spelling.
        let JvozbaError::Rejected {
            mode: JvozbaMode::Lujvo,
            failure,
        } = &error
        else {
            panic!("{error:?}");
        };
        let data!(JvozbaFailure::NoRoleAtPosition {
            input,
            final_position: false,
            offered,
        }) = failure.as_data()
        else {
            panic!("{error:?}");
        };
        assert_eq!((input.ordinal, input.text.as_str()), (2, "u'u"));
        assert_eq!(offered.len(), 1);
        assert_eq!(offered[0].form, "u'u");
        assert_eq!(
            error.to_string(),
            "Input 2 (`u'u`) offers no nonfinal rafsi. Its form `u'u` has only a final role."
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_mode_accepts_final_vowel_initial_word_core() {
        let result = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::Word("fulta".to_owned()),
                JvozbaInput::Word("ismu".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("jvozba result");

        assert_eq!(result.word, "fuly'ismu");
        assert_segment_texts(&result, &["ful", "y'", "ismu"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_mode_accepts_final_vowel_initial_fuhivla_core() {
        let result = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::FixedRafsi("akt".to_owned()),
                JvozbaInput::Word("iismu".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("jvozba result");

        assert_eq!(result.word, "aktyiismu");
        assert_segment_texts(&result, &["akt", "y", "iismu"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_mode_accepts_dictionary_rafsi_before_vowel_initial_fuhivla_core() {
        let result = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::Word("gismu".to_owned()),
                JvozbaInput::Word("iismu".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("jvozba result");

        assert_eq!(result.word, "gimyiismu");
        assert_segment_texts(&result, &["gim", "y", "iismu"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_mode_accepts_compound_before_vowel_initial_fuhivla_core() {
        let result = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::Word("mutce".to_owned()),
                JvozbaInput::Word("nelci".to_owned()),
                JvozbaInput::Word("iismu".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("jvozba result");

        assert_eq!(result.word, "tcenelyiismu");
        assert_segment_texts(&result, &["tce", "nel", "y", "iismu"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_mode_accepts_nonfinal_fuhivla_self_core() {
        let result = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::Word("jenjigu".to_owned()),
                JvozbaInput::Word("dirce".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("jvozba result");

        assert_eq!(result.word, "jenjigu'ydi'e");
        assert_segment_texts(&result, &["jenjigu", "'y", "di'e"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_mode_expands_dictionary_lujvo_with_fuhivla_self_core_source() {
        let result = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[JvozbaInput::Word("jenjigu'ydi'e".to_owned())],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("expanded lujvo should provide at least two source inputs");

        assert_eq!(result.word, "jenjigu'ydi'e");
        assert_segment_texts(&result, &["jenjigu", "'y", "di'e"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_lujvo_part_with_no_source_is_an_error_that_names_it() {
        // #1149: a lujvo input expands into the source word of each rafsi. A
        // rafsi with no source used to vanish, so `bolvii'ybau klama` built
        // `baukla`. Now the build stops and names the rafsi.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let build = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, &token)
        };
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        for (lujvo, part, other) in [
            // A fu'ivla rafsi: `bolviia` has no short form, because
            // `bolvii'y` adds the experimental CgV warning.
            ("bolvii'ybau", "bolvii", "klama"),
            // An ordinary rafsi: `lef` is nobody's rafsi.
            ("lefkla", "lef", "bajra"),
        ] {
            let expected = JvozbaError::LujvoPartWithoutSource {
                word: lujvo.to_owned(),
                part: part.to_owned(),
            };
            for inputs in [
                vec![word(lujvo), word(other)],
                vec![word(other), word(lujvo)],
            ] {
                assert_eq!(build(&inputs).unwrap_err(), expected, "{inputs:?}");
            }
        }
        assert_eq!(
            build(&[word("bolvii'ybau"), word("klama")])
                .unwrap_err()
                .to_string(),
            "The rafsi `bolvii` in `bolvii'ybau` names no dictionary word."
        );
        // A dictionary lujvo with a short unsourced part reports it too,
        // whether the input names the word or the exact entry, as the
        // jvozba pane does. `golfyjvi` is not such a word under #1161: its
        // first part `golf` is a long rafsi before its `y` hyphen, so it
        // is pinned and the word builds (see the #1161 tests below).
        let entry_index = dictionary
            .lookup_word_index(&LookupKey::from_stored("golfyjvi"))
            .expect("golfyjvi entry");
        for input in [
            word("golfyjvi"),
            JvozbaInput::DictionaryWord {
                entry_index,
                word: "golfyjvi".to_owned(),
            },
        ] {
            assert_eq!(
                build(&[input, word("klama")])
                    .expect("golf is a pinned long rafsi")
                    .word,
                "golfyjvikla"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_final_part_of_a_lujvo_input_is_its_own_source() {
        // #1161 rule 1: the final part of a lujvo-form input needs no
        // dictionary entry. `iismu` and `lefmo` name no dictionary word,
        // but each is a valid word that can end a lujvo, so each is a
        // rafsi whose source is itself.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let build = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, &token)
                .expect("the final part is its own source")
                .word
                .clone()
        };
        // Every row of the issue table that this rule changes, in both
        // orders where the part stays final.
        assert_eq!(build(&[word("bajra"), word("aktyiismu")]), "bajy'aktyiismu");
        assert_eq!(build(&[word("bajra"), word("klalefmo")]), "bajyklalefmo");
        // The same final part in a non-final position takes its long form.
        assert_eq!(
            build(&[word("bajra"), word("klalefmo"), word("klama")]),
            "bajyklalefmykla"
        );
        assert_eq!(build(&[word("klalefmo"), word("klama")]), "klalefmykla");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_input_lujvo_keeps_its_rafsi() {
        // #1161 rule 3: an input lujvo keeps its rafsi. The final
        // full-gismu part stays pinned in its long form when it moves to
        // a non-final position (`bangu` -> `bangy`, not `bau`), and stays
        // the full word when it stays final, not the scored short rafsi.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let build = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, &token)
                .expect("the input lujvo keeps its rafsi")
                .word
                .clone()
        };
        assert_eq!(build(&[word("lojbangu"), word("klama")]), "lojbangykla");
        assert_eq!(build(&[word("klama"), word("lojbangu")]), "klalojbangu");
        assert_eq!(build(&[word("lojbangu")]), "lojbangu");
        // A short final rafsi is kept as it is in both positions.
        assert_eq!(build(&[word("klama"), word("jbobau")]), "klajbobau");
        assert_eq!(build(&[word("jbobau"), word("klama")]), "jbobaukla");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_input_lujvo_keeps_its_joints_too() {
        // The kept parts of an input lujvo keep their own joints: the
        // kept sequence is copied as the input wrote it, with its
        // hyphens (`y`, `r`, `n`, and the apostrophe forms), and the
        // builder chooses hyphens only between different inputs. Without
        // the written `y`, `dutyku'arkykla` is the word that morphology
        // builds, and it reads as one fu'ivla rafsi plus `kla`, not as
        // the input's parts.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let build = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, &token)
                .expect("the input lujvo keeps its joints")
                .word
                .clone()
        };
        for (lujvo, first, last) in [
            ("dutyku'arka", "dutyku'arkykla", "kladutyku'arka"),
            ("gosymantodi", "gosymantodi'ykla", "klagosymantodi"),
            ("kutysetmima", "kutysetmima'ykla", "klakutysetmima"),
            (
                "prejumydu'a'y'utka",
                "prejumydu'a'y'utkykla",
                "klaprejumydu'a'y'utka",
            ),
            (
                "selprejumydu'a'y'utka",
                "selprejumydu'a'y'utkykla",
                "klaselprejumydu'a'y'utka",
            ),
            ("xunysinjabu", "xunysinjabu'ykla", "klaxunysinjabu"),
            ("zasyku'arka", "zasyku'arkykla", "klazasyku'arka"),
            ("velski'y'esku", "velski'y'esku'ykla", "klamyvelski'y'esku"),
        ] {
            assert_eq!(build(&[word(lujvo), word("klama")]), first, "{lujvo} first");
            assert_eq!(build(&[word("klama"), word(lujvo)]), last, "{lujvo} last");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_long_rafsi_before_y_is_pinned_without_a_dictionary_entry() {
        // #1161 rule 2: a long gismu rafsi ending in `y` is a pinned
        // rafsi. `golf` in the dictionary lujvo `golfyjvi` and `lefm` in
        // `lefmybajra` name no dictionary word, but the 4-letter form is
        // valid whatever the gismu is.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let build = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, &token)
                .expect("the long rafsi is pinned")
                .word
                .clone()
        };
        assert_eq!(build(&[word("golfyjvi"), word("klama")]), "golfyjvikla");
        assert_eq!(build(&[word("lefmybajra"), word("klama")]), "lefmybajrykla");
        // A short rafsi before `y` is not predictable, so it still names
        // no word: `lef` in `lefykla` is an error, not a pinned rafsi.
        assert_eq!(
            build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[word("lefykla"), word("bajra")],
                &token,
            ),
            Err(JvozbaError::LujvoPartWithoutSource {
                word: "lefykla".to_owned(),
                part: "lef".to_owned(),
            })
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_unlisted_gismu_form_input_works_in_any_position() {
        // #1161 rule 4: an unlisted gismu-form input works through its
        // long rafsi in a non-final position and as itself finally.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let build = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, &token)
                .expect("the unlisted word has a predictable form")
                .word
                .clone()
        };
        assert_eq!(build(&[word("lefmo"), word("bajra")]), "lefmybajra");
        assert_eq!(build(&[word("bajra"), word("lefmo")]), "bajlefmo");
        assert_eq!(
            build(&[word("lefmo"), word("bajra"), word("klama")]),
            "lefmybajykla"
        );
        // An unlisted fu'ivla stands as itself in the final position.
        assert_eq!(build(&[word("kukte"), word("tciile")]), "kukytciile");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_unlisted_fuhivla_is_accepted_only_as_the_final_part() {
        // An unlisted fu'ivla has no dictionary entry, so for fu'ivla
        // the dictionary is needed outside the final position: the word
        // is accepted only as the final part, as itself. Everywhere
        // else it is refused with the error that names it (gismu are
        // different, because a gismu has one long rafsi form). A rafsi
        // pinned with --rafsi whose form is an unknown fu'ivla is
        // refused too, because it cannot round-trip reliably without a
        // dictionary entry.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let rafsi = |text: &str| JvozbaInput::FixedRafsi(text.to_owned());
        let build = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, &token)
        };
        let built = |inputs: &[JvozbaInput]| {
            build(inputs)
                .expect("the unlisted fu'ivla is the final part")
                .word
                .clone()
        };
        // The final position stays, plain and inside an input lujvo.
        assert_eq!(built(&[word("bajra"), word("aktyiismu")]), "bajy'aktyiismu");
        assert_eq!(built(&[word("klama"), word("iismu")]), "klamyiismu");
        assert_eq!(built(&[word("kukte"), word("tciile")]), "kukytciile");
        // Plain and final-part pieces in a non-final position name the
        // word. `actce` and `barbekei` are also dictionary stems (of
        // `actce'o` and `barbekeiu`), and they get the same named error,
        // not the generic build failure.
        for (inputs, offending) in [
            (vec![word("iismu"), word("klama")], "iismu"),
            (vec![word("aktyiismu"), word("klama")], "iismu"),
            (vec![word("tciile"), word("kukte")], "tciile"),
            (vec![word("actce"), word("klama")], "actce"),
            (vec![word("barbekei"), word("klama")], "barbekei"),
            (vec![word("bajybarbekei"), word("klama")], "barbekei"),
            (vec![word("aktytci'ilo"), word("klama")], "tci'ilo"),
            (vec![word("akty'esko"), word("klama")], "esko"),
        ] {
            assert_eq!(
                build(&inputs),
                Err(JvozbaError::NoDictionaryEntry {
                    offending: offending.to_owned(),
                }),
                "{inputs:?}"
            );
        }
        // An unsourced fu'ivla part inside an input lujvo names the
        // part as a rafsi with no dictionary word, in any position.
        for (lujvo, part) in [
            ("iismu'ykla", "iismu"),
            ("tciile'ykukte", "tciile"),
            ("gamseti'yra'a", "gamseti"),
        ] {
            for inputs in [
                vec![word(lujvo), word("bajra")],
                vec![word("bajra"), word(lujvo)],
            ] {
                assert_eq!(
                    build(&inputs),
                    Err(JvozbaError::LujvoPartWithoutSource {
                        word: lujvo.to_owned(),
                        part: part.to_owned(),
                    }),
                    "{inputs:?}"
                );
            }
        }
        // A pinned rafsi whose form is an unknown fu'ivla is refused
        // the same way: without a dictionary entry it cannot round-trip
        // reliably. A pinned form that names a dictionary fu'ivla
        // (`actce`, the stem of `actce'o`) still works; the apostrophe
        // test in this module builds `actce'y'enri` from it.
        for (inputs, offending) in [
            (vec![rafsi("iismu"), word("klama")], "iismu"),
            (vec![rafsi("tciile"), word("kukte")], "tciile"),
        ] {
            assert_eq!(
                build(&inputs),
                Err(JvozbaError::NoDictionaryEntry {
                    offending: offending.to_owned(),
                }),
                "{inputs:?}"
            );
        }
        // Unknown fu'ivla stems are refused too, in both modes: `iism`,
        // `adz` and `bolvii` are fu'ivla rafsi forms that name no
        // dictionary fu'ivla. A pinned form that names one (`tci'il`)
        // and ordinary rafsi (`lefm`, `lef`) still build.
        for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
            for (inputs, offending) in [
                (vec![rafsi("iism"), word("klama")], "iism"),
                (vec![rafsi("adz"), word("bangu")], "adz"),
                (vec![rafsi("bolvii"), word("bangu")], "bolvii"),
            ] {
                assert_eq!(
                    build_best_jvozba_detailed(mode, dictionary, &inputs, &token),
                    Err(JvozbaError::NoDictionaryEntry {
                        offending: offending.to_owned(),
                    }),
                    "{mode:?} {inputs:?}"
                );
            }
        }
        assert_eq!(built(&[rafsi("tci'il"), word("klama")]), "tci'ilykla");
        assert_eq!(built(&[rafsi("lefm"), word("bajra")]), "lefmybajra");
        assert_eq!(built(&[rafsi("lef"), word("bajra")]), "lefybajra");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tosmabru_sees_the_apostrophe_y_hyphen() {
        // The tosmabru test scans the leading CVC joints up to the first
        // y-hyphen, which is spelled `y'` before a vowel nucleus. With
        // the joint `res` + `y'` + `enri` kept, a leading `cak` still
        // takes its tosmabru `y`.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let rafsi = |text: &str| JvozbaInput::FixedRafsi(text.to_owned());
        let built = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, &token)
                .expect("the tosmabru hyphen is inserted")
                .word
                .clone()
        };
        assert_eq!(built(&[rafsi("cak"), word("resy'enri")]), "cakyresy'enri");
        assert_eq!(built(&[word("calku"), word("resy'enri")]), "cakyresy'enri");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cmevla_mode_follows_the_same_piece_rules() {
        // In cmevla mode every piece path follows the mode: an unlisted
        // gismu works through its long rafsi, a kept or self-sourced
        // final gismu takes its consonant-final long rafsi, and a
        // fu'ivla behaves the same plain or decomposed.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let built = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Cmevla, dictionary, inputs, &token)
                .expect("cmevla mode follows the same rules")
                .word
                .clone()
        };
        assert_eq!(built(&[word("lefmo"), word("bajra")]), "lefmybaj");
        assert_eq!(built(&[word("klama"), word("lojbangu")]), "klalojbang");
        assert_eq!(built(&[word("bajra"), word("klalefmo")]), "bajyklalefm");
        // A plain fu'ivla and the same fu'ivla inside an input lujvo
        // take the same form; the decomposed build only adds `cidjy`.
        assert_eq!(built(&[word("spageti"), word("kukte")]), "spageti'ykuk");
        assert_eq!(
            built(&[word("cidjyspageti"), word("kukte")]),
            "cidjyspageti'ykuk"
        );
        // An unlisted fu'ivla is refused non-finally in cmevla mode too,
        // with the same named error, and accepted as the final part.
        assert_eq!(
            build_best_jvozba_detailed(
                JvozbaMode::Cmevla,
                dictionary,
                &[word("tciile"), word("kukte")],
                &token,
            ),
            Err(JvozbaError::NoDictionaryEntry {
                offending: "tciile".to_owned(),
            })
        );
        assert!(built(&[word("kukte"), word("tciile")]).ends_with("tciiles"));
        // Scoring prefers a form that ends in a consonant on its own;
        // the added `s` is used only when no such valid form exists.
        assert_eq!(built(&[word("klama"), word("jbobau")]), "klajboban");
        // A vowel-final rafsi before a vowel-initial fu'ivla takes the
        // `y'` joint, in every piece path, because the built word must
        // be one cmevla as the segmenter decides: the hiatus spelling
        // is not a word at all, so it is never the winner.
        let rafsi = |text: &str| JvozbaInput::FixedRafsi(text.to_owned());
        assert_eq!(built(&[word("klama"), word("onji")]), "klamy'onjis");
        assert_eq!(built(&[word("klama"), word("actce")]), "klamy'actces");
        assert_eq!(
            built(&[word("klama"), word("aktyiismu")]),
            "klamy'aktyiismus"
        );
        // The pinned `u'u` has the shape of a cmavo, so the builder
        // offers it only with a final role. In the middle of the word it
        // has no role, so no spelling exists, in a name as in a lujvo.
        assert_eq!(
            build_best_jvozba_detailed(
                JvozbaMode::Cmevla,
                dictionary,
                &[rafsi("kerl"), rafsi("u'u"), word("kerlo")],
                &token,
            )
            .unwrap_err()
            .to_string(),
            "Input 2 (`u'u`) offers no nonfinal rafsi. Its form `u'u` has only a final role."
        );
        // With no valid cmevla candidate, the error names the name rule
        // that fails.
        let error = build_best_jvozba_detailed(
            JvozbaMode::Cmevla,
            dictionary,
            &[rafsi("kla"), word("onji")],
            &token,
        )
        .unwrap_err();
        assert!(matches!(
            error,
            JvozbaError::Rejected {
                mode: JvozbaMode::Cmevla,
                ..
            }
        ));
        assert_eq!(
            error.to_string(),
            "Input 1 (`kla`) fails the CCV body rule before `onji` in `klaonji`."
        );
        // A fixed rafsi with a word break is several words, and no form.
        for typed in ["kla.bai", "kla bai"] {
            assert_eq!(
                build_best_jvozba_detailed(
                    JvozbaMode::Cmevla,
                    dictionary,
                    &[rafsi(typed), word("gasnu")],
                    &token
                ),
                Err(JvozbaError::FixedRafsiNotOneWord {
                    offending: typed.to_owned()
                })
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_kept_final_rafsi_switches_only_at_a_joint_that_cannot_join() {
        // A kept vowel-final rafsi (`bau`, `gau`, `si'o`, `cku`) cannot
        // join a vowel-initial next input. At that one joint the build
        // switches to another rafsi of the same source word; every other
        // kept rafsi stays kept, and the source of every part is
        // unchanged.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let built = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, &token)
                .expect("the joint switches to another rafsi of the source")
                .word
                .clone()
        };
        assert_eq!(built(&[word("jbobau"), word("onji")]), "jbobany'onji");
        assert_eq!(
            built(&[word("bridi"), word("jbobau"), word("onji")]),
            "brijbobany'onji"
        );
        assert_eq!(built(&[word("bairgau"), word("onji")]), "bairgasny'onji");
        // `si'o` itself joins `cku` with its `r` hyphen, so it stays;
        // only the `cku` joint switches, to `cukt`. (Main re-chose
        // both, giving `sibycukty'onji`.)
        assert_eq!(built(&[word("si'ocku"), word("onji")]), "si'orcukty'onji");
        // A joint that can join keeps the kept form, and a kept rafsi
        // in the final position never switches.
        assert_eq!(built(&[word("klasi'o"), word("bajra")]), "klasi'obajra");
        assert_eq!(built(&[word("klama"), word("jbobau")]), "klajbobau");
        // A switch can also require a new hyphen at the joint before
        // it: `li'enrai` writes `n` before `rai`, and `li'entraj` does
        // not parse back into its parts, so the builder chooses `r`
        // for the switched `traj` (`li'ertrajy'onji`, as on main).
        assert_eq!(built(&[word("li'enrai"), word("onji")]), "li'ertrajy'onji");
        assert_eq!(built(&[word("rainrai"), word("onji")]), "rairtrajy'onji");
        assert_eq!(built(&[word("saunrai"), word("iismu")]), "saurtrajyiismu");
        assert_eq!(
            built(&[word("zanrainrai"), word("actce")]),
            "zanraitrajy'actce"
        );
        // The hyphen before a switched rafsi stays when the left piece
        // chooses it: a fu'ivla rafsi keeps its `y`/`'y`, and the switch
        // happens only at the final joint.
        assert_eq!(
            built(&[word("abniienybau"), word("onji")]),
            "abniienybany'onji"
        );
        assert_eq!(
            built(&[word("actce'ybau"), word("iismu")]),
            "actce'ybanyiismu"
        );
        // The switch happens at the one joint that has no spelling,
        // also with a kept CV'V rafsi before it: only `bau` switches
        // before `onji`, and only `rai` switches in the second build,
        // while `si'o` and `li'e` stay kept in both.
        assert_eq!(
            built(&[word("klasi'o"), word("jbobau"), word("onji")]),
            "klasi'ojbobany'onji"
        );
        assert_eq!(
            built(&[word("klasi'o"), word("li'enrai"), word("onji")]),
            "klasi'oli'etrajy'onji"
        );
        // A kept fu'ivla piece offers only its kept form: the stem
        // that bonding could choose instead is not a candidate, so
        // the input's own spelling survives in both modes.
        assert_eq!(
            built(&[word("olju'ytaifu'i"), word("klama")]),
            "olju'ytaifu'ikla"
        );
        let cmevla = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Cmevla, dictionary, inputs, &token)
                .expect("the name builds")
                .word
                .clone()
        };
        assert_eq!(
            cmevla(&[word("olju'ytaifu'i"), word("klama")]),
            "olju'ytaifu'iklam"
        );
        // In cmevla mode a non-final kept rafsi also offers only its
        // kept form (the source's forms belong to the last input
        // alone, for the consonant-final preference).
        assert_eq!(cmevla(&[word("klasi'o"), word("mlatu")]), "klasi'olat");
        assert_eq!(cmevla(&[word("klasi'o"), word("jbobau")]), "klasi'ojboban");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lefmybaj_with_a_dictionary_fuivla_builds_in_both_positions_and_modes() {
        // `lefmybaj` ends in the kept name rafsi `baj`, a short rafsi
        // directly before a fu'ivla: bonding writes the `y` hyphen
        // the BPFK joint rule requires there (`bajyba'alto`), because
        // `bajba'alto` reads as one fu'ivla. Every built word
        // decomposes back into the parts and sources that built it
        // and works again as an input; a cmevla that needs the added
        // `s` is the one exception, and its base is checked instead,
        // exactly as the sweep checks it.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        for (mode, inputs, expected) in [
            (
                JvozbaMode::Lujvo,
                vec![word("lefmybaj"), word("ba'alto")],
                "lefmybajyba'alto",
            ),
            (
                JvozbaMode::Lujvo,
                vec![word("ba'alto"), word("lefmybaj")],
                "ba'altylefmybajra",
            ),
            (
                JvozbaMode::Cmevla,
                vec![word("lefmybaj"), word("ba'alto")],
                "lefmybajyba'altos",
            ),
            (
                JvozbaMode::Cmevla,
                vec![word("ba'alto"), word("lefmybaj")],
                "ba'altylefmybaj",
            ),
        ] {
            let result = build_best_jvozba_detailed(mode, dictionary, &inputs, &token)
                .unwrap_or_else(|error| panic!("{inputs:?} in {mode:?} builds: {error}"));
            assert_eq!(result.word, expected, "{inputs:?} in {mode:?}");
            let added_s = mode == JvozbaMode::Cmevla
                && result
                    .segments
                    .last()
                    .is_some_and(|segment| segment.text == "s");
            // An added-`s` name is checked through its base: the base
            // is no cmevla and ends in a vowel, and it is the base
            // that must decompose and work again as an input.
            let check_word = if added_s {
                let base = result
                    .word
                    .strip_suffix('s')
                    .unwrap_or_else(|| panic!("{} is not an added-s name", result.word));
                assert!(
                    !ends_with_consonant(base),
                    "{} is not an added-s name: its base ends in a consonant",
                    result.word
                );
                assert!(
                    !is_cmevla_word(base, &token).expect("segmenting is not interrupted"),
                    "{} is not an added-s name: {base} is already a cmevla",
                    result.word
                );
                base.to_owned()
            } else {
                result.word.clone()
            };
            let decomposition = decompose_lujvo_like(dictionary, &check_word, &token)
                .expect("a built word decomposes without interruption")
                .unwrap_or_else(|| panic!("{check_word} does not decompose"));
            let pieces = decomposition_pieces(dictionary, &check_word, &decomposition, &token)
                .unwrap_or_else(|error| panic!("{check_word} has no pieces: {error}"));
            let mut expanded = Vec::new();
            for input in &inputs {
                plan_expansion(dictionary, input, usize::MAX, &token)
                    .unwrap_or_else(|error| panic!("{input:?} has no plan: {error}"))
                    .append_to(&mut expanded);
            }
            let parsed = decomposition
                .segments
                .iter()
                .map(|segment| segment.segment.clone())
                .collect::<Vec<_>>();
            assert!(
                test_sources_match(dictionary, &expanded, &parsed),
                "{check_word} does not decompose into the parts and sources that built it"
            );
            assert_eq!(pieces.len(), expanded.len(), "{check_word}");
            for reuse_mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
                for reuse in [
                    vec![word(&check_word), word("klama")],
                    vec![word("klama"), word(&check_word)],
                ] {
                    assert!(
                        build_best_jvozba_detailed(reuse_mode, dictionary, &reuse, &token).is_ok(),
                        "{check_word} does not work again as an input in {reuse:?}"
                    );
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fuivla_final_input_lujvo_build_in_both_positions_and_modes() {
        // An input lujvo ending in a full fu'ivla (`dutyku'arka`,
        // `gosymantodi`) keeps its internal joint when it moves: the
        // short rafsi before the fu'ivla piece takes the `y` hyphen
        // the BPFK joint rule requires (`dutyku'arkykla`, not
        // `dutku'arkykla`, which the reader reads as one fu'ivla).
        // Every built word decomposes back into the parts and sources
        // that built it and works again as an input; a cmevla that
        // needs the added `s` is checked through its base, exactly as
        // the sweep checks it.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let check = |mode: JvozbaMode, inputs: &[JvozbaInput], expected: &str| {
            let result = build_best_jvozba_detailed(mode, dictionary, inputs, &token)
                .unwrap_or_else(|error| panic!("{inputs:?} in {mode:?} builds: {error}"));
            assert_eq!(result.word, expected, "{inputs:?} in {mode:?}");
            let added_s = mode == JvozbaMode::Cmevla
                && result
                    .segments
                    .last()
                    .is_some_and(|segment| segment.text == "s");
            let check_word = if added_s {
                let base = result
                    .word
                    .strip_suffix('s')
                    .unwrap_or_else(|| panic!("{} is not an added-s name", result.word));
                assert!(
                    !ends_with_consonant(base),
                    "{} base ends in a consonant",
                    result.word
                );
                assert!(
                    !is_cmevla_word(base, &token).expect("segmenting is not interrupted"),
                    "{base} is already a cmevla"
                );
                base.to_owned()
            } else {
                result.word.clone()
            };
            let decomposition = decompose_lujvo_like(dictionary, &check_word, &token)
                .expect("a built word decomposes without interruption")
                .unwrap_or_else(|| panic!("{check_word} does not decompose"));
            let pieces = decomposition_pieces(dictionary, &check_word, &decomposition, &token)
                .unwrap_or_else(|error| panic!("{check_word} has no pieces: {error}"));
            let mut expanded = Vec::new();
            for input in inputs {
                plan_expansion(dictionary, input, usize::MAX, &token)
                    .unwrap_or_else(|error| panic!("{input:?} has no plan: {error}"))
                    .append_to(&mut expanded);
            }
            let parsed = decomposition
                .segments
                .iter()
                .map(|segment| segment.segment.clone())
                .collect::<Vec<_>>();
            assert!(
                test_sources_match(dictionary, &expanded, &parsed),
                "{check_word} does not decompose into the parts and sources that built it"
            );
            assert_eq!(pieces.len(), expanded.len(), "{check_word}");
            for reuse_mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
                for reuse in [
                    vec![word(&check_word), word("klama")],
                    vec![word("klama"), word(&check_word)],
                ] {
                    assert!(
                        build_best_jvozba_detailed(reuse_mode, dictionary, &reuse, &token).is_ok(),
                        "{check_word} does not work again as an input in {reuse:?}"
                    );
                }
            }
        };
        check(
            JvozbaMode::Lujvo,
            &[word("dutyku'arka"), word("klama")],
            "dutyku'arkykla",
        );
        check(
            JvozbaMode::Lujvo,
            &[word("klama"), word("dutyku'arka")],
            "kladutyku'arka",
        );
        check(
            JvozbaMode::Cmevla,
            &[word("dutyku'arka"), word("klama")],
            "dutyku'arkyklam",
        );
        check(
            JvozbaMode::Cmevla,
            &[word("klama"), word("dutyku'arka")],
            "kladutyku'arkas",
        );
        check(
            JvozbaMode::Lujvo,
            &[word("gosymantodi"), word("klama")],
            "gosymantodi'ykla",
        );
        check(
            JvozbaMode::Lujvo,
            &[word("klama"), word("gosymantodi")],
            "klagosymantodi",
        );
        check(
            JvozbaMode::Cmevla,
            &[word("gosymantodi"), word("klama")],
            "gosymantodi'yklam",
        );
        check(
            JvozbaMode::Cmevla,
            &[word("klama"), word("gosymantodi")],
            "klagosymantodis",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cmevla_names_with_kept_hyphens_decompose_and_reuse() {
        // A written `r` or `n` hyphen belongs to the pair of rafsi it
        // was written between. In cmevla mode the name reader accepts
        // it only after the first rafsi, so after the first piece the
        // builder chooses that joint: a switched final rafsi
        // (`rainrai`), a non-first CVV rafsi with no switch
        // (`bairgau` between two `klama`), and the same pair inside a
        // longer name all build the spelling main builds. Each name
        // segments as one cmevla, decomposes into the intended rafsi
        // naming the intended sources, and works again as an input.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let check = |inputs: &[JvozbaInput], expected_word: &str, expected_rafsi: &[&str]| {
            let result = build_best_jvozba_detailed(JvozbaMode::Cmevla, dictionary, inputs, &token)
                .unwrap_or_else(|error| panic!("{inputs:?} does not build: {error}"));
            assert_eq!(result.word, expected_word, "build of {inputs:?}");
            assert!(
                is_cmevla_word(&result.word, &token).expect("segmenting is not interrupted"),
                "{} is not one cmevla word",
                result.word
            );
            let decomposition = decompose_lujvo_like(dictionary, &result.word, &token)
                .expect("decomposition is not interrupted")
                .unwrap_or_else(|| panic!("{} does not decompose", result.word));
            let surfaces = decomposition
                .segments
                .iter()
                .filter(|segment| segment.kind.is_rafsi())
                .map(|segment| canonicalize_text(segment.segment.phonemes().as_str()))
                .collect::<Vec<_>>();
            assert_eq!(surfaces, expected_rafsi, "rafsi of {}", result.word);
            let mut expanded = Vec::new();
            for input in inputs {
                plan_expansion(dictionary, input, usize::MAX, &token)
                    .unwrap_or_else(|error| panic!("{input:?} has no plan: {error}"))
                    .append_to(&mut expanded);
            }
            let parsed = decomposition
                .segments
                .iter()
                .map(|segment| segment.segment.clone())
                .collect::<Vec<_>>();
            assert!(
                test_sources_match(dictionary, &expanded, &parsed),
                "the parts of {} name the sources that built it",
                result.word
            );
            for reuse in [
                vec![word(&result.word), word("klama")],
                vec![word("klama"), word(&result.word)],
                vec![word(&result.word), word("onji")],
                vec![word("onji"), word(&result.word)],
            ] {
                assert!(
                    build_best_jvozba_detailed(JvozbaMode::Cmevla, dictionary, &reuse, &token)
                        .is_ok(),
                    "{} does not work again as an input in {reuse:?}",
                    result.word
                );
            }
        };
        check(
            &[word("klama"), word("rainrai")],
            "klaraitraj",
            &["kla", "rai", "traj"],
        );
        check(
            &[word("klama"), word("saunrai")],
            "klasautraj",
            &["kla", "sau", "traj"],
        );
        check(
            &[word("klama"), word("li'enrai")],
            "klali'etraj",
            &["kla", "li'e", "traj"],
        );
        check(
            &[word("klama"), word("sairgau")],
            "klasaigasn",
            &["kla", "sai", "gasn"],
        );
        check(
            &[word("klama"), word("ca'irvei")],
            "klaca'irej",
            &["kla", "ca'i", "rej"],
        );
        check(
            &[word("klama"), word("gaurki'u")],
            "klagaurin",
            &["kla", "gau", "rin"],
        );
        check(
            &[word("klama"), word("bairgau")],
            "klabaigasn",
            &["kla", "bai", "gasn"],
        );
        check(
            &[word("klama"), word("bairgau"), word("klama")],
            "klabaigauklam",
            &["kla", "bai", "gau", "klam"],
        );
        check(
            &[word("klama"), word("li'enrai"), word("klama")],
            "klali'eraiklam",
            &["kla", "li'e", "rai", "klam"],
        );
        // The same pair rule for a written `y` after a later ordinary
        // rafsi: bonding that pair produces no `y`, so the builder
        // chooses the joint and the final rafsi may switch
        // (`bacycu'e`, `bisyladru` after `klama`). After the first
        // rafsi the written `y` stays.
        check(
            &[word("klama"), word("bacycu'e")],
            "klabackul",
            &["kla", "bac", "kul"],
        );
        check(
            &[word("klama"), word("bisyladru")],
            "klabisladr",
            &["kla", "bis", "ladr"],
        );
        // A kept final rafsi whose joint has a spelling keeps its
        // form in every position: `cu'e` joins `klam` as written, so
        // no switch happens here (the last input below may still
        // take a source form, by the cmevla last-input rule).
        check(
            &[word("bacycu'e"), word("klama")],
            "bacycu'eklam",
            &["bac", "cu'e", "klam"],
        );
        check(
            &[word("bisyladru"), word("klama")],
            "bisladryklam",
            &["bis", "ladr", "klam"],
        );
        // A chain of CVC rafsi keeps no written `y` either: bonding
        // the plain rafsi produces the joints the name reader accepts
        // (`ciblajyterkrucyklam`, as on main), while the written
        // `ciby...` spelling does not decompose.
        check(
            &[word("cibylajyterkruca"), word("klama")],
            "ciblajyterkrucyklam",
            &["cib", "laj", "ter", "kruc", "klam"],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cmevla_fuivla_and_name_stem_round_trips() {
        // A dictionary fu'ivla in a non-final position, bare or kept
        // inside an input lujvo, builds a name that decomposes back
        // into the fu'ivla with its source, in first and later
        // positions. A final unlisted gismu in name form
        // (`kladotfrak`, `kladrejimn`) decomposes with its stem
        // naming no source, and the stem returns to its long form
        // (`fraky`) when the name is used again non-finally.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let check = |inputs: &[JvozbaInput], expected_word: &str, expected_rafsi: &[&str]| {
            let result = build_best_jvozba_detailed(JvozbaMode::Cmevla, dictionary, inputs, &token)
                .unwrap_or_else(|error| panic!("{inputs:?} does not build: {error}"));
            assert_eq!(result.word, expected_word, "build of {inputs:?}");
            assert!(
                is_cmevla_word(&result.word, &token).expect("segmenting is not interrupted"),
                "{} is not one cmevla word",
                result.word
            );
            let decomposition = decompose_lujvo_like(dictionary, &result.word, &token)
                .expect("decomposition is not interrupted")
                .unwrap_or_else(|| panic!("{} does not decompose", result.word));
            let surfaces = decomposition
                .segments
                .iter()
                .filter(|segment| segment.kind.is_rafsi())
                .map(|segment| canonicalize_text(segment.segment.phonemes().as_str()))
                .collect::<Vec<_>>();
            assert_eq!(surfaces, expected_rafsi, "rafsi of {}", result.word);
            let mut expanded = Vec::new();
            for input in inputs {
                plan_expansion(dictionary, input, usize::MAX, &token)
                    .unwrap_or_else(|error| panic!("{input:?} has no plan: {error}"))
                    .append_to(&mut expanded);
            }
            let parsed = decomposition
                .segments
                .iter()
                .map(|segment| segment.segment.clone())
                .collect::<Vec<_>>();
            assert!(
                test_sources_match(dictionary, &expanded, &parsed),
                "the parts of {} name the sources that built it",
                result.word
            );
            // Reuse before a consonant-initial and a vowel-initial
            // input, in first and later positions: a `y`-family joint
            // is chosen by bonding for the new pair, never carried
            // over from the pair it was written for.
            for reuse in [
                vec![word(&result.word), word("klama")],
                vec![word("klama"), word(&result.word)],
                vec![word(&result.word), word("onji")],
                vec![word("onji"), word(&result.word)],
            ] {
                assert!(
                    build_best_jvozba_detailed(JvozbaMode::Cmevla, dictionary, &reuse, &token)
                        .is_ok(),
                    "{} does not work again as an input in {reuse:?}",
                    result.word
                );
            }
        };
        // A bare dictionary fu'ivla, first and (inside an input
        // lujvo) later.
        check(
            &[word("abniiena"), word("klama")],
            "abniienyklam",
            &["abniien", "klam"],
        );
        check(
            &[word("klama"), word("abniienybau")],
            "klamy'abniienyban",
            &["klam", "abniien", "ban"],
        );
        // A kept fu'ivla rafsi inside an input lujvo, in both
        // positions.
        check(
            &[word("actce'ybau"), word("klama")],
            "actce'ybauklam",
            &["actce", "bau", "klam"],
        );
        check(
            &[word("klama"), word("actce'ybau")],
            "klamy'actce'yban",
            &["klam", "actce", "ban"],
        );
        // A final unlisted gismu in name form, with no source.
        check(
            &[word("klama"), word("dotfraki")],
            "kladotfrak",
            &["kla", "dot", "frak"],
        );
        check(
            &[word("klama"), word("drejimna")],
            "kladrejimn",
            &["kla", "dre", "jimn"],
        );
        // Names whose stem joint is spelled `'y'` before a
        // vowel-initial part build and work again as inputs: bonding
        // chooses that spelling for the new pair.
        check(
            &[word("spageti"), word("onji"), word("klama")],
            "spageti'y'onjyklam",
            &["spageti", "onj", "klam"],
        );
        check(
            &[word("actce'o"), word("onji"), word("klama")],
            "actce'y'onjyklam",
            &["actce", "onj", "klam"],
        );
        // A dictionary fu'ivla after an ordinary rafsi takes the
        // `y` joint the lujvo builder writes, in a name too, so the
        // name reads back in both modes (never `klaspageti'yklam`,
        // which the lujvo reader reads as one fu'ivla).
        check(
            &[word("klama"), word("spageti"), word("klama")],
            "klamyspageti'yklam",
            &["klam", "spageti", "klam"],
        );
        check(
            &[word("klama"), word("splurtakni'yxau")],
            "klamysplurtakni'yxag",
            &["klam", "splurtakni", "xag"],
        );
        // A name ending in a bare gismu stem cannot end a lujvo, and
        // the refusal names the stem instead of failing generically.
        assert_eq!(
            build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[word("bajra"), word("kladotfrak")],
                &token,
            ),
            Err(JvozbaError::NameStemAtLujvoEnd {
                part: "frak".to_owned(),
            })
        );
        // In lujvo mode a gismu stem name also works again before a
        // vowel-initial input: its stem takes `y'` there, and `y`
        // before a consonant-initial one.
        let lujvo = |inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, &token)
                .expect("a stem name works again in lujvo mode")
                .word
                .clone()
        };
        assert_eq!(
            lujvo(&[word("kladotfrak"), word("onji")]),
            "kladotfraky'onji"
        );
        assert_eq!(
            lujvo(&[word("kladotfrak"), word("bajra")]),
            "kladotfrakybajra"
        );
        // A bare dictionary fu'ivla in the final position takes the
        // added `s`: the name is the build without the `s` plus one
        // `s`, and the base is no cmevla and ends in a vowel.
        let result = build_best_jvozba_detailed(
            JvozbaMode::Cmevla,
            dictionary,
            &[word("klama"), word("abniiena")],
            &token,
        )
        .expect("a final fu'ivla builds a name");
        assert_eq!(result.word, "klamy'abniienas");
        assert!(
            result
                .segments
                .last()
                .is_some_and(|segment| segment.text == "s"),
            "the added `s` is its own segment in {result:?}"
        );
        let base = result.word.strip_suffix('s').expect("the name ends in s");
        assert!(!ends_with_consonant(base));
        assert!(!is_cmevla_word(base, &token).expect("segmenting is not interrupted"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_unlisted_gismu_whose_long_rafsi_is_claimed_is_refused() {
        // `rimne` and `rimno` are unlisted gismu whose long rafsi
        // `rimn` is `rimni`'s own long rafsi, so a built word would
        // read back as `rimni`. They are refused with the named error
        // wherever they would supply that long rafsi, in every mode,
        // while the full word in the final lujvo position is accepted.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        // Non-final in both modes, and final in cmevla mode (which
        // supplies the long rafsi there too).
        for (mode, inputs) in [
            (JvozbaMode::Lujvo, vec![word("rimne"), word("bajra")]),
            (JvozbaMode::Lujvo, vec![word("rimno"), word("bajra")]),
            (JvozbaMode::Cmevla, vec![word("rimne"), word("bajra")]),
            (JvozbaMode::Cmevla, vec![word("rimno"), word("bajra")]),
            (JvozbaMode::Cmevla, vec![word("bajra"), word("rimne")]),
            (JvozbaMode::Cmevla, vec![word("bajra"), word("rimno")]),
        ] {
            assert!(
                matches!(
                    build_best_jvozba_detailed(mode, dictionary, &inputs, &token),
                    Err(JvozbaError::NoDictionaryEntry { .. })
                ),
                "{mode:?} {inputs:?}"
            );
        }
        // The klarimne decomposition path (self-sourced final part).
        assert_eq!(
            build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[word("klarimne"), word("klama")],
                &token,
            ),
            Err(JvozbaError::NoDictionaryEntry {
                offending: "rimne".to_owned(),
            })
        );
        // The full word finally is accepted as itself.
        let built = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[word("bajra"), word("rimne")],
            &token,
        )
        .expect("the full gismu form is its own final part");
        assert!(built.word.ends_with("rimne"), "{}", built.word);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cmevla_input_keeps_its_rafsi_like_an_input_lujvo() {
        // A cmevla that decomposes like a lujvo gets the same treatment
        // as an input lujvo: jvozba accepts what it builds, its rafsi
        // are kept, and its long final rafsi stays long when it moves
        // earlier.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let built = |mode: JvozbaMode, inputs: &[JvozbaInput]| {
            build_best_jvozba_detailed(mode, dictionary, inputs, &token)
                .expect("the cmevla input keeps its rafsi")
                .word
                .clone()
        };
        assert_eq!(
            built(JvozbaMode::Lujvo, &[word("lefmybaj"), word("klama")]),
            "lefmybajykla"
        );
        assert_eq!(
            built(JvozbaMode::Lujvo, &[word("lojbang"), word("klama")]),
            "lojbangykla"
        );
        // As the last part of a lujvo the name rafsi takes the source
        // word's scored final forms, as a dictionary piece does.
        assert_eq!(
            built(JvozbaMode::Lujvo, &[word("klama"), word("lojbang")]),
            "klalojbau"
        );
        assert_eq!(
            built(JvozbaMode::Cmevla, &[word("lefmo"), word("bajra")]),
            "lefmybaj"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_cmevla_sweep_result_is_one_cmevla_word() {
        // The cmevla counterpart of the round-trip sweep: every word
        // the cmevla mode builds from a dictionary lujvo or fu'ivla, in
        // both positions, is exactly one cmevla as the segmenter
        // decides, decomposes back into the parts and sources that
        // built it, and works again as an input. The one exception is
        // a name with an added `s`: the name is the build without the
        // `s` plus one `s`, the build without the `s` is not a cmevla,
        // and no consonant-final form exists (the selector prefers a
        // consonant-final candidate, so a vowel-final winner proves
        // none was available).
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let words = dictionary
            .entries()
            .iter()
            .filter(|entry| matches!(entry.word_type, WordType::Lujvo | WordType::Fuivla))
            .map(|entry| entry.word)
            .collect::<std::collections::BTreeSet<_>>();
        let mut built_count = 0usize;
        for entry_word in words {
            for inputs in [
                vec![word(entry_word), word("klama")],
                vec![word("klama"), word(entry_word)],
            ] {
                let Ok(result) =
                    build_best_jvozba_detailed(JvozbaMode::Cmevla, dictionary, &inputs, &token)
                else {
                    continue;
                };
                built_count += 1;
                assert!(
                    is_cmevla_word(&result.word, &token)
                        .expect("a built word segments without interruption"),
                    "{} is not one cmevla word",
                    result.word
                );
                // An added-`s` name carries the appended `s` as its own
                // final segment in the build result. That build fact,
                // not a parse of the finished spelling, decides the
                // exception: the `s` form can also parse by accident.
                let added_s = result
                    .segments
                    .last()
                    .is_some_and(|segment| segment.text == "s");
                if !added_s {
                    // The name reader can give several valid splits of
                    // one spelling (a whole fu'ivla also splits into
                    // its own parts). The round trip is the split the
                    // build used: one whose pieces name the sources
                    // that built the name, which is exactly what
                    // candidate acceptance required.
                    let mut decompositions = Vec::new();
                    if let Some(decomposition) =
                        decompose_lujvo_like(dictionary, &result.word, &token)
                            .expect("a built word decomposes without interruption")
                    {
                        decompositions.push(decomposition);
                    }
                    find_name_rafsi_plan(&result.word, &token, |plan, final_form| {
                        let binding = resolve_name_final_source(final_form, dictionary).ok()?;
                        decompositions.extend(decomposition_from_parts(
                            dictionary,
                            plan,
                            &plan.parts()?,
                            Some(binding),
                        ));
                        None::<()>
                    })
                    .unwrap();
                    let mut expanded = Vec::new();
                    for input in &inputs {
                        plan_expansion(dictionary, input, usize::MAX, &token)
                            .unwrap_or_else(|error| panic!("{input:?} has no plan: {error}"))
                            .append_to(&mut expanded);
                    }
                    let matching_pieces = decompositions.iter().find_map(|decomposition| {
                        let pieces =
                            decomposition_pieces(dictionary, &result.word, decomposition, &token)
                                .ok()?;
                        let surfaces = decomposition
                            .segments
                            .iter()
                            .map(|segment| canonicalize_text(segment.segment.phonemes().as_str()))
                            .collect::<String>();
                        if surfaces != result.word {
                            return None;
                        }
                        let parsed = decomposition
                            .segments
                            .iter()
                            .map(|segment| segment.segment.clone())
                            .collect::<Vec<_>>();
                        test_sources_match(dictionary, &expanded, &parsed).then_some(pieces)
                    });
                    assert!(
                        matching_pieces.is_some(),
                        "{} does not decompose into the parts and sources that built it",
                        result.word
                    );
                    {
                        // Reuse before a consonant-initial and a
                        // vowel-initial input, in first and later
                        // positions, in both modes: a `y`-family
                        // joint is chosen by bonding for the new pair.
                        // One lujvo position cannot build, by the
                        // owner's `kladotfrak` ruling: a name ending
                        // in a bare gismu stem cannot end a lujvo.
                        // That refusal is asserted, not skipped.
                        // Every other built name works again as an
                        // input in both modes: the cmevla reader
                        // divides a rafsi from a fu'ivla only at a
                        // `y`-family hyphen, so a built name's
                        // internal joints already read back in a
                        // lujvo.
                        // The pieces a reuse build actually plans
                        // with, which decide what can join in a lujvo.
                        let reuse_input = word(&result.word);
                        let mut reuse_pieces = Vec::new();
                        if let Ok(plan) =
                            plan_expansion(dictionary, &reuse_input, usize::MAX, &token)
                        {
                            plan.append_to(&mut reuse_pieces);
                        }
                        let stem_final = matches!(
                            reuse_pieces.last(),
                            Some(ExpandedInput::FinalPart(part))
                                if part.kind == FinalPartKind::GismuStem
                        );
                        for reuse in [
                            vec![word(&result.word), word("klama")],
                            vec![word("klama"), word(&result.word)],
                            vec![word(&result.word), word("onji")],
                            vec![word("onji"), word(&result.word)],
                        ] {
                            assert!(
                                build_best_jvozba_detailed(
                                    JvozbaMode::Cmevla,
                                    dictionary,
                                    &reuse,
                                    &token,
                                )
                                .is_ok(),
                                "{} does not work again as an input in {reuse:?}",
                                result.word
                            );
                        }
                        for (partner, first_position) in [
                            ("klama", true),
                            ("onji", true),
                            ("klama", false),
                            ("onji", false),
                        ] {
                            let reuse = if first_position {
                                vec![word(&result.word), word(partner)]
                            } else {
                                vec![word(partner), word(&result.word)]
                            };
                            let built = build_best_jvozba_detailed(
                                JvozbaMode::Lujvo,
                                dictionary,
                                &reuse,
                                &token,
                            );
                            assert!(
                                built.is_ok() || (!first_position && stem_final),
                                "{} does not work again as a lujvo input in {reuse:?}",
                                result.word
                            );
                        }
                    }
                } else {
                    // The added-`s` exception, tested exactly: the
                    // name is the build without the `s` plus one
                    // `s`, the build without the `s` is not a
                    // cmevla, and it ends in a vowel, so no
                    // consonant-final form exists.
                    let base = result.word.strip_suffix('s').unwrap_or_else(|| {
                        panic!("{} neither decomposes nor is an added-s name", result.word)
                    });
                    assert!(
                        !ends_with_consonant(base),
                        "{} is not an added-s name: its base ends in a consonant",
                        result.word
                    );
                    assert!(
                        !is_cmevla_word(base, &token).expect("segmenting is not interrupted"),
                        "{} is not an added-s name: {} is already a cmevla",
                        result.word,
                        base
                    );
                    let joined = result
                        .segments
                        .iter()
                        .map(|segment| segment.text.clone())
                        .collect::<String>();
                    assert_eq!(joined, result.word, "segments of {}", result.word);
                }
            }
        }
        assert!(built_count > 0, "the sweep must build some words");
    }

    /// The source entry a built part must name on decomposition, or
    /// `None` when the part is its own source.
    #[requires(true)]
    #[ensures(true)]
    fn expected_source_entry(input: &ExpandedInput<'_>) -> Option<EntryIndex> {
        match input {
            ExpandedInput::DictionaryWord(entry) => Some(*entry),
            ExpandedInput::KeptRafsi(kept) => kept.source,
            ExpandedInput::FinalPart(part) => part.source,
            _ => None,
        }
    }

    /// The form a self-sourced part must decompose back to, if any.
    #[requires(true)]
    #[ensures(true)]
    fn expected_self_source_form(input: &ExpandedInput<'_>) -> Option<String> {
        match input {
            ExpandedInput::FinalPart(part) if part.source.is_none() => Some(part.form.clone()),
            ExpandedInput::KeptRafsi(kept) if kept.source.is_none() => Some(kept.form.clone()),
            ExpandedInput::FixedRafsi(text) => Some(canonicalize_text(text)),
            ExpandedInput::UnlistedWord(text) => Some(normalized_spelling(text)),
            _ => None,
        }
    }

    /// Build `inputs` and check the round-trip against the inputs
    /// themselves: the built word decomposes into its own segments,
    /// every decomposed part names the source that built it, and the
    /// word rebuilds from itself.
    #[requires(true)]
    #[ensures(true)]
    fn assert_round_trip(
        dictionary: &Dictionary<'_>,
        inputs: &[JvozbaInput],
        token: &CancellationToken,
    ) -> JvozbaBuildResult {
        let result = build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, inputs, token)
            .unwrap_or_else(|error| panic!("{inputs:?} does not build: {error}"));
        let mut expanded = Vec::new();
        for input in inputs {
            plan_expansion(dictionary, input, usize::MAX, token)
                .unwrap_or_else(|error| panic!("{input:?} has no plan: {error}"))
                .append_to(&mut expanded);
        }
        let decomposition = decompose_lujvo_like(dictionary, &result.word, token)
            .expect("a built word decomposes without interruption")
            .unwrap_or_else(|| panic!("built word {} does not decompose", result.word));
        let surfaces = decomposition
            .segments
            .iter()
            .map(|segment| canonicalize_text(segment.segment.phonemes().as_str()))
            .collect::<Vec<_>>();
        let expected = result
            .segments
            .iter()
            .map(|segment| segment.text.clone())
            .collect::<Vec<_>>();
        assert_eq!(surfaces, expected, "decomposition of {}", result.word);
        let parsed = decomposition
            .segments
            .iter()
            .map(|segment| segment.segment.clone())
            .collect::<Vec<_>>();
        assert!(
            test_sources_match(dictionary, &expanded, &parsed),
            "the parts of {} name the sources that built it",
            result.word
        );
        let rafsi_segments = decomposition
            .segments
            .iter()
            .filter(|segment| segment.kind.is_rafsi());
        for (segment, input) in rafsi_segments.zip(expanded.iter()) {
            match expected_source_entry(input) {
                // Every sourced part is compared against its source
                // entry. A fu'ivla rafsi part must name its exact source
                // in the decomposition's source set: that is where a full
                // form was once hijacked to another fu'ivla (`tci'ilo`
                // to `tci'ile`). An ordinary rafsi can be a shared
                // universal form (`tend` for both `tendo` and `tende`),
                // whose decomposition lists only the higher-ranked
                // claimant, so there the expected entry must be a
                // claimant of the parsed form.
                Some(entry) if segment.kind == DictionaryLujvoSegmentKind::FuivlaRafsi => {
                    assert!(
                        segment
                            .sources
                            .iter()
                            .any(|source| source.entry_index == entry),
                        "a part of {} does not name its source entry",
                        result.word
                    )
                }
                Some(entry) => {
                    let surface = canonicalize_text(segment.segment.phonemes().as_str());
                    let is_claimant = segment
                        .sources
                        .iter()
                        .any(|source| source.entry_index == entry)
                        || dictionary
                            .lookup_rafsi(&LookupKey::from_stored(&surface))
                            .any(|matched| matched.entry_index == entry)
                        || fuivla_rafsi_source_set(dictionary, &surface)
                            .iter()
                            .any(|source| source.entry_index == entry);
                    assert!(
                        is_claimant,
                        "a part of {} does not name its source entry",
                        result.word
                    );
                }
                None => {
                    // A self-sourced part names itself. Its stem can also
                    // be the shared universal form of a dictionary word
                    // (`rimn` is the long rafsi of both `rimna` and
                    // `rimni`), which is the standing shared-form rule,
                    // not a different source.
                    let form = expected_self_source_form(input).unwrap_or_default();
                    let surface = canonicalize_text(segment.segment.phonemes().as_str());
                    for source in &segment.sources {
                        let entry = dictionary
                            .entry_for_index(source.entry_index)
                            .expect("decomposition source entry");
                        let entry_word = normalized_spelling(entry.word);
                        let names_itself = StoredKey::of(&entry_word) == StoredKey::of(&form);
                        let shares_form = if entry.word_type.is_gismu_like() {
                            GismuShape::classify(&entry_word).is_some()
                                && long_gismu_stem(&entry_word) == surface
                        } else if entry.word_type.is_fuivla_like() {
                            fuivla_stem_rafsi(&entry_word).as_deref() == Some(surface.as_str())
                        } else {
                            false
                        };
                        assert!(
                            names_itself || shares_form,
                            "a part of {} names a source other than itself",
                            result.word
                        );
                    }
                }
            }
        }
        let rebuilt = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[JvozbaInput::Word(result.word.clone())],
            token,
        )
        .unwrap_or_else(|error| panic!("built word {} does not rebuild: {error}", result.word));
        assert_eq!(rebuilt.word, result.word, "round-trip of {}", result.word);
        result
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn built_words_decompose_back_into_the_parts_that_built_them() {
        // Round-trip over every dictionary lujvo and fu'ivla, in both
        // positions: a built word must decompose (the decomposition
        // vlacku shows) into exactly its own segments, and must rebuild
        // from itself as the only input, which only succeeds when every
        // parsed part names the source that built it.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        // A dictionary fu'ivla built through its full form decomposes
        // back into that fu'ivla itself: `esku'ykukte` names `esku`.
        let esku = dictionary
            .lookup_word_index(&LookupKey::from_stored("esku"))
            .expect("esku entry");
        let built = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[
                JvozbaInput::Word("esku".to_owned()),
                JvozbaInput::Word("kukte".to_owned()),
            ],
            &token,
        )
        .expect("esku builds through its full form");
        assert_eq!(built.word, "esku'ykukte");
        let decomposition = decompose_lujvo_like(dictionary, &built.word, &token)
            .expect("the built word decomposes")
            .expect("the built word has a decomposition");
        assert_eq!(
            decomposition.segments[0].sources,
            vec![jbotci_dictionary::DictionaryLujvoSource {
                entry_index: esku,
                word: "esku",
            }],
            "the full form names the fu'ivla itself"
        );
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let words = dictionary
            .entries()
            .iter()
            .filter(|entry| matches!(entry.word_type, WordType::Lujvo | WordType::Fuivla))
            .map(|entry| entry.word)
            .collect::<std::collections::BTreeSet<_>>();
        let mut built_count = 0usize;
        for entry_word in words {
            for inputs in [
                vec![word(entry_word), word("klama")],
                vec![word("klama"), word(entry_word)],
            ] {
                if build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, &token)
                    .is_err()
                {
                    continue;
                }
                built_count += 1;
                assert_round_trip(dictionary, &inputs, &token);
            }
        }
        assert!(built_count > 0, "the sweep must build some words");
        // Valid unlisted builds round-trip by the same assertion.
        for (inputs, expected_word) in [
            (vec![word("bajra"), word("aktyiismu")], "bajy'aktyiismu"),
            (vec![word("bajra"), word("klalefmo")], "bajyklalefmo"),
            (vec![word("lefmo"), word("bajra")], "lefmybajra"),
            (vec![word("golfyjvi"), word("klama")], "golfyjvikla"),
            (
                vec![word("klama"), JvozbaInput::FixedRafsi("iismu".to_owned())],
                "klamyiismu",
            ),
        ] {
            let result = assert_round_trip(dictionary, &inputs, &token);
            assert_eq!(result.word, expected_word, "{inputs:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_lujvo_with_no_sourced_rafsi_names_its_first_part() {
        // Round 2 of #1149: `lefkroli` splits into `lef` and `kroli`, and
        // neither names a dictionary word. The input still expands, so every
        // position, mode and partner gets the error that names `lef`. As a
        // final brivla core it could never build, because its two rafsi
        // cannot match one input.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let rafsi = |text: &str| JvozbaInput::FixedRafsi(text.to_owned());
        let expected = JvozbaError::LujvoPartWithoutSource {
            word: "lefkroli".to_owned(),
            part: "lef".to_owned(),
        };
        for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
            for inputs in [
                vec![word("lefkroli"), word("bajra")],
                vec![word("bajra"), word("lefkroli")],
                vec![word("bajra"), word("lefkroli"), word("klama")],
                vec![word("bajra"), word("klama"), word("lefkroli")],
                vec![rafsi("baj"), word("lefkroli")],
            ] {
                let error = build_best_jvozba_detailed(mode, dictionary, &inputs, &token)
                    .expect_err("lefkroli has no sourced rafsi");
                assert_eq!(error, expected, "{mode:?} {inputs:?}");
            }
        }
        // The error names the word in its normalized spelling, as the
        // other errors do.
        let error = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[word(" .LEFKLA. "), word("bajra")],
            &token,
        )
        .expect_err("lef has no source");
        assert_eq!(
            error.to_string(),
            "The rafsi `lef` in `lefkla` names no dictionary word."
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_pane_admits_a_lujvo_that_can_only_report_its_missing_part() {
        // Owner ruling for #1149 round 2: keep the "add to jvozba" control for
        // such a word, and show the error when the pane builds.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        for text in ["lefkroli", "lefkla", "golfyjvi", "bolvii'ybau"] {
            assert_eq!(
                word_can_enter_jvozba_pane(dictionary, text, &token),
                Ok(true),
                "{text}"
            );
        }
        let entry_index = dictionary
            .lookup_word_index(&LookupKey::from_stored("golfyjvi"))
            .expect("golfyjvi entry");
        assert_eq!(
            entry_can_enter_jvozba_pane(dictionary, entry_index, &token),
            Ok(true)
        );
        // A word with no candidate that the morphology does not read as a
        // lujvo stays out.
        assert_eq!(
            word_can_enter_jvozba_pane(dictionary, "lefmeq", &token),
            Ok(false)
        );
        // The ruling adds no words: a dictionary cmevla that the build
        // expands into source words has no candidate of its own, and it stays
        // out, as before #1149.
        for text in ["lojban", "moskov"] {
            assert_eq!(
                word_can_enter_jvozba_pane(dictionary, text, &token),
                Ok(false),
                "{text}"
            );
            let entry_index = dictionary
                .lookup_word_index(&LookupKey::from_stored(text))
                .expect("cmevla entry");
            assert_eq!(
                entry_can_enter_jvozba_pane(dictionary, entry_index, &token),
                Ok(false),
                "{text}"
            );
            assert!(
                decompose_lujvo_like(dictionary, text, &token)
                    .unwrap()
                    .is_some(),
                "{text} still expands in a build"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn the_first_failing_input_names_the_error() {
        // jvozba reports the error of the first failing input, in the order
        // that the user wrote. A part error of a later input does not hide a
        // candidate error of an earlier one.
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let word = |text: &str| JvozbaInput::Word(text.to_owned());
        let rafsi = |text: &str| JvozbaInput::FixedRafsi(text.to_owned());
        let lef = JvozbaError::LujvoPartWithoutSource {
            word: "lefkroli".to_owned(),
            part: "lef".to_owned(),
        };
        let djan = JvozbaError::NoDictionaryEntry {
            offending: "djan".to_owned(),
        };
        for (inputs, expected) in [
            (vec![word("djan"), word("lefkroli")], djan.clone()),
            (vec![word("lefkroli"), word("djan")], lef.clone()),
            (
                vec![word("bajra"), word("djan"), word("lefkroli")],
                djan.clone(),
            ),
            (
                vec![rafsi(","), word("lefkroli")],
                JvozbaError::FixedRafsiEmpty,
            ),
            (vec![word("djan"), word("eskykukte")], djan),
            (
                vec![word("eskykukte"), word("djan")],
                JvozbaError::AmbiguousFuivlaRafsi {
                    stem: "esk".to_owned(),
                },
            ),
        ] {
            let error = build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, &token)
                .expect_err("one input fails");
            assert_eq!(error, expected, "{inputs:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_bounded_build_keeps_the_plan_error_when_earlier_inputs_exceed_the_piece_limit() {
        // The bounded-build policy: when the earlier inputs are already over
        // the piece limit (three `djan` against `max_pieces: 2`), the build
        // does not make their candidates, so the error of the failing plan
        // stands. An unbounded build, or a limit that the earlier inputs fit,
        // makes them and names the first failing input (`djan`).
        let dictionary = jbotci_dictionary_data::english();
        let token = CancellationToken::never();
        let inputs = [
            JvozbaInput::Word("djan".to_owned()),
            JvozbaInput::Word("djan".to_owned()),
            JvozbaInput::Word("djan".to_owned()),
            JvozbaInput::Word("lefkroli".to_owned()),
        ];
        let djan = JvozbaError::NoDictionaryEntry {
            offending: "djan".to_owned(),
        };
        let lef = JvozbaError::LujvoPartWithoutSource {
            word: "lefkroli".to_owned(),
            part: "lef".to_owned(),
        };
        assert_eq!(
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, &token)
                .expect_err("djan has no entry"),
            djan
        );
        for (max_pieces, expected) in [(2, &lef), (3, &djan), (4, &djan)] {
            let limits = bounded().with_data(bityzba::data! { max_pieces: max_pieces });
            assert_eq!(
                build_best_jvozba_detailed_within(
                    JvozbaMode::Lujvo,
                    dictionary,
                    &inputs,
                    limits,
                    &token,
                )
                .expect_err("one input fails"),
                *expected,
                "max_pieces {max_pieces}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reports_missing_dictionary_entries() {
        // The name has to be one the dictionary does not hold *and* cannot
        // decompose: a name built from rafsi is expanded into the words it
        // is built from before it is ever looked up. `feklef` splits as
        // cleanly as `feklat`, but `lef` is nobody's rafsi, so it reaches the
        // lookup as itself.
        let error = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::Word("lojbo".to_owned()),
                JvozbaInput::Word("feklef".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect_err("missing entry");
        assert_eq!(error.to_string(), "No dictionary entry for `feklef`.");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_empty_normalized_word_keeps_the_typed_spelling_in_the_error() {
        let error = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::Word(".".to_owned()),
                JvozbaInput::Word("klama".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect_err("a period is not a dictionary word");
        assert_eq!(error.to_string(), "No dictionary entry for `.`.");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_shorter_valid_rafsi_still_wins_over_the_full_fuivla() {
        let result = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            jbotci_dictionary_data::english(),
            &[
                JvozbaInput::Word("ierxi".to_owned()),
                JvozbaInput::Word("klama".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("ierxi has a usable rafsi");
        assert_eq!(result.word, "ierxykla");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_nonfinal_fuivla_keeps_the_full_word_after_a_mismatched_listed_rafsi() {
        use jbotci_dictionary::{DictionaryEntry, Rafsi, RafsiClaimKind};

        // `spageti` lists `ierx`, but before `y` that form parses as the
        // derived stem of `ierxi`, so its sources do not include `spageti`.
        // The build must keep `spageti` through its full form.
        let english = jbotci_dictionary_data::english();
        let listed = [Rafsi {
            form: "ierx",
            standing: RafsiClaimKind::Experimental,
        }];
        let ierxi = *english
            .lookup_word(&LookupKey::from_stored("ierxi"))
            .unwrap();
        let spageti = DictionaryEntry {
            rafsi: &listed,
            ..*english
                .lookup_word(&LookupKey::from_stored("spageti"))
                .unwrap()
        };
        let kukte = *english
            .lookup_word(&LookupKey::from_stored("kukte"))
            .unwrap();
        let token = CancellationToken::never();
        with_source_dictionary(&[ierxi, spageti, kukte], |dictionary| {
            let result = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[
                    JvozbaInput::DictionaryWord {
                        entry_index: EntryIndex(1),
                        word: "spageti".to_owned(),
                    },
                    JvozbaInput::Word("kukte".to_owned()),
                ],
                &token,
            )
            .expect("the full fu'ivla remains a candidate");
            assert!(
                result.word.starts_with("spageti"),
                "the listed rafsi must not replace the source word: {}",
                result.word
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_fuivla_whose_headword_normalizes_to_nothing_keeps_its_listed_rafsi() {
        use jbotci_dictionary::{DictionaryEntry, Rafsi, RafsiClaimKind};

        // A stored headword of `.` normalizes to an empty spelling. It has no
        // reading, so jvozba must not build a full-word candidate from it.
        // Its listed rafsi stays usable. Without one, the error names the
        // stored `.` as a word with no reading in both positions, and names
        // no rafsi or consonant rule, because no form was built.
        let english = jbotci_dictionary_data::english();
        let listed = [Rafsi {
            form: "spa",
            standing: RafsiClaimKind::Experimental,
        }];
        let period = DictionaryEntry {
            word: ".",
            rafsi: &listed,
            ..*english
                .lookup_word(&LookupKey::from_stored("spageti"))
                .unwrap()
        };
        let unlisted = DictionaryEntry {
            word: ".",
            rafsi: &[],
            ..period
        };
        let token = CancellationToken::never();
        let input = JvozbaInput::DictionaryWord {
            entry_index: EntryIndex(0),
            word: ".".to_owned(),
        };
        with_source_dictionary(&[period], |dictionary| {
            let result = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[input.clone(), JvozbaInput::FixedRafsi("klama".to_owned())],
                &token,
            )
            .expect("the listed rafsi builds the lujvo");
            assert_eq!(result.word, "spaklama");
            // In the final slot, the listed CCV rafsi is the only candidate.
            let final_slot = build_best_jvozba_detailed(
                JvozbaMode::Lujvo,
                dictionary,
                &[JvozbaInput::FixedRafsi("spa".to_owned()), input.clone()],
                &token,
            )
            .expect("the listed rafsi ends the lujvo");
            assert_eq!(final_slot.word, "spaspa");
        });
        let unread = JvozbaError::NoLojbanReading {
            entry: new!(UnreadEntry {
                word: ".".to_owned(),
                unread_rafsi: Vec::new(),
            }),
        };
        with_source_dictionary(&[unlisted], |dictionary| {
            assert_eq!(
                build_best_jvozba_detailed(
                    JvozbaMode::Lujvo,
                    dictionary,
                    &[input.clone(), JvozbaInput::FixedRafsi("klama".to_owned())],
                    &token,
                ),
                Err(unread.clone()),
            );
            assert_eq!(
                build_best_jvozba_detailed(
                    JvozbaMode::Lujvo,
                    dictionary,
                    &[JvozbaInput::FixedRafsi("spa".to_owned()), input.clone()],
                    &token,
                ),
                Err(unread),
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_name_built_from_rafsi_enters_a_build_as_the_words_it_is_built_from() {
        // Naming a compound is naming its parts, which is what a lujvo
        // input has always done; #914 restores it for a name built from
        // rafsi. `lojban` is `logji` + `bangu`, so building from it must
        // reach the same word as building from those two.
        let dictionary = jbotci_dictionary_data::english();
        let from_name = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[
                JvozbaInput::Word("lojbo".to_owned()),
                JvozbaInput::Word("lojban".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("a name built from rafsi expands");
        let from_parts = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[
                JvozbaInput::Word("lojbo".to_owned()),
                JvozbaInput::Word("logji".to_owned()),
                JvozbaInput::Word("bangu".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("the same build from the words themselves");

        assert_eq!(from_name, from_parts);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decomposes_lujvo_with_exact_dictionary_final_component_source() {
        let decomposition = decompose_lujvo_like(
            jbotci_dictionary_data::english(),
            "jetcybolxada",
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("an uninterrupted decomposition")
        .expect("morphology-backed lujvo decomposition");
        let surfaces = decomposition
            .segments
            .iter()
            .map(|segment| segment.segment.phonemes().as_str())
            .collect::<Vec<_>>();

        assert_eq!(surfaces, ["jetc", "y", "bolxáda"]);
        assert_eq!(decomposition.source_words, ["jetce", "bolxada"]);
        assert!(
            decomposition
                .segments
                .iter()
                .any(|segment| segment.segment.phonemes().as_str() == "bolxáda"
                    && segment.sources.first().map(|source| source.word) == Some("bolxada"))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decomposes_lujvo_with_dictionary_backed_fuhivla_self_core_source() {
        let decomposition = decompose_lujvo_like(
            jbotci_dictionary_data::english(),
            "jenjigu'ydi'e",
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("an uninterrupted decomposition")
        .expect("morphology-backed lujvo decomposition");
        let surfaces = decomposition
            .segments
            .iter()
            .map(|segment| segment.segment.phonemes().as_str())
            .collect::<Vec<_>>();
        let sources = decomposition
            .segments
            .iter()
            .map(|segment| segment.sources.first().map(|source| source.word))
            .collect::<Vec<_>>();

        assert_eq!(surfaces, ["jenjigu", "'y", "dí'e"]);
        assert_eq!(sources, [Some("jenjigu"), None, Some("dirce")]);
        assert_eq!(decomposition.source_words, ["jenjigu", "dirce"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decomposes_lujvo_with_r_hyphen_after_initial_cvv_rafsi() {
        let decomposition = decompose_lujvo_like(
            jbotci_dictionary_data::english(),
            "ci'artai",
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("an uninterrupted decomposition")
        .expect("morphology-backed lujvo decomposition");
        let surfaces = decomposition
            .segments
            .iter()
            .map(|segment| segment.segment.phonemes().as_str())
            .collect::<Vec<_>>();
        let sources = decomposition
            .segments
            .iter()
            .map(|segment| segment.sources.first().map(|source| source.word))
            .collect::<Vec<_>>();

        assert_eq!(surfaces, ["ci'á", "r", "taĭ"]);
        assert_eq!(sources, [Some("ciska"), None, Some("tarmi")]);
        assert_eq!(decomposition.source_words, ["ciska", "tarmi"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decomposes_lujvo_with_r_initial_rafsi_without_r_hyphen() {
        let decomposition = decompose_lujvo_like(
            jbotci_dictionary_data::english(),
            "jetrok",
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("an uninterrupted decomposition")
        .expect("r-initial rafsi decomposition");
        let surfaces = decomposition
            .segments
            .iter()
            .map(|segment| segment.segment.phonemes().as_str())
            .collect::<Vec<_>>();
        let sources = decomposition
            .segments
            .iter()
            .map(|segment| segment.sources.first().map(|source| source.word))
            .collect::<Vec<_>>();

        assert_eq!(surfaces, ["jet", "rok"]);
        assert_eq!(sources.len(), 2);
        assert!(sources[0].is_some());
        assert_eq!(sources[1], Some("rokci"));
        assert_eq!(decomposition.source_words.len(), 2);
        assert_eq!(decomposition.source_words[1], "rokci");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decomposes_cmevla_lujvo_with_cvv_prefix_before_r_initial_cvc_rafsi() {
        let decomposition = decompose_lujvo_like(
            jbotci_dictionary_data::english(),
            "baunrok",
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("an uninterrupted decomposition")
        .expect("cmevla fallback decomposition");
        let surfaces = decomposition
            .segments
            .iter()
            .map(|segment| segment.segment.phonemes().as_str())
            .collect::<Vec<_>>();
        let sources = decomposition
            .segments
            .iter()
            .map(|segment| segment.sources.first().map(|source| source.word))
            .collect::<Vec<_>>();

        assert_eq!(surfaces, ["bau", "n", "rok"]);
        assert_eq!(sources, [Some("bangu"), None, Some("rokci")]);
        assert_eq!(decomposition.source_words, ["bangu", "rokci"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decomposes_cmevla_lujvo_from_a_plain_rafsi_chain() {
        // The #914 case: a name built from rafsi that happen to need no
        // hyphen between them still shows the words it was built from.
        let decomposition = decompose_lujvo_like(
            jbotci_dictionary_data::english(),
            "feklat",
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("an uninterrupted decomposition")
        .expect("cmevla fallback decomposition");
        let surfaces = decomposition
            .segments
            .iter()
            .map(|segment| segment.segment.phonemes().as_str())
            .collect::<Vec<_>>();
        let sources = decomposition
            .segments
            .iter()
            .map(|segment| segment.sources.first().map(|source| source.word))
            .collect::<Vec<_>>();

        assert_eq!(surfaces, ["fek", "lat"]);
        assert_eq!(sources, [Some("fenki"), Some("mlatu")]);
        assert_eq!(decomposition.source_words, ["fenki", "mlatu"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_name_that_repeats_a_word_keeps_both_occurrences_in_its_segments() {
        // `latlat` is `lat` + `lat`, and both are `mlatu`.
        let decomposition = decompose_lujvo_like(
            jbotci_dictionary_data::english(),
            "latlat",
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("an uninterrupted decomposition")
        .expect("cmevla fallback decomposition");
        let surfaces = decomposition
            .segments
            .iter()
            .map(|segment| segment.segment.phonemes().as_str())
            .collect::<Vec<_>>();
        let sources = decomposition
            .segments
            .iter()
            .map(|segment| segment.sources.first().map(|source| source.word))
            .collect::<Vec<_>>();

        assert_eq!(surfaces, ["lat", "lat"]);
        assert_eq!(sources, [Some("mlatu"), Some("mlatu")]);
        // The source words name each word once on purpose: a lookup or an
        // index wants the words, not the pieces. Anything that works piece
        // by piece has to read the segments instead.
        assert_eq!(decomposition.source_words, ["mlatu"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_name_that_repeats_a_word_enters_a_build_once_per_occurrence() {
        let dictionary = jbotci_dictionary_data::english();

        let from_name = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[
                JvozbaInput::Word("lojbo".to_owned()),
                JvozbaInput::Word("latlat".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("a repeated rafsi enters once per occurrence");
        let from_parts = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[
                JvozbaInput::Word("lojbo".to_owned()),
                JvozbaInput::Word("mlatu".to_owned()),
                JvozbaInput::Word("mlatu".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("the same build from the words themselves");

        assert_eq!(from_name, from_parts);

        // On its own the name is already two words, so it builds rather than
        // failing for want of a second input.
        let alone = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[JvozbaInput::Word("latlat".to_owned())],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("a name of two rafsi is two inputs");
        let pair = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[
                JvozbaInput::Word("mlatu".to_owned()),
                JvozbaInput::Word("mlatu".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("the same build from the words themselves");

        assert_eq!(alone, pair);
    }

    /// Issue #1119. U+02BC is an apostrophe here, the same as U+2019.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn modifier_letter_apostrophe_matches_the_quotation_apostrophe() {
        assert_eq!(
            normalize_lujvo_like_input("co\u{02bc}a\u{02bc}a"),
            normalize_lujvo_like_input("co'a'a")
        );
        assert_eq!(
            normalize_lujvo_like_input("co\u{02bc}a\u{02bc}a"),
            normalize_lujvo_like_input("co\u{2019}a\u{2019}a")
        );
        assert_eq!(
            normalize_lujvo_like_input("co\u{2018}a"),
            canonicalize_text("co\u{2018}a")
        );
    }

    /// Issue #1120. Every Latin apostrophe spelling builds the same word.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn latin_apostrophe_spellings_build_the_same_jvozba() {
        let dictionary = jbotci_dictionary_data::english();
        let cancellation = &jbotci_interrupt::CancellationToken::never();
        let rafsi_spellings = ["ta'a", "ta\u{2019}a", "ta\u{02bc}a", "ta\u{02d2}a"];
        let ascii_rafsi = &rafsi_spellings[0];
        for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
            for klama_first in [false, true] {
                let ascii = build_apostrophe_jvozba(
                    mode,
                    dictionary,
                    klama_first,
                    &JvozbaInput::FixedRafsi((*ascii_rafsi).to_owned()),
                    cancellation,
                );
                for spelling in &rafsi_spellings[1..] {
                    let actual = build_apostrophe_jvozba(
                        mode,
                        dictionary,
                        klama_first,
                        &JvozbaInput::FixedRafsi((*spelling).to_owned()),
                        cancellation,
                    );
                    assert_eq!(
                        actual, ascii,
                        "{mode:?} klama_first={klama_first} {spelling}"
                    );
                }
                assert!(
                    ascii.as_ref().is_ok_and(|result| {
                        !result
                            .word
                            .chars()
                            .any(|value| value != '\'' && normalize_latin_apostrophe(value) == '\'')
                            && result.segments.iter().all(|segment| {
                                !segment.text.chars().any(|value| {
                                    value != '\'' && normalize_latin_apostrophe(value) == '\''
                                })
                            })
                    }),
                    "{mode:?} klama_first={klama_first} {ascii:?}"
                );
            }
        }
        assert_eq!(
            build_apostrophe_jvozba(
                JvozbaMode::Lujvo,
                dictionary,
                false,
                &JvozbaInput::FixedRafsi("ta'a".to_owned()),
                cancellation,
            )
            .expect("lujvo")
            .word,
            "ta'akla"
        );
        assert_eq!(
            build_apostrophe_jvozba(
                JvozbaMode::Lujvo,
                dictionary,
                true,
                &JvozbaInput::FixedRafsi("ta'a".to_owned()),
                cancellation,
            )
            .expect("lujvo")
            .word,
            "klata'a"
        );
        let cmevla_first = build_apostrophe_jvozba(
            JvozbaMode::Cmevla,
            dictionary,
            false,
            &JvozbaInput::FixedRafsi("ta'a".to_owned()),
            cancellation,
        )
        .expect("cmevla");
        assert_eq!(cmevla_first.word, "ta'arklam");
        assert_segment_texts(&cmevla_first, &["ta'a", "r", "klam"]);
        let cmevla_second = build_apostrophe_jvozba(
            JvozbaMode::Cmevla,
            dictionary,
            true,
            &JvozbaInput::FixedRafsi("ta'a".to_owned()),
            cancellation,
        )
        .expect("cmevla");
        assert_eq!(cmevla_second.word, "klata'as");
        assert_segment_texts(&cmevla_second, &["kla", "ta'a", "s"]);

        let fuivla_spellings = [
            "ba'alto",
            "ba\u{2019}alto",
            "ba\u{02bc}alto",
            "bahalto",
            "ba\u{a78b}alto",
        ];
        for spelling in fuivla_spellings {
            assert_eq!(
                word_can_enter_jvozba_pane(dictionary, spelling, cancellation),
                Ok(true),
                "{spelling}"
            );
            for klama_first in [false, true] {
                let actual = build_apostrophe_jvozba(
                    JvozbaMode::Lujvo,
                    dictionary,
                    klama_first,
                    &JvozbaInput::Word(spelling.to_owned()),
                    cancellation,
                );
                let ascii = build_apostrophe_jvozba(
                    JvozbaMode::Lujvo,
                    dictionary,
                    klama_first,
                    &JvozbaInput::Word("ba'alto".to_owned()),
                    cancellation,
                );
                assert_eq!(actual, ascii, "klama_first={klama_first} {spelling}");
            }
        }
        let forward = build_apostrophe_jvozba(
            JvozbaMode::Lujvo,
            dictionary,
            true,
            &JvozbaInput::Word("ba'alto".to_owned()),
            cancellation,
        )
        .expect("fu'ivla lujvo");
        assert_eq!(forward.word, "klamyba'alto");
        assert_segment_texts(&forward, &["klam", "y", "ba'alto"]);
        let reverse = build_apostrophe_jvozba(
            JvozbaMode::Lujvo,
            dictionary,
            false,
            &JvozbaInput::Word("ba'alto".to_owned()),
            cancellation,
        )
        .expect("fu'ivla lujvo");
        assert_eq!(reverse.word, "ba'altykla");
        assert_segment_texts(&reverse, &["ba'alt", "y", "kla"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn does_not_decompose_a_cmevla_whose_pieces_are_not_all_rafsi() {
        // A hyphen-free chain is accepted on the strength of its rafsi, so
        // the dictionary still has the last word. `feklef` splits as cleanly
        // as `feklat` does, but `lef` is nobody's rafsi and the name is
        // therefore not a compound.
        assert!(
            decompose_lujvo_like(
                jbotci_dictionary_data::english(),
                "feklef",
                &jbotci_interrupt::CancellationToken::never()
            )
            .expect("an uninterrupted decomposition")
            .is_none(),
            "a segment with no source word must not yield a decomposition"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn build_apostrophe_jvozba(
        mode: JvozbaMode,
        dictionary: &jbotci_dictionary::Dictionary<'_>,
        klama_first: bool,
        other: &JvozbaInput,
        cancellation: &jbotci_interrupt::CancellationToken,
    ) -> Result<JvozbaBuildResult, JvozbaError> {
        let klama = JvozbaInput::Word("klama".to_owned());
        let inputs = if klama_first {
            vec![klama, other.clone()]
        } else {
            vec![other.clone(), klama]
        };
        build_best_jvozba_detailed(mode, dictionary, &inputs, cancellation)
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_segment_texts(result: &JvozbaBuildResult, expected: &[&str]) {
        let actual = result
            .segments
            .iter()
            .map(|segment| segment.text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_operation_limit_refuses_work_before_candidate_evaluation() {
        use std::cell::Cell;
        let dictionary = jbotci_dictionary_data::english();
        let inputs = [
            JvozbaInput::Word("klama".to_owned()),
            JvozbaInput::Word("bajra".to_owned()),
            JvozbaInput::Word("gerku".to_owned()),
        ];
        for mode in [JvozbaMode::Lujvo, JvozbaMode::Cmevla] {
            for (limits, measure) in [
                (
                    bounded().with_data(bityzba::data! { max_pieces: 2 }),
                    JvozbaWorkMeasure::Pieces,
                ),
                (
                    bounded().with_data(bityzba::data! { max_placements: 1 }),
                    JvozbaWorkMeasure::Placements,
                ),
                (
                    bounded().with_data(bityzba::data! { max_spelling_letters: 1 }),
                    JvozbaWorkMeasure::SpellingLetters,
                ),
            ] {
                let evaluations = Cell::new(0);
                let result = build_best_jvozba_with_evaluator(
                    mode,
                    dictionary,
                    &inputs,
                    limits,
                    &jbotci_interrupt::CancellationToken::never(),
                    |_, _, _, _, _| {
                        evaluations.set(evaluations.get() + 1);
                        Err(JvozbaError::Interrupted)
                    },
                );
                assert!(
                    matches!(result, Err(JvozbaError::TooMuchWork { measure: actual, .. }) if actual == measure),
                    "{mode:?}: {result:?}"
                );
                assert_eq!(
                    evaluations.get(),
                    0,
                    "rejected work reached the candidate evaluator"
                );
            }
        }
    }

    /// Copies of `zbasu` before the closing `y` in the plan stage test.
    ///
    /// 64 copies plus `y` are 321 letters (321 word ends), enough
    /// decomposition work for both `AtFirstWork` and `AfterFirstClear`
    /// triggers while an uncancelled control finishes and fails on the
    /// stage assertion instead of timing out. The cmevla scan visits only
    /// the end of the run (claims A0 and A1 of #1253).
    const SLOW_ZBASU_COPIES: usize = 64;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_late_trip_stops_inside_jvozba_and_the_next_index_builds_jbobau() {
        let dictionary = jbotci_dictionary_data::english();
        let inputs = [
            JvozbaInput::Word("lojbo".to_owned()),
            JvozbaInput::Word("bangu".to_owned()),
        ];
        let result = assert_exit_check(
            |token| build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, token),
            |error| matches!(error, JvozbaError::Interrupted),
        );
        assert_eq!(result.word, "jbobau");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_mid_loop_trip_stops_a_long_zbasu_query() {
        let dictionary = jbotci_dictionary_data::english();
        let inputs = [JvozbaInput::Word(format!(
            "{}y",
            "zbasu".repeat(SLOW_ZBASU_COPIES)
        ))];
        let token = jbotci_morphology::trip_after_the_first_cmevla_boundary_visit(|token| {
            let _ = build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, token);
        });
        // A lost token lets the query finish or visit a second boundary, and
        // this budget rejects the second visit.
        let (result, visits) = jbotci_morphology::with_cmevla_boundary_budget(1, || {
            build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, &token)
        });
        assert_eq!(
            visits, 1,
            "the trip must land after the first boundary visit"
        );
        assert!(
            matches!(result, Err(JvozbaError::Interrupted)),
            "the early trip must be an interrupt, not a finished refusal"
        );
    }

    /// Cancellation inside the candidate evaluator, through the public
    /// entry. The stage observer cancels the real source inside the
    /// evaluator stage, so the handoff in
    /// `build_best_jvozba_detailed_within` is the one under test: if it
    /// passed a fresh flag to the evaluator, the search would finish and
    /// return a word instead.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_inside_the_candidate_evaluator() {
        let dictionary = jbotci_dictionary_data::english();
        let inputs = vec![JvozbaInput::Word("klama".to_owned()); 8];
        for after_first_clear in [false, true] {
            let stage = jbotci_interrupt::CancellationStage::new("jvozba.evaluate");
            let source = jbotci_interrupt::CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let result = build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, &token);
            assert!(observer.trigger_fired(), "the evaluate trigger must fire");
            assert!(
                observer.work_saw(stage, &token),
                "evaluate work must see the root flag"
            );
            assert!(
                matches!(result, Err(JvozbaError::Interrupted)),
                "the stage trip must be an interrupt, not a finished word"
            );
        }
    }

    /// Cancellation inside the blocked-joint diagnosis and the second
    /// search pass, through the public entry.
    ///
    /// `jbobau` before `onji` fails the first candidate pass, so the
    /// search diagnoses blocked kept joints and searches again with a
    /// switched joint. The stage observer cancels the real source inside
    /// each of those stages in turn, both at the first work checkpoint
    /// and immediately after the first clear work checkpoint.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_inside_blocked_joint_stages() {
        let dictionary = jbotci_dictionary_data::english();
        let inputs = [
            JvozbaInput::Word("jbobau".to_owned()),
            JvozbaInput::Word("onji".to_owned()),
        ];
        let clear = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &inputs,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("clear flag builds the switched word");
        assert_eq!(clear.word, "jbobany'onji");
        for stage_name in ["jvozba.diagnosis", "jvozba.search"] {
            for after_first_clear in [false, true] {
                let stage = jbotci_interrupt::CancellationStage::new(stage_name);
                let source = jbotci_interrupt::CancellationSource::new();
                let token = source.token();
                let observer = jbotci_interrupt::StageObserver::begin();
                if after_first_clear {
                    observer.arm_after_first_clear(&source, stage);
                } else {
                    observer.arm_at_first_work(&source, stage);
                }
                let stopped =
                    build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, &token);
                assert!(observer.trigger_fired(), "{stage_name} trigger must fire");
                assert!(
                    observer.work_saw(stage, &token),
                    "{stage_name} work must see the root flag"
                );
                assert!(
                    matches!(stopped, Err(JvozbaError::Interrupted)),
                    "{stage_name} must return the interrupted result"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_a_long_zbasu_query() {
        let dictionary = jbotci_dictionary_data::english();
        let inputs = [
            JvozbaInput::FixedRafsi("kla".to_owned()),
            JvozbaInput::Word(format!("{}y", "zbasu".repeat(SLOW_ZBASU_COPIES))),
        ];
        // The first input is a fixed rafsi, so the decomposition runs on
        // the second plan-loop item behind the typed Entry poll. Both
        // trigger kinds are exercised: at first work, and right after
        // the first clear work poll inside the decomposition.
        for after_first_clear in [false, true] {
            let stage = jbotci_interrupt::CancellationStage::new("jvozba.plan");
            let source = jbotci_interrupt::CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let result = build_best_jvozba_detailed(JvozbaMode::Lujvo, dictionary, &inputs, &token);
            assert!(observer.trigger_fired(), "the plan trigger must fire");
            assert!(
                observer.work_saw(stage, &token),
                "plan work must see the root flag"
            );
            assert!(
                matches!(result, Err(JvozbaError::Interrupted)),
                "the stage trip must be an interrupt, not a finished refusal"
            );
        }
    }
}
