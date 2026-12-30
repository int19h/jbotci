//! CLL gismu composition.

use jbotci_process_table::ProcessTable;
use std::collections::{BTreeMap, BTreeSet, BinaryHeap};
use std::fmt;
use std::str::FromStr;

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, invariant, new, requires};
use jbotci_dictionary::{Dictionary, WordType};
use jbotci_interrupt::CancellationToken;
use jbotci_morphology::{
    ConsonantPairClass, GlideMark, MorphologyOptions, PhonemeRenderOptions, StressMark, WordKind,
    consonant_pair_class, is_consonant, is_vowel,
    segment_words_with_modifiers_with_options_and_source_id,
};
use jbotci_phonetic::{
    AlineNormalizer, AlineParameters, AlineScorer, AlineSimilarityScratch, IpaSegmentId,
    PreparedAlineSource, PreparedAlineTargetInventory, lojban_gismu_letter_to_ipa_segment,
    lojban_gismu_letter_to_pronunciation_target, tokenize_ipa_text,
};
use serde::{Deserialize, Serialize};
use thiserror::Error;

mod transliterate;

pub use transliterate::transliterate_ipa_to_lojban;

// Short-rafsi derivation is pure phonotactics and lives in the morphology
// crate; availability against the dictionary lives in the dictionary crate.
// They are re-exported because they appear in gimfi'i's request and output.
pub use jbotci_dictionary::{
    RafsiAvailability, RafsiAvailabilityData, RafsiCandidate, RafsiCandidateData, RafsiClaimKind,
};
pub use jbotci_morphology::{GismuShape, ShortRafsiShape};

pub const GIMFIHI_DEFAULT_COUNT: usize = 20;
/// How many candidates one answer may hold. It bounds `count`, the size of
/// what is returned; it does not bound `skip`, so a caller paging through the
/// ranking a window at a time is never cut off by it.
pub const GIMFIHI_MAX_COUNT: usize = 512;
pub const GIMFIHI_MIN_WEIGHT: u16 = 1;
pub const GIMFIHI_MAX_WEIGHT: u16 = 999;

const GIMFIHI_WEIGHT_SCALE: f64 = 1000.0;

const CONSONANTS: &[char] = &[
    'b', 'c', 'd', 'f', 'g', 'j', 'k', 'l', 'm', 'n', 'p', 'r', 's', 't', 'v', 'x', 'z',
];
const VOWELS: &[char] = &['a', 'e', 'i', 'o', 'u'];
const PHONETIC_TARGET_LETTERS: [char; 22] = [
    'b', 'c', 'd', 'f', 'g', 'j', 'k', 'l', 'm', 'n', 'p', 'r', 's', 't', 'v', 'x', 'z', 'a', 'e',
    'i', 'o', 'u',
];

type PresetEntrySpec = (&'static str, u16);

static PRESET_1985: ProcessTable<Box<[PresetEntry]>> = ProcessTable::new(|| {
    preset_entries(&[
        ("cmn", 360),
        ("hin", 160),
        ("eng", 210),
        ("spa", 110),
        ("rus", 90),
        ("ara", 70),
    ])
});
static PRESET_1987: ProcessTable<Box<[PresetEntry]>> = ProcessTable::new(|| {
    preset_entries(&[
        ("cmn", 360),
        ("hin", 156),
        ("eng", 208),
        ("spa", 116),
        ("rus", 87),
        ("ara", 73),
    ])
});
static PRESET_1994: ProcessTable<Box<[PresetEntry]>> = ProcessTable::new(|| {
    preset_entries(&[
        ("cmn", 348),
        ("hin", 194),
        ("eng", 163),
        ("spa", 123),
        ("rus", 88),
        ("ara", 84),
    ])
});
static PRESET_1995: ProcessTable<Box<[PresetEntry]>> = ProcessTable::new(|| {
    preset_entries(&[
        ("cmn", 347),
        ("hin", 196),
        ("eng", 160),
        ("spa", 123),
        ("rus", 89),
        ("ara", 85),
    ])
});
static PRESET_1999: ProcessTable<Box<[PresetEntry]>> = ProcessTable::new(|| {
    preset_entries(&[
        ("cmn", 334),
        ("hin", 195),
        ("eng", 187),
        ("spa", 116),
        ("rus", 81),
        ("ara", 88),
    ])
});
static PRESET_EVENLY: ProcessTable<Box<[PresetEntry]>> = ProcessTable::new(|| {
    preset_entries(&[
        ("cmn", 1),
        ("hin", 1),
        ("eng", 1),
        ("spa", 1),
        ("rus", 1),
        ("ara", 1),
    ])
});
static PRESET_ILMEN6: ProcessTable<Box<[PresetEntry]>> = ProcessTable::new(|| {
    preset_entries(&[
        ("eng", 339),
        ("cmn", 255),
        ("hin", 136),
        ("spa", 126),
        ("ara", 74),
        ("fra", 70),
    ])
});
static PRESET_ILMEN8: ProcessTable<Box<[PresetEntry]>> = ProcessTable::new(|| {
    preset_entries(&[
        ("cmn", 271),
        ("eng", 170),
        ("spa", 130),
        ("hin", 125),
        ("ara", 104),
        ("ben", 76),
        ("rus", 64),
        ("por", 60),
    ])
});
static PRESET_ILMEN12: ProcessTable<Box<[PresetEntry]>> = ProcessTable::new(|| {
    preset_entries(&[
        ("cmn", 238),
        ("eng", 160),
        ("spa", 113),
        ("hin", 108),
        ("ara", 90),
        ("ben", 66),
        ("rus", 55),
        ("por", 52),
        ("msa", 32),
        ("jpn", 30),
        ("deu", 29),
        ("fra", 26),
    ])
});

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GimfihiPreset {
    #[serde(rename = "1985")]
    Data1985,
    #[serde(rename = "1987")]
    Data1987,
    #[serde(rename = "1994")]
    Data1994,
    #[serde(rename = "1995")]
    Data1995,
    #[serde(rename = "1999")]
    Data1999,
    Evenly,
    Ilmen6,
    Ilmen8,
    Ilmen12,
}

impl GimfihiPreset {
    /// Look up a normalized source code in this preset.
    #[requires(true)]
    #[ensures(ret.is_none_or(source_weight_is_in_range))]
    pub fn source_weight(self, language: &str) -> Option<u16> {
        self.entries()
            .iter()
            .find(|entry| entry.language == language)
            .map(|entry| entry.weight)
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Data1985 => "1985",
            Self::Data1987 => "1987",
            Self::Data1994 => "1994",
            Self::Data1995 => "1995",
            Self::Data1999 => "1999",
            Self::Evenly => "evenly",
            Self::Ilmen6 => "ilmen6",
            Self::Ilmen8 => "ilmen8",
            Self::Ilmen12 => "ilmen12",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn entries(self) -> &'static [PresetEntry] {
        match self {
            Self::Data1985 => PRESET_1985.as_ref(),
            Self::Data1987 => PRESET_1987.as_ref(),
            Self::Data1994 => PRESET_1994.as_ref(),
            Self::Data1995 => PRESET_1995.as_ref(),
            Self::Data1999 => PRESET_1999.as_ref(),
            Self::Evenly => PRESET_EVENLY.as_ref(),
            Self::Ilmen6 => PRESET_ILMEN6.as_ref(),
            Self::Ilmen8 => PRESET_ILMEN8.as_ref(),
            Self::Ilmen12 => PRESET_ILMEN12.as_ref(),
        }
    }
}

impl fmt::Display for GimfihiPreset {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for GimfihiPreset {
    type Err = GimfihiError;

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|preset| !preset.as_str().is_empty()) || ret.is_err())]
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        parse_preset(value)
    }
}

#[invariant(!language.is_empty())]
#[invariant(*weight >= GIMFIHI_MIN_WEIGHT && *weight <= GIMFIHI_MAX_WEIGHT)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PresetEntry {
    pub language: &'static str,
    pub weight: u16,
}

impl PresetEntry {
    #[requires(!language.is_empty())]
    #[requires(weight >= GIMFIHI_MIN_WEIGHT && weight <= GIMFIHI_MAX_WEIGHT)]
    #[ensures(true)]
    pub fn new(language: &'static str, weight: u16) -> Self {
        new!(PresetEntry {
            language: language,
            weight: weight,
        })
    }
}

#[requires(!entries.is_empty())]
#[ensures(!ret.is_empty())]
fn preset_entries(entries: &[PresetEntrySpec]) -> Box<[PresetEntry]> {
    entries
        .iter()
        .map(|(language, weight)| PresetEntry::new(language, *weight))
        .collect::<Vec<_>>()
        .into_boxed_slice()
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CollisionScope {
    All,
    Official,
    None,
}

#[invariant(::Classic => true)]
#[invariant(::Phonetic => true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GimfihiScorer {
    #[default]
    Classic,
    Phonetic,
}

impl GimfihiScorer {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Classic => "classic",
            Self::Phonetic => "phonetic",
        }
    }

    #[requires(true)]
    #[ensures(ret == (*self == Self::Classic))]
    fn is_classic(&self) -> bool {
        *self == Self::Classic
    }
}

impl CollisionScope {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::All => "all",
            Self::Official => "official",
            Self::None => "none",
        }
    }
}

impl Default for CollisionScope {
    #[requires(true)]
    #[ensures(ret == CollisionScope::All)]
    fn default() -> Self {
        Self::All
    }
}

impl fmt::Display for CollisionScope {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

impl FromStr for CollisionScope {
    type Err = GimfihiError;

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|scope| !scope.as_str().is_empty()) || ret.is_err())]
    fn from_str(value: &str) -> Result<Self, Self::Err> {
        parse_collision_scope(value)
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GimfihiSourceInput {
    pub language: String,
    pub explicit_weight: Option<u16>,
    pub word: String,
    #[serde(skip)]
    pub ipa: Option<String>,
}

impl GimfihiSourceInput {
    /// Build a source from already-structured fields, applying the same
    /// language/word normalization that [`parse_source_spec`] performs on the
    /// `LANG[:WEIGHT]:WORD` CLI spec. This lets callers that already have the
    /// pieces separated (e.g. the MCP tool layer) skip the spec-string round
    /// trip while staying consistent with the parsed form.
    #[requires(explicit_weight.is_none_or(source_weight_is_in_range))]
    #[ensures(ret.explicit_weight == explicit_weight)]
    pub fn from_fields(language: &str, word: &str, explicit_weight: Option<u16>) -> Self {
        Self {
            language: normalize_language(language),
            explicit_weight,
            word: normalize_source_word(word),
            ipa: None,
        }
    }

    /// Build a source from an IPA pronunciation, for callers (the MCP tool) that
    /// take IPA directly rather than via the `[IPA]` bracket convention. The IPA
    /// is transliterated to Lojban letters later, in [`resolve_sources`].
    #[requires(explicit_weight.is_none_or(source_weight_is_in_range))]
    #[ensures(ret.explicit_weight == explicit_weight)]
    pub fn from_ipa_fields(language: &str, ipa: &str, explicit_weight: Option<u16>) -> Self {
        Self {
            language: normalize_language(language),
            explicit_weight,
            word: normalize_source_word(&format!("[{ipa}]")),
            ipa: Some(ipa.trim().to_owned()),
        }
    }
}

/// A single source word after applying the same normalization and optional IPA
/// transliteration used by [`resolve_sources`].
#[invariant(!word.chars().any(char::is_whitespace))]
#[invariant(ipa.as_ref().is_none_or(|value| !value.trim().is_empty() && !word.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ResolvedSourceWord {
    pub word: String,
    pub ipa: Option<String>,
}

#[invariant(!language.is_empty())]
#[invariant(*weight >= GIMFIHI_MIN_WEIGHT && *weight <= GIMFIHI_MAX_WEIGHT)]
#[invariant(!word.is_empty())]
#[invariant(ipa.as_ref().is_none_or(|value| !value.trim().is_empty()))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ResolvedSource {
    pub language: String,
    pub weight: u16,
    pub word: String,
    #[serde(skip)]
    pub ipa: Option<String>,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GimfihiRequest {
    #[serde(default)]
    pub scorer: GimfihiScorer,
    #[serde(default)]
    pub phonetic_parameters: AlineParameters,
    pub preset: Option<GimfihiPreset>,
    pub sources: Vec<GimfihiSourceInput>,
    pub shapes: Vec<GismuShape>,
    pub all_letters: bool,
    pub check_collisions: CollisionScope,
    pub show_collisions: bool,
    pub require_free_short_rafsi: bool,
    /// How many of the best candidates to pass over before the ones that are
    /// wanted. With `count` this is a window into the ranking: a caller
    /// showing a later page asks for its own stretch, and the scorer builds
    /// the full detail of a candidate only for what the window holds.
    #[serde(default)]
    pub skip: usize,
    pub count: usize,
    pub highlight: Option<String>,
}

impl Default for GimfihiRequest {
    #[requires(true)]
    #[ensures(ret.count == GIMFIHI_DEFAULT_COUNT)]
    fn default() -> Self {
        Self {
            scorer: GimfihiScorer::Classic,
            phonetic_parameters: AlineParameters::default(),
            preset: None,
            sources: Vec::new(),
            shapes: default_shapes(),
            all_letters: false,
            check_collisions: CollisionScope::All,
            show_collisions: false,
            require_free_short_rafsi: false,
            skip: 0,
            count: GIMFIHI_DEFAULT_COUNT,
            highlight: None,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CollisionKind {
    Identical,
    FinalVowel,
    SimilarConsonant,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GismuCollision {
    pub kind: CollisionKind,
    pub existing_word: String,
    pub existing_word_type: WordType,
}

#[invariant(!language.is_empty())]
#[invariant(!word.is_empty())]
#[invariant(*weight >= GIMFIHI_MIN_WEIGHT && *weight <= GIMFIHI_MAX_WEIGHT)]
#[invariant(raw_score.is_finite() && *raw_score >= 0.0)]
#[invariant(weighted_score.is_finite() && *weighted_score >= 0.0)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct SourceScore {
    pub language: String,
    pub word: String,
    pub weight: u16,
    #[serde(serialize_with = "serialize_numeric_score")]
    pub raw_score: f64,
    pub weighted_score: f64,
}

#[requires(value.is_finite() && *value >= 0.0)]
#[ensures(ret.is_ok() || ret.is_err())]
fn serialize_numeric_score<S>(value: &f64, serializer: S) -> Result<S::Ok, S::Error>
where
    S: serde::Serializer,
{
    if value.fract() == 0.0 && *value <= u64::MAX as f64 {
        serializer.serialize_u64(*value as u64)
    } else {
        serializer.serialize_f64(*value)
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GimfihiCandidate {
    pub word: String,
    pub score: f64,
    pub source_scores: Vec<SourceScore>,
    pub collision: Option<GismuCollision>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rafsi: Option<Vec<RafsiCandidate>>,
    pub highlighted: bool,
}

impl GimfihiCandidate {
    #[requires(true)]
    #[ensures(true)]
    pub fn rafsi(&self) -> &[RafsiCandidate] {
        self.rafsi.as_deref().unwrap_or(&[])
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GimfihiOutput {
    #[serde(default, skip_serializing_if = "GimfihiScorer::is_classic")]
    pub scorer: GimfihiScorer,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub phonetic_parameters: Option<AlineParameters>,
    pub resolved_sources: Vec<ResolvedSource>,
    pub candidate_count: usize,
    pub filtered_count: usize,
    pub winner: Option<String>,
    pub highlighted_word: Option<String>,
    pub candidates: Vec<GimfihiCandidate>,
}

#[invariant(!word.is_empty() && score.is_finite())]
#[derive(Debug, Clone, PartialEq)]
struct ScoredGimfihiCandidate {
    word: String,
    score: f64,
    collision: Option<GismuCollision>,
    rafsi: Option<Vec<RafsiCandidate>>,
}

#[invariant(!candidate.word.is_empty() && candidate.score.is_finite())]
#[derive(Debug, Clone)]
struct ScoredCandidateHeapEntry {
    candidate: ScoredGimfihiCandidate,
}

impl PartialEq for ScoredCandidateHeapEntry {
    #[requires(true)]
    #[ensures(ret == (compare_scored_candidates(&self.candidate, &other.candidate).is_eq()))]
    fn eq(&self, other: &Self) -> bool {
        compare_scored_candidates(&self.candidate, &other.candidate).is_eq()
    }
}

impl Eq for ScoredCandidateHeapEntry {}

impl PartialOrd for ScoredCandidateHeapEntry {
    #[requires(true)]
    #[ensures(ret.is_some())]
    fn partial_cmp(&self, other: &Self) -> Option<std::cmp::Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ScoredCandidateHeapEntry {
    #[requires(true)]
    #[ensures(true)]
    fn cmp(&self, other: &Self) -> std::cmp::Ordering {
        compare_scored_candidates(&self.candidate, &other.candidate)
    }
}

#[invariant(::Classic { chars } => !chars.is_empty())]
#[invariant(::Phonetic { prepared, self_similarity } => prepared.target_count() == PHONETIC_TARGET_LETTERS.len() && self_similarity.is_finite() && *self_similarity > 0.0)]
#[derive(Debug)]
enum PreparedScoringKind {
    Classic {
        chars: Vec<char>,
    },
    Phonetic {
        prepared: PreparedAlineSource,
        self_similarity: f64,
    },
}

#[invariant(targets.target_count() == PHONETIC_TARGET_LETTERS.len())]
#[derive(Debug)]
struct PreparedGimfihiPhoneticScorer {
    scorer: AlineScorer,
    targets: PreparedAlineTargetInventory,
}

#[requires(true)]
#[ensures(ret.targets.target_count() == PHONETIC_TARGET_LETTERS.len())]
fn prepare_gimfihi_phonetic_scorer(parameters: AlineParameters) -> PreparedGimfihiPhoneticScorer {
    let scorer = AlineScorer::new(parameters);
    let target_ids = PHONETIC_TARGET_LETTERS.map(|letter| {
        lojban_gismu_letter_to_pronunciation_target(letter)
            .expect("the fixed phonetic inventory contains only Lojban targets")
    });
    let targets = scorer.prepare_target_inventory(&target_ids);
    new!(PreparedGimfihiPhoneticScorer { scorer, targets })
}

#[invariant(!source.word.is_empty())]
#[derive(Debug)]
struct PreparedSource<'source> {
    source: &'source ResolvedSource,
    data: PreparedScoringKind,
}

#[invariant(true)]
#[derive(Debug, Default)]
struct GismuScoreScratch {
    candidate_chars: Vec<char>,
    candidate_targets: Vec<usize>,
    lcs: LcsScratch,
    aline: AlineSimilarityScratch,
}

#[invariant(true)]
#[derive(Debug, Default)]
struct LcsScratch {
    previous: Vec<usize>,
    current: Vec<usize>,
}

#[invariant(::UnknownPreset { .. } => true)]
#[invariant(::UnknownShape { .. } => true)]
#[invariant(::UnknownCollisionScope { .. } => true)]
#[invariant(::InvalidSourceSpec { .. } => true)]
#[invariant(::InvalidSourceLanguage { .. } => true)]
#[invariant(::InvalidWeight { .. } => true)]
#[invariant(::MissingPresetLanguage { .. } => true)]
#[invariant(::ExtraPresetLanguage { .. } => true)]
#[invariant(::DuplicateSourceLanguage { .. } => true)]
#[invariant(::MissingExplicitWeight { .. } => true)]
#[invariant(::InvalidSourceWord { .. } => true)]
#[invariant(::InvalidIpa { .. } => true)]
#[invariant(::Phonetic { .. } => true)]
#[invariant(::Interrupted => true)]
#[derive(Debug, Error, Clone, PartialEq)]
pub enum GimfihiError {
    #[error("unknown gimfi'i preset `{value}`")]
    UnknownPreset { value: String },
    #[error("unknown gismu shape `{value}`")]
    UnknownShape { value: String },
    #[error("unknown collision checking mode `{value}`")]
    UnknownCollisionScope { value: String },
    #[error("invalid --source `{spec}`: {message}")]
    InvalidSourceSpec { spec: String, message: String },
    #[error(
        "Invalid source language {language:?}. Use a nonempty code without spaces, such as old-english."
    )]
    InvalidSourceLanguage { language: String },
    #[error("source weight must be an integer from 1 to 999, got `{value}`")]
    InvalidWeight { value: String },
    #[error("preset source language `{language}` is missing")]
    MissingPresetLanguage { language: String },
    #[error("source language `{language}` is not in the selected preset")]
    ExtraPresetLanguage { language: String },
    #[error("source language `{language}` appears more than once")]
    DuplicateSourceLanguage { language: String },
    #[error("source language `{language}` needs an explicit weight without --preset")]
    MissingExplicitWeight { language: String },
    #[error(
        "source word `{word}` for `{language}` must be non-empty Lojbanized text using only gismu-scoring letters"
    )]
    InvalidSourceWord { language: String, word: String },
    #[error("invalid IPA source `{ipa}`: {reason}")]
    InvalidIpa { ipa: String, reason: String },
    #[error("phonetic scoring failed: {message}")]
    Phonetic { message: String },
    #[error("computation interrupted")]
    Interrupted,
    #[error("at least one source is required")]
    NoSources,
    #[error("at least one shape is required")]
    NoShapes,
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn default_shapes() -> Vec<GismuShape> {
    vec![GismuShape::Ccvcv, GismuShape::Cvccv]
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn all_presets() -> &'static [GimfihiPreset] {
    &[
        GimfihiPreset::Data1985,
        GimfihiPreset::Data1987,
        GimfihiPreset::Data1994,
        GimfihiPreset::Data1995,
        GimfihiPreset::Data1999,
        GimfihiPreset::Evenly,
        GimfihiPreset::Ilmen6,
        GimfihiPreset::Ilmen8,
        GimfihiPreset::Ilmen12,
    ]
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn preset_language_suggestions() -> Vec<String> {
    let mut languages = BTreeSet::new();
    for preset in all_presets() {
        for entry in preset.entries() {
            languages.insert(entry.language.to_owned());
        }
    }
    languages.into_iter().collect()
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|preset| !preset.as_str().is_empty()) || ret.is_err())]
pub fn parse_preset(value: &str) -> Result<GimfihiPreset, GimfihiError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "1985" => Ok(GimfihiPreset::Data1985),
        "1987" => Ok(GimfihiPreset::Data1987),
        "1994" => Ok(GimfihiPreset::Data1994),
        "1995" => Ok(GimfihiPreset::Data1995),
        "1999" => Ok(GimfihiPreset::Data1999),
        "evenly" => Ok(GimfihiPreset::Evenly),
        "ilmen6" => Ok(GimfihiPreset::Ilmen6),
        "ilmen8" => Ok(GimfihiPreset::Ilmen8),
        "ilmen12" => Ok(GimfihiPreset::Ilmen12),
        _ => Err(GimfihiError::UnknownPreset {
            value: value.to_owned(),
        }),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|shape| !shape.as_str().is_empty()) || ret.is_err())]
pub fn parse_shape(value: &str) -> Result<GismuShape, GimfihiError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "ccvcv" => Ok(GismuShape::Ccvcv),
        "cvccv" => Ok(GismuShape::Cvccv),
        _ => Err(GimfihiError::UnknownShape {
            value: value.to_owned(),
        }),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|scope| !scope.as_str().is_empty()) || ret.is_err())]
pub fn parse_collision_scope(value: &str) -> Result<CollisionScope, GimfihiError> {
    match value.trim().to_ascii_lowercase().as_str() {
        "all" => Ok(CollisionScope::All),
        "official" => Ok(CollisionScope::Official),
        "none" => Ok(CollisionScope::None),
        _ => Err(GimfihiError::UnknownCollisionScope {
            value: value.to_owned(),
        }),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|source| source_language_is_usable(&source.language)) || ret.is_err())]
pub fn parse_source_spec(spec: &str) -> Result<GimfihiSourceInput, GimfihiError> {
    let parts = spec.split(':').collect::<Vec<_>>();
    match parts.as_slice() {
        [language, word] => {
            let language = normalized_source_language(language)?;
            Ok(parsed_source_spec(language, None, word))
        }
        [language, weight, word] => {
            // A missing or spaced code is reported before a bad weight, so
            // the two failures keep the field order of the spec.
            let language = normalized_source_language(language)?;
            let explicit_weight = if weight.is_empty() {
                None
            } else {
                Some(parse_weight(weight)?)
            };
            Ok(parsed_source_spec(language, explicit_weight, word))
        }
        _ => Err(GimfihiError::InvalidSourceSpec {
            spec: spec.to_owned(),
            message: "expected LANG:WORD or LANG:WEIGHT:WORD".to_owned(),
        }),
    }
}

#[requires(source_language_is_usable(&language))]
#[ensures(source_language_is_usable(&ret.language))]
#[ensures(ret.explicit_weight == explicit_weight)]
#[ensures(ret.ipa.is_none())]
fn parsed_source_spec(
    language: String,
    explicit_weight: Option<u16>,
    word: &str,
) -> GimfihiSourceInput {
    GimfihiSourceInput {
        language,
        explicit_weight,
        word: normalize_source_word(word),
        ipa: None,
    }
}

#[requires(true)]
#[ensures(ret == (GIMFIHI_MIN_WEIGHT..=GIMFIHI_MAX_WEIGHT).contains(&weight))]
fn source_weight_is_in_range(weight: u16) -> bool {
    (GIMFIHI_MIN_WEIGHT..=GIMFIHI_MAX_WEIGHT).contains(&weight)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|weight| source_weight_is_in_range(*weight)) || ret.is_err())]
pub fn parse_weight(value: &str) -> Result<u16, GimfihiError> {
    let Ok(weight) = value.parse::<u16>() else {
        return Err(GimfihiError::InvalidWeight {
            value: value.to_owned(),
        });
    };
    if source_weight_is_in_range(weight) {
        Ok(weight)
    } else {
        Err(GimfihiError::InvalidWeight {
            value: value.to_owned(),
        })
    }
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn compose_gismu(
    dictionary: &Dictionary<'_>,
    request: &GimfihiRequest,
    cancellation: &CancellationToken,
) -> Result<GimfihiOutput, GimfihiError> {
    let resolved_sources = resolve_sources(request.preset, &request.sources)?;
    if request.shapes.is_empty() {
        return Err(GimfihiError::NoShapes);
    }
    let shapes = unique_shapes(&request.shapes);
    let phonetic_scorer = (request.scorer == GimfihiScorer::Phonetic)
        .then(|| prepare_gimfihi_phonetic_scorer(request.phonetic_parameters.clone()));
    let prepared_sources =
        prepare_scoring_sources(&resolved_sources, request.scorer, phonetic_scorer.as_ref())?;
    let collision_index = CollisionIndex::from_dictionary(dictionary, request.check_collisions);
    let mut scratch = GismuScoreScratch::default();
    let requested_highlight = request
        .highlight
        .as_ref()
        .map(|value| normalize_gismu(value))
        .filter(|value| !value.is_empty());
    // One answer holds at most `GIMFIHI_MAX_COUNT` candidates, as it always
    // has. The heap holds the end of the window on top of that: the
    // candidates passed over still have to be ranked to know which they are,
    // but each is a word and a score, and only the window becomes a full
    // candidate below. The heap can never hold more than the candidates that
    // pass the filters, whatever window is asked for.
    let wanted = request.count.min(GIMFIHI_MAX_COUNT);
    let retained_count = request.skip.saturating_add(wanted);
    let mut candidate_count = 0;
    let mut filtered_count = 0;
    let mut winner: Option<ScoredGimfihiCandidate> = None;
    let mut requested_highlight_candidate = None;
    let mut retained = BinaryHeap::with_capacity(wanted.saturating_add(1));
    if cancellation.is_cancelled_entry() {
        return Err(GimfihiError::Interrupted);
    }
    {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "gimfihi.compose",
        ));
        for word in generate_candidates(
            &resolved_sources,
            &shapes,
            request.all_letters || request.scorer == GimfihiScorer::Phonetic,
        ) {
            // `valid_gismu_candidate` loads this token. A load before that call
            // only skips one segmentation after the flag is already set.
            if !valid_gismu_candidate(&word, cancellation) {
                // A rejected shape is "not a gismu" only while the flag is clear.
                // Segmentation reports a set flag the same way it reports a bad word.
                if cancellation.is_cancelled() {
                    return Err(GimfihiError::Interrupted);
                }
                continue;
            }
            candidate_count += 1;
            let candidate = score_candidate_for_ranking_with_scratch(
                dictionary,
                &collision_index,
                &prepared_sources,
                word,
                request.require_free_short_rafsi,
                phonetic_scorer.as_ref(),
                &mut scratch,
            );
            if !scored_candidate_passes_filters(&candidate, request) {
                continue;
            }
            filtered_count += 1;
            // The short rafsi were worked out to test the free-rafsi filter, and
            // that is all they were for: through the ranking a candidate is a
            // word and a score, so they are dropped here and worked out again for
            // the window's own candidates when those are built.
            let candidate = candidate.with_data(data! { rafsi: None });
            if candidate.collision.is_none()
                && winner
                    .as_ref()
                    .is_none_or(|current| compare_scored_candidates(&candidate, current).is_lt())
            {
                winner = Some(candidate.clone());
            }
            if requested_highlight
                .as_ref()
                .is_some_and(|word| word == &candidate.word)
            {
                requested_highlight_candidate = Some(candidate.clone());
            }
            if retained_count > 0 {
                retain_top_candidate(&mut retained, candidate, retained_count);
            }
        }
    }
    // The last candidate can set the flag inside its own check. The words
    // kept so far are not a result until this load says the flag is clear.
    if cancellation.is_cancelled_exit() {
        return Err(GimfihiError::Interrupted);
    }
    let winner_word = winner.as_ref().map(|candidate| candidate.word.clone());
    let highlighted_word = requested_highlight
        .as_ref()
        .filter(|word| {
            requested_highlight_candidate
                .as_ref()
                .is_some_and(|candidate| &candidate.word == *word)
        })
        .cloned()
        .or_else(|| winner_word.clone());
    let mut displayed = retained
        .into_iter()
        .map(|entry| entry.into_data().candidate)
        .collect::<Vec<_>>();
    displayed.sort_by(compare_scored_candidates);
    // Everything above ranks words and scores; from here the candidates are
    // built in full, so only the window pays for that.
    let mut displayed = displayed
        .into_iter()
        .skip(request.skip)
        .take(wanted)
        .collect::<Vec<_>>();
    // The highlighted word rides with the first window, where a reader who
    // did not ask for a later one sees it.
    if let Some(highlighted_word) = &highlighted_word
        && request.skip == 0
        && !displayed
            .iter()
            .any(|candidate| &candidate.word == highlighted_word)
        && let Some(candidate) = requested_highlight_candidate
            .filter(|candidate| &candidate.word == highlighted_word)
            .or_else(|| winner.filter(|candidate| &candidate.word == highlighted_word))
    {
        displayed.push(candidate);
    }
    let mut detail_scratch = GismuScoreScratch::default();
    let displayed = displayed
        .into_iter()
        .map(|candidate| {
            materialize_candidate_details(
                dictionary,
                &prepared_sources,
                candidate,
                highlighted_word.as_deref(),
                phonetic_scorer.as_ref(),
                &mut detail_scratch,
            )
        })
        .collect::<Vec<_>>();
    Ok(GimfihiOutput {
        scorer: request.scorer,
        phonetic_parameters: (request.scorer == GimfihiScorer::Phonetic
            && request.phonetic_parameters != AlineParameters::default())
        .then(|| request.phonetic_parameters.clone()),
        resolved_sources,
        candidate_count,
        filtered_count,
        winner: winner_word,
        highlighted_word,
        candidates: displayed,
    })
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|sources| !sources.is_empty()) || ret.is_err())]
pub fn resolve_sources(
    preset: Option<GimfihiPreset>,
    sources: &[GimfihiSourceInput],
) -> Result<Vec<ResolvedSource>, GimfihiError> {
    if sources.is_empty() {
        return Err(GimfihiError::NoSources);
    }
    // Language and a supplied weight come first. A row such as language
    // `a b` with word `[` is a language error, not an IPA error.
    for source in sources {
        let _language = normalized_source_language(&source.language)?;
        if let Some(weight) = source.explicit_weight
            && !source_weight_is_in_range(weight)
        {
            return Err(GimfihiError::InvalidWeight {
                value: weight.to_string(),
            });
        }
    }
    // Transliterate any `[IPA]` words to Lojban letters before the remaining
    // checks, so every step downstream sees plain gismu-scoring letters.
    let prepared = sources
        .iter()
        .map(prepare_source_word)
        .collect::<Result<Vec<_>, _>>()?;
    validate_unique_languages(&prepared)?;
    for source in &prepared {
        validate_source_word(source)?;
    }
    match preset {
        Some(preset) => resolve_preset_sources(preset, &prepared),
        None => resolve_custom_sources(&prepared),
    }
}

/// Resolve one editable source word without requiring a complete gimfi'i
/// request. Plain Lojban-letter input is normalized and passed through, while a
/// bracketed IPA input is transliterated to its Lojban scoring form.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|resolved| !resolved.word.chars().any(char::is_whitespace)) || ret.is_err())]
pub fn resolve_source_word(word: &str) -> Result<ResolvedSourceWord, GimfihiError> {
    let word = normalize_source_word(word);
    match extract_bracketed_ipa(&word)? {
        Some(ipa) => {
            let word = transliterate_ipa_to_lojban(&ipa)?;
            Ok(new!(ResolvedSourceWord {
                word,
                ipa: Some(ipa),
            }))
        }
        None => Ok(new!(ResolvedSourceWord { word, ipa: None })),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|prepared| prepared.explicit_weight == source.explicit_weight) || ret.is_err())]
#[expensive_ensures(ret.as_ref().is_ok_and(|prepared| prepared.language == normalize_language(&source.language)) || ret.is_err())]
pub fn prepare_source_word(
    source: &GimfihiSourceInput,
) -> Result<GimfihiSourceInput, GimfihiError> {
    let data!(ResolvedSourceWord { word, ipa }) = resolve_source_word(&source.word)?.into_data();
    Ok(GimfihiSourceInput {
        language: normalize_language(&source.language),
        explicit_weight: source.explicit_weight,
        word,
        ipa,
    })
}

/// Extract the IPA inside `[ ... ]`, mirroring the sound-search bracket
/// convention; `Ok(None)` means the word is already plain Lojban letters.
#[requires(true)]
#[ensures(true)]
fn extract_bracketed_ipa(word: &str) -> Result<Option<String>, GimfihiError> {
    let trimmed = word.trim();
    let invalid = |reason: &str| GimfihiError::InvalidIpa {
        ipa: word.to_owned(),
        reason: reason.to_owned(),
    };
    match (trimmed.starts_with('['), trimmed.ends_with(']')) {
        (true, true) => {
            let inner = trimmed[1..trimmed.len() - 1].trim();
            if inner.is_empty() {
                Err(invalid("bracketed IPA must not be empty"))
            } else if inner.contains('[') || inner.contains(']') {
                Err(invalid(
                    "use one `[ ... ]` pair around the whole IPA transcription",
                ))
            } else {
                Ok(Some(inner.to_owned()))
            }
        }
        (true, false) => Err(invalid("IPA starts with `[` but does not end with `]`")),
        (false, true) => Err(invalid("IPA ends with `]` but does not start with `[`")),
        (false, false) => Ok(None),
    }
}

#[requires(sources.iter().all(|source| source_language_is_usable(&source.language)))]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn validate_unique_languages(sources: &[GimfihiSourceInput]) -> Result<(), GimfihiError> {
    let mut seen = BTreeSet::new();
    for source in sources {
        // The prepared row already stores the normalized code.
        if !seen.insert(source.language.clone()) {
            return Err(GimfihiError::DuplicateSourceLanguage {
                language: source.language.clone(),
            });
        }
    }
    Ok(())
}

#[requires(source_language_is_usable(&source.language))]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn validate_source_word(source: &GimfihiSourceInput) -> Result<(), GimfihiError> {
    let word = normalize_source_word(&source.word);
    if word.is_empty() || !word.chars().all(is_valid_source_word_char) {
        return Err(GimfihiError::InvalidSourceWord {
            language: source.language.clone(),
            word,
        });
    }
    Ok(())
}

#[requires(sources.iter().all(|source| source_language_is_usable(&source.language) && source.explicit_weight.is_none_or(source_weight_is_in_range)))]
#[ensures(ret.as_ref().is_ok_and(|sources| !sources.is_empty()) || ret.is_err())]
fn resolve_preset_sources(
    preset: GimfihiPreset,
    sources: &[GimfihiSourceInput],
) -> Result<Vec<ResolvedSource>, GimfihiError> {
    let source_by_language = sources
        .iter()
        .map(|source| (source.language.clone(), source))
        .collect::<BTreeMap<_, _>>();
    for language in source_by_language.keys() {
        if preset.source_weight(language).is_none() {
            return Err(GimfihiError::ExtraPresetLanguage {
                language: language.clone(),
            });
        }
    }
    let mut resolved = Vec::new();
    for entry in preset.entries() {
        let Some(source) = source_by_language.get(entry.language) else {
            return Err(GimfihiError::MissingPresetLanguage {
                language: entry.language.to_owned(),
            });
        };
        resolved.push(new!(ResolvedSource {
            language: entry.language.to_owned(),
            weight: source.explicit_weight.unwrap_or(entry.weight),
            word: normalize_source_word(&source.word),
            ipa: source.ipa.clone(),
        }));
    }
    Ok(resolved)
}

#[requires(!sources.is_empty())]
#[requires(sources.iter().all(|source| source_language_is_usable(&source.language) && source.explicit_weight.is_none_or(source_weight_is_in_range)))]
#[ensures(ret.as_ref().is_ok_and(|resolved| resolved.len() == sources.len()) || ret.is_err())]
fn resolve_custom_sources(
    sources: &[GimfihiSourceInput],
) -> Result<Vec<ResolvedSource>, GimfihiError> {
    let mut resolved = Vec::new();
    for source in sources {
        let language = source.language.clone();
        let Some(weight) = source.explicit_weight else {
            return Err(GimfihiError::MissingExplicitWeight { language });
        };
        resolved.push(new!(ResolvedSource {
            language,
            weight,
            word: normalize_source_word(&source.word),
            ipa: source.ipa.clone(),
        }));
    }
    Ok(resolved)
}

#[requires(true)]
#[ensures(true)]
fn is_valid_source_word_char(value: char) -> bool {
    is_consonant(value) || is_vowel(value)
}

#[requires(true)]
#[ensures(true)]
pub fn unique_shapes(shapes: &[GismuShape]) -> Vec<GismuShape> {
    let mut output = Vec::new();
    for shape in shapes {
        if !output.contains(shape) {
            output.push(*shape);
        }
    }
    output
}

#[requires(!sources.is_empty())]
#[requires(!shapes.is_empty())]
#[ensures(true)]
fn generate_candidates(
    sources: &[ResolvedSource],
    shapes: &[GismuShape],
    all_letters: bool,
) -> Vec<String> {
    let (consonants, vowels) = candidate_inventory(sources, all_letters);
    if consonants.is_empty() || vowels.is_empty() {
        return Vec::new();
    }
    let mut candidates = Vec::new();
    for shape in shapes {
        append_shape_candidates(*shape, &consonants, &vowels, &mut candidates);
    }
    candidates.sort();
    candidates.dedup();
    candidates
}

#[requires(!sources.is_empty())]
#[ensures(ret.0.iter().all(|value| is_consonant(*value)))]
#[ensures(ret.1.iter().all(|value| is_vowel(*value)))]
fn candidate_inventory(sources: &[ResolvedSource], all_letters: bool) -> (Vec<char>, Vec<char>) {
    if all_letters {
        return (CONSONANTS.to_vec(), VOWELS.to_vec());
    }
    let mut consonants = BTreeSet::new();
    let mut vowels = BTreeSet::new();
    for source in sources {
        for value in source.word.chars() {
            if is_consonant(value) {
                consonants.insert(value);
            } else if is_vowel(value) {
                vowels.insert(value);
            }
        }
    }
    (
        consonants.into_iter().collect(),
        vowels.into_iter().collect(),
    )
}

#[requires(!consonants.is_empty())]
#[requires(!vowels.is_empty())]
#[ensures(true)]
fn append_shape_candidates(
    shape: GismuShape,
    consonants: &[char],
    vowels: &[char],
    candidates: &mut Vec<String>,
) {
    match shape {
        GismuShape::Ccvcv => {
            for c0 in consonants {
                for c1 in consonants {
                    if consonant_pair_class(*c0, *c1) != Some(ConsonantPairClass::Initial) {
                        continue;
                    }
                    for v2 in vowels {
                        for c3 in consonants {
                            for v4 in vowels {
                                candidates.push(format!("{c0}{c1}{v2}{c3}{v4}"));
                            }
                        }
                    }
                }
            }
        }
        GismuShape::Cvccv => {
            for c0 in consonants {
                for v1 in vowels {
                    for c2 in consonants {
                        for c3 in consonants {
                            if !consonant_pair_class(*c2, *c3)
                                .is_some_and(ConsonantPairClass::is_permissible)
                            {
                                continue;
                            }
                            for v4 in vowels {
                                candidates.push(format!("{c0}{v1}{c2}{c3}{v4}"));
                            }
                        }
                    }
                }
            }
        }
    }
}

#[requires(!word.is_empty())]
#[ensures(ret -> word.len() == 5)]
fn valid_gismu_candidate(word: &str, cancellation: &CancellationToken) -> bool {
    if word.len() != 5 {
        return false;
    }
    let options = MorphologyOptions::default().with_cancellation(cancellation);
    let Ok(words) = segment_words_with_modifiers_with_options_and_source_id(word, &options, None)
    else {
        return false;
    };
    let [word_like] = words.as_slice() else {
        return false;
    };
    let Some(parsed) = word_like.bare_word() else {
        return false;
    };
    parsed.kind() == WordKind::Gismu && rendered_phonemes_without_marks(parsed) == word
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn rendered_phonemes_without_marks(word: &jbotci_morphology::Word) -> String {
    word.phonemes().render(PhonemeRenderOptions {
        mark_stress: StressMark::None,
        mark_glides: GlideMark::None,
    })
}

#[requires(!sources.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|prepared| prepared.len() == sources.len()) || ret.is_err())]
fn prepare_scoring_sources<'source>(
    sources: &'source [ResolvedSource],
    scorer: GimfihiScorer,
    phonetic_scorer: Option<&PreparedGimfihiPhoneticScorer>,
) -> Result<Vec<PreparedSource<'source>>, GimfihiError> {
    let mut aline_scratch = AlineSimilarityScratch::default();
    sources
        .iter()
        .map(|source| {
            let data = match scorer {
                GimfihiScorer::Classic => new!(PreparedScoringKind::Classic {
                    chars: source.word.chars().collect(),
                }),
                GimfihiScorer::Phonetic => {
                    let Some(phonetic_scorer) = phonetic_scorer else {
                        return Err(GimfihiError::Phonetic {
                            message: "phonetic scorer was not prepared".to_owned(),
                        });
                    };
                    let segments = source_ipa_segments(source)?;
                    let self_similarity = phonetic_scorer
                        .scorer
                        .self_similarity_with_scratch(&segments, &mut aline_scratch);
                    let prepared = phonetic_scorer
                        .scorer
                        .prepare_target_source(&phonetic_scorer.targets, &segments);
                    new!(PreparedScoringKind::Phonetic {
                        prepared,
                        self_similarity,
                    })
                }
            };
            Ok(new!(PreparedSource { source, data }))
        })
        .collect()
}

#[requires(!source.word.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|segments| !segments.is_empty()) || ret.is_err())]
fn source_ipa_segments(source: &ResolvedSource) -> Result<Vec<IpaSegmentId>, GimfihiError> {
    if let Some(ipa) = &source.ipa {
        // Deliberately unlike the classic transliterator, ALINE accepts bare ə:
        // it is featurally scorable, and vlacku sound search uses this tokenizer
        // directly. Classic rejection still forces stage 1 to choose a full
        // vowel for Lojban-letter transliteration.
        return tokenize_ipa_text(ipa)
            .map(|sequence| sequence.segments().to_vec())
            .map_err(|error| GimfihiError::InvalidIpa {
                ipa: ipa.clone(),
                reason: error.to_string(),
            });
    }
    source
        .word
        .chars()
        .map(|letter| {
            lojban_gismu_letter_to_ipa_segment(letter).ok_or_else(|| GimfihiError::Phonetic {
                message: format!("source letter `{letter}` has no Lojban IPA segment"),
            })
        })
        .collect()
}

#[requires(!word.is_empty())]
#[requires(!sources.is_empty())]
#[ensures(!ret.word.is_empty())]
fn score_candidate_for_ranking_with_scratch(
    dictionary: &Dictionary<'_>,
    collision_index: &CollisionIndex,
    sources: &[PreparedSource<'_>],
    word: String,
    include_rafsi: bool,
    phonetic_scorer: Option<&PreparedGimfihiPhoneticScorer>,
    scratch: &mut GismuScoreScratch,
) -> ScoredGimfihiCandidate {
    let candidate_self = prepare_candidate_for_scoring(&word, phonetic_scorer, scratch);
    let score = sources
        .iter()
        .map(|source| score_source_value(candidate_self, source, phonetic_scorer, scratch))
        .sum::<f64>();
    let collision = collision_index.find(&word);
    let rafsi = include_rafsi.then(|| dictionary.short_rafsi_candidates(&word));
    new!(ScoredGimfihiCandidate {
        word,
        score,
        collision,
        rafsi,
    })
}

#[requires(!candidate.word.is_empty())]
#[requires(!sources.is_empty())]
#[ensures(!ret.word.is_empty())]
fn materialize_candidate_details(
    dictionary: &Dictionary<'_>,
    sources: &[PreparedSource<'_>],
    candidate: ScoredGimfihiCandidate,
    highlighted_word: Option<&str>,
    phonetic_scorer: Option<&PreparedGimfihiPhoneticScorer>,
    scratch: &mut GismuScoreScratch,
) -> GimfihiCandidate {
    let candidate_self = prepare_candidate_for_scoring(&candidate.word, phonetic_scorer, scratch);
    let source_scores = sources
        .iter()
        .map(|source| materialize_source_score(candidate_self, source, phonetic_scorer, scratch))
        .collect::<Vec<_>>();
    let candidate = candidate.into_data();
    let word = candidate.word;
    let rafsi = candidate
        .rafsi
        .unwrap_or_else(|| dictionary.short_rafsi_candidates(&word));
    GimfihiCandidate {
        highlighted: highlighted_word.is_some_and(|highlighted| highlighted == word.as_str()),
        word,
        score: candidate.score,
        source_scores,
        collision: candidate.collision,
        rafsi: Some(rafsi),
    }
}

#[requires(!word.is_empty())]
#[ensures(ret.is_finite() && ret >= 0.0)]
fn prepare_candidate_for_scoring(
    word: &str,
    phonetic_scorer: Option<&PreparedGimfihiPhoneticScorer>,
    scratch: &mut GismuScoreScratch,
) -> f64 {
    match phonetic_scorer {
        None => {
            scratch.candidate_chars.clear();
            scratch.candidate_chars.extend(word.chars());
            0.0
        }
        Some(scorer) => {
            scratch.candidate_targets.clear();
            let needs_candidate_self =
                scorer.scorer.parameters().normalizer != AlineNormalizer::SourceSide;
            for letter in word.chars() {
                let target_index = phonetic_target_index(letter)
                    .expect("validated gismu letters are scoring targets");
                scratch.candidate_targets.push(target_index);
            }
            if needs_candidate_self {
                scorer
                    .targets
                    .self_similarity_with_scratch(&scratch.candidate_targets, &mut scratch.aline)
            } else {
                // Source-side normalization ignores this argument. Keeping the
                // exact positive identity avoids candidate self-alignment in
                // the hot loop while satisfying `AlineScorer::normalize`.
                1.0
            }
        }
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|index| index < PHONETIC_TARGET_LETTERS.len() && PHONETIC_TARGET_LETTERS[index] == letter))]
fn phonetic_target_index(letter: char) -> Option<usize> {
    PHONETIC_TARGET_LETTERS
        .iter()
        .position(|target| *target == letter)
}

#[requires(candidate_self.is_finite() && candidate_self >= 0.0)]
#[requires(!source.source.word.is_empty())]
#[ensures(ret.is_finite() && ret >= 0.0)]
fn score_source_value(
    candidate_self: f64,
    source: &PreparedSource<'_>,
    phonetic_scorer: Option<&PreparedGimfihiPhoneticScorer>,
    scratch: &mut GismuScoreScratch,
) -> f64 {
    let scaled_weight = f64::from(source.source.weight) / GIMFIHI_WEIGHT_SCALE;
    match source.data.as_data() {
        data!(PreparedScoringKind::Classic { chars }) => {
            let raw_score =
                gismu_match_score_chars(&scratch.candidate_chars, chars, &mut scratch.lcs);
            raw_score as f64 / chars.len() as f64 * scaled_weight
        }
        data!(PreparedScoringKind::Phonetic {
            prepared,
            self_similarity,
        }) => {
            let scorer = phonetic_scorer.expect("phonetic sources have a phonetic scorer");
            let raw = prepared
                .raw_similarity_with_scratch(&scratch.candidate_targets, &mut scratch.aline);
            scorer
                .scorer
                .normalize(raw, candidate_self, *self_similarity)
                * scaled_weight
        }
    }
}

#[requires(candidate_self.is_finite() && candidate_self >= 0.0)]
#[requires(!source.source.word.is_empty())]
#[ensures(ret.weight == source.source.weight)]
fn materialize_source_score(
    candidate_self: f64,
    source: &PreparedSource<'_>,
    phonetic_scorer: Option<&PreparedGimfihiPhoneticScorer>,
    scratch: &mut GismuScoreScratch,
) -> SourceScore {
    let scaled_weight = f64::from(source.source.weight) / GIMFIHI_WEIGHT_SCALE;
    let raw_score = match source.data.as_data() {
        data!(PreparedScoringKind::Classic { chars }) => {
            gismu_match_score_chars(&scratch.candidate_chars, chars, &mut scratch.lcs) as f64
        }
        data!(PreparedScoringKind::Phonetic {
            prepared,
            self_similarity,
        }) => {
            let scorer = phonetic_scorer.expect("phonetic sources have a phonetic scorer");
            let raw = prepared
                .raw_similarity_with_scratch(&scratch.candidate_targets, &mut scratch.aline);
            scorer
                .scorer
                .normalize(raw, candidate_self, *self_similarity)
        }
    };
    let weighted_score = match source.data.as_data() {
        data!(PreparedScoringKind::Classic { chars }) => {
            raw_score / chars.len() as f64 * scaled_weight
        }
        data!(PreparedScoringKind::Phonetic { .. }) => raw_score * scaled_weight,
    };
    new!(SourceScore {
        language: source.source.language.clone(),
        word: source.source.word.clone(),
        weight: source.source.weight,
        raw_score,
        weighted_score,
    })
}

#[requires(!candidate.is_empty())]
#[requires(!source.is_empty())]
#[ensures(ret <= candidate.chars().count())]
pub fn gismu_match_score(candidate: &str, source: &str) -> usize {
    let candidate_chars = candidate.chars().collect::<Vec<_>>();
    let source_chars = source.chars().collect::<Vec<_>>();
    let mut scratch = LcsScratch::default();
    gismu_match_score_chars(&candidate_chars, &source_chars, &mut scratch)
}

#[requires(!candidate_chars.is_empty())]
#[requires(!source_chars.is_empty())]
#[ensures(ret <= candidate_chars.len())]
fn gismu_match_score_chars(
    candidate_chars: &[char],
    source_chars: &[char],
    scratch: &mut LcsScratch,
) -> usize {
    let lcs = longest_common_subsequence_len_chars(candidate_chars, source_chars, scratch);
    if lcs >= 3 {
        return lcs;
    }
    if lcs != 2 {
        return 0;
    }
    if has_valid_two_letter_match_chars(candidate_chars, source_chars) {
        2
    } else {
        0
    }
}

#[requires(true)]
#[ensures(ret <= left.len().min(right.len()))]
fn longest_common_subsequence_len_chars(
    left: &[char],
    right: &[char],
    scratch: &mut LcsScratch,
) -> usize {
    scratch.previous.clear();
    scratch.current.clear();
    scratch.previous.resize(right.len() + 1, 0);
    scratch.current.resize(right.len() + 1, 0);
    for left_ch in left {
        for (right_index, right_ch) in right.iter().enumerate() {
            scratch.current[right_index + 1] = if *left_ch == *right_ch {
                scratch.previous[right_index] + 1
            } else {
                scratch.previous[right_index + 1].max(scratch.current[right_index])
            };
        }
        std::mem::swap(&mut scratch.previous, &mut scratch.current);
        scratch.current.fill(0);
    }
    scratch.previous[right.len()]
}

#[requires(true)]
#[ensures(true)]
fn has_valid_two_letter_match_chars(candidate_chars: &[char], source_chars: &[char]) -> bool {
    for left_candidate in 0..candidate_chars.len() {
        for right_candidate in left_candidate + 1..candidate_chars.len() {
            let candidate_gap = right_candidate - left_candidate;
            if !matches!(candidate_gap, 1 | 2) {
                continue;
            }
            for left_source in 0..source_chars.len() {
                for right_source in left_source + 1..source_chars.len() {
                    let source_gap = right_source - left_source;
                    if source_gap == candidate_gap
                        && candidate_chars[left_candidate] == source_chars[left_source]
                        && candidate_chars[right_candidate] == source_chars[right_source]
                    {
                        return true;
                    }
                }
            }
        }
    }
    false
}

#[invariant(
    collisions
        .iter()
        .all(|(candidate, collision)| !candidate.is_empty() && !collision.existing_word.is_empty())
)]
struct CollisionIndex {
    collisions: BTreeMap<String, GismuCollision>,
}

impl CollisionIndex {
    #[requires(true)]
    #[ensures(scope != CollisionScope::None || ret.collisions.is_empty())]
    fn from_dictionary(dictionary: &Dictionary<'_>, scope: CollisionScope) -> Self {
        let mut collisions = BTreeMap::new();
        if scope != CollisionScope::None {
            for entry in dictionary
                .entries()
                .iter()
                .filter(|entry| collision_scope_includes(scope, entry.word_type))
            {
                insert_collision_entry(&mut collisions, entry.word, entry.word_type);
            }
        }
        new!(CollisionIndex { collisions })
    }

    #[requires(true)]
    #[ensures(true)]
    fn find(&self, candidate: &str) -> Option<GismuCollision> {
        self.collisions.get(candidate).cloned()
    }
}

#[requires(!existing.is_empty())]
#[ensures(true)]
fn insert_collision_entry(
    collisions: &mut BTreeMap<String, GismuCollision>,
    existing: &str,
    word_type: WordType,
) {
    let collision = collision(CollisionKind::Identical, existing, word_type);
    insert_collision(collisions, existing.to_owned(), collision);

    let chars = existing.chars().collect::<Vec<_>>();
    if chars.len() != 5 {
        return;
    }
    insert_final_vowel_collisions(collisions, &chars, existing, word_type);
    insert_similar_consonant_collisions(collisions, &chars, existing, word_type);
}

#[requires(chars.len() == 5)]
#[requires(!existing.is_empty())]
#[ensures(true)]
fn insert_final_vowel_collisions(
    collisions: &mut BTreeMap<String, GismuCollision>,
    chars: &[char],
    existing: &str,
    word_type: WordType,
) {
    if !is_vowel(chars[4]) {
        return;
    }
    for vowel in VOWELS {
        if *vowel == chars[4] {
            continue;
        }
        let mut candidate = chars.to_vec();
        candidate[4] = *vowel;
        let collision = collision(CollisionKind::FinalVowel, existing, word_type);
        insert_collision(collisions, candidate.iter().collect(), collision);
    }
}

#[requires(chars.len() == 5)]
#[requires(!existing.is_empty())]
#[ensures(true)]
fn insert_similar_consonant_collisions(
    collisions: &mut BTreeMap<String, GismuCollision>,
    chars: &[char],
    existing: &str,
    word_type: WordType,
) {
    for (index, existing_consonant) in chars.iter().copied().enumerate() {
        if !is_consonant(existing_consonant) {
            continue;
        }
        for proposed in CONSONANTS
            .iter()
            .copied()
            .filter(|proposed| too_similar_consonant(*proposed, existing_consonant))
        {
            let mut candidate = chars.to_vec();
            candidate[index] = proposed;
            let collision = collision(CollisionKind::SimilarConsonant, existing, word_type);
            insert_collision(collisions, candidate.iter().collect(), collision);
        }
    }
}

#[requires(!candidate.is_empty())]
#[requires(!collision.existing_word.is_empty())]
#[ensures(true)]
fn insert_collision(
    collisions: &mut BTreeMap<String, GismuCollision>,
    candidate: String,
    collision: GismuCollision,
) {
    match collisions.get(&candidate) {
        Some(existing) if !collision_beats(collision.kind, &collision.existing_word, existing) => {}
        _ => {
            collisions.insert(candidate, collision);
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn collision_beats(kind: CollisionKind, existing_word: &str, current: &GismuCollision) -> bool {
    collision_kind_order(kind)
        .cmp(&collision_kind_order(current.kind))
        .then_with(|| existing_word.cmp(&current.existing_word))
        .is_lt()
}

#[requires(true)]
#[ensures(true)]
fn collision_scope_includes(scope: CollisionScope, word_type: WordType) -> bool {
    match scope {
        CollisionScope::All => matches!(word_type, WordType::Gismu | WordType::ExperimentalGismu),
        CollisionScope::Official => word_type == WordType::Gismu,
        CollisionScope::None => false,
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn collision_with_entry(
    candidate: &str,
    existing: &str,
    word_type: WordType,
) -> Option<GismuCollision> {
    if candidate == existing {
        return Some(collision(CollisionKind::Identical, existing, word_type));
    }
    if same_except_final_vowel(candidate, existing) {
        return Some(collision(CollisionKind::FinalVowel, existing, word_type));
    }
    if differs_by_too_similar_consonant(candidate, existing) {
        return Some(collision(
            CollisionKind::SimilarConsonant,
            existing,
            word_type,
        ));
    }
    None
}

#[requires(!existing.is_empty())]
#[ensures(!ret.existing_word.is_empty())]
fn collision(kind: CollisionKind, existing: &str, word_type: WordType) -> GismuCollision {
    GismuCollision {
        kind,
        existing_word: existing.to_owned(),
        existing_word_type: word_type,
    }
}

#[requires(true)]
#[ensures(true)]
fn collision_kind_order(kind: CollisionKind) -> usize {
    match kind {
        CollisionKind::Identical => 0,
        CollisionKind::FinalVowel => 1,
        CollisionKind::SimilarConsonant => 2,
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn same_except_final_vowel(candidate: &str, existing: &str) -> bool {
    let candidate_chars = candidate.chars().collect::<Vec<_>>();
    let existing_chars = existing.chars().collect::<Vec<_>>();
    candidate_chars.len() == 5
        && existing_chars.len() == 5
        && candidate_chars[..4] == existing_chars[..4]
        && candidate_chars[4] != existing_chars[4]
        && is_vowel(candidate_chars[4])
        && is_vowel(existing_chars[4])
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn differs_by_too_similar_consonant(candidate: &str, existing: &str) -> bool {
    let candidate_chars = candidate.chars().collect::<Vec<_>>();
    let existing_chars = existing.chars().collect::<Vec<_>>();
    if candidate_chars.len() != existing_chars.len() {
        return false;
    }
    let mut differing = candidate_chars
        .iter()
        .zip(existing_chars.iter())
        .filter(|(candidate, existing)| candidate != existing);
    let Some((candidate, existing)) = differing.next() else {
        return false;
    };
    differing.next().is_none()
        && is_consonant(*candidate)
        && is_consonant(*existing)
        && too_similar_consonant(*candidate, *existing)
}

#[requires(is_consonant(proposed))]
#[requires(is_consonant(existing))]
#[ensures(true)]
fn too_similar_consonant(proposed: char, existing: char) -> bool {
    match proposed {
        'b' => matches!(existing, 'p' | 'v'),
        'c' => matches!(existing, 'j' | 's'),
        'd' => existing == 't',
        'f' => matches!(existing, 'p' | 'v'),
        'g' => matches!(existing, 'k' | 'x'),
        'j' => matches!(existing, 'c' | 'z'),
        'k' => matches!(existing, 'g' | 'x'),
        'l' => existing == 'r',
        'm' => existing == 'n',
        'n' => existing == 'm',
        'p' => matches!(existing, 'b' | 'f'),
        'r' => existing == 'l',
        's' => matches!(existing, 'c' | 'z'),
        't' => existing == 'd',
        'v' => matches!(existing, 'b' | 'f'),
        'x' => matches!(existing, 'g' | 'k'),
        'z' => matches!(existing, 'j' | 's'),
        _ => false,
    }
}

#[requires(true)]
#[ensures(true)]
fn scored_candidate_passes_filters(
    candidate: &ScoredGimfihiCandidate,
    request: &GimfihiRequest,
) -> bool {
    (request.show_collisions || candidate.collision.is_none())
        && (!request.require_free_short_rafsi
            || candidate
                .rafsi
                .as_deref()
                .unwrap_or(&[])
                .iter()
                .any(|rafsi| rafsi.availability.is_free()))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn candidate_passes_filters(candidate: &GimfihiCandidate, request: &GimfihiRequest) -> bool {
    (request.show_collisions || candidate.collision.is_none())
        && (!request.require_free_short_rafsi
            || candidate
                .rafsi()
                .iter()
                .any(|rafsi| rafsi.availability.is_free()))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn compare_candidates(left: &GimfihiCandidate, right: &GimfihiCandidate) -> std::cmp::Ordering {
    right
        .score
        .total_cmp(&left.score)
        .then_with(|| left.word.cmp(&right.word))
}

#[requires(true)]
#[ensures(true)]
fn compare_scored_candidates(
    left: &ScoredGimfihiCandidate,
    right: &ScoredGimfihiCandidate,
) -> std::cmp::Ordering {
    right
        .score
        .total_cmp(&left.score)
        .then_with(|| left.word.cmp(&right.word))
}

#[requires(limit > 0)]
#[ensures(heap.len() <= limit)]
fn retain_top_candidate(
    heap: &mut BinaryHeap<ScoredCandidateHeapEntry>,
    candidate: ScoredGimfihiCandidate,
    limit: usize,
) {
    heap.push(new!(ScoredCandidateHeapEntry { candidate }));
    if heap.len() > limit {
        heap.pop();
    }
}

#[requires(true)]
#[ensures(ret.trim() == ret)]
pub fn normalize_language(value: &str) -> String {
    value.trim().to_ascii_lowercase()
}

/// The normalized code, or [`GimfihiError::InvalidSourceLanguage`] when that
/// code is empty or still contains whitespace.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|language| source_language_is_usable(language)) || ret.is_err())]
#[ensures(ret.as_ref().err().is_none_or(|error| matches!(error, GimfihiError::InvalidSourceLanguage { language } if language.trim() == language)))]
pub fn normalized_source_language(value: &str) -> Result<String, GimfihiError> {
    let language = normalize_language(value);
    if source_language_is_usable(&language) {
        Ok(language)
    } else {
        Err(GimfihiError::InvalidSourceLanguage { language })
    }
}

#[requires(true)]
#[ensures(ret == (!language.is_empty() && !language.chars().any(char::is_whitespace)))]
fn source_language_is_usable(language: &str) -> bool {
    !language.is_empty() && !language.chars().any(char::is_whitespace)
}

#[requires(true)]
#[ensures(!ret.contains(char::is_whitespace))]
pub fn normalize_source_word(value: &str) -> String {
    let stripped: String = value
        .chars()
        .filter(|character| !character.is_whitespace())
        .collect();
    // A bracketed `[IPA]` word is transliterated to Lojban later (in
    // `resolve_sources`); leave its contents case-intact here because IPA is
    // case-sensitive. Plain Lojban letters are lowercased as before.
    if stripped.starts_with('[') {
        stripped
    } else {
        stripped.to_ascii_lowercase()
    }
}

#[requires(true)]
#[ensures(ret.chars().all(|value| is_consonant(value) || is_vowel(value)))]
fn normalize_gismu(value: &str) -> String {
    value
        .trim()
        .to_ascii_lowercase()
        .chars()
        .filter(|value| is_consonant(*value) || is_vowel(*value))
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use jbotci_interrupt::assert_exit_check;
    use jbotci_phonetic::{AlineFeature, AlineSaliences, PronunciationTargetId};

    #[requires(!targets.is_empty())]
    #[requires(!source.is_empty())]
    #[ensures(ret.is_finite())]
    fn brute_force_target_concrete_raw(
        scorer: &AlineScorer,
        targets: &[PronunciationTargetId],
        source: &[IpaSegmentId],
        scratch: &mut AlineSimilarityScratch,
    ) -> f64 {
        let mut realization = targets
            .iter()
            .map(|target| target.realization(0).expect("every target is realizable"))
            .collect::<Vec<_>>();
        brute_force_target_concrete_raw_at(scorer, targets, source, 0, &mut realization, scratch)
    }

    #[requires(position <= targets.len())]
    #[requires(realization.len() == targets.len())]
    #[requires(!source.is_empty())]
    #[ensures(ret.is_finite())]
    fn brute_force_target_concrete_raw_at(
        scorer: &AlineScorer,
        targets: &[PronunciationTargetId],
        source: &[IpaSegmentId],
        position: usize,
        realization: &mut [IpaSegmentId],
        scratch: &mut AlineSimilarityScratch,
    ) -> f64 {
        if position == targets.len() {
            return scorer.raw_similarity_with_scratch(realization, source, scratch);
        }
        let mut best = f64::NEG_INFINITY;
        for realization_index in 0..targets[position].realization_count() {
            realization[position] = targets[position]
                .realization(realization_index)
                .expect("realization index is bounded by the loop");
            best = best.max(brute_force_target_concrete_raw_at(
                scorer,
                targets,
                source,
                position + 1,
                realization,
                scratch,
            ));
        }
        best
    }

    #[requires(true)]
    #[ensures(ret.normalizer == normalizer)]
    fn nondefault_phonetic_parameters(normalizer: AlineNormalizer) -> AlineParameters {
        AlineParameters::try_new(
            AlineSaliences::default()
                .with_feature(AlineFeature::Place, 31.25)
                .expect("valid nondefault place salience"),
            37.0,
            18.5,
            -7.0,
            4.0,
            -2.5,
            normalizer,
        )
        .expect("valid nondefault ALINE parameters")
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_outputs_bit_exact(actual: &GimfihiOutput, expected: &GimfihiOutput) {
        assert_eq!(actual, expected);
        assert_eq!(actual.candidates.len(), expected.candidates.len());
        for (actual_candidate, expected_candidate) in
            actual.candidates.iter().zip(&expected.candidates)
        {
            assert_eq!(
                actual_candidate.score.to_bits(),
                expected_candidate.score.to_bits(),
                "candidate score bits differ for {}",
                actual_candidate.word
            );
            assert_eq!(
                actual_candidate.source_scores.len(),
                expected_candidate.source_scores.len()
            );
            for (actual_source, expected_source) in actual_candidate
                .source_scores
                .iter()
                .zip(&expected_candidate.source_scores)
            {
                assert_eq!(
                    actual_source.raw_score.to_bits(),
                    expected_source.raw_score.to_bits(),
                    "raw source score bits differ for {} / {}",
                    actual_candidate.word,
                    actual_source.language
                );
                assert_eq!(
                    actual_source.weighted_score.to_bits(),
                    expected_source.weighted_score.to_bits(),
                    "weighted source score bits differ for {} / {}",
                    actual_candidate.word,
                    actual_source.language
                );
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_optimized_matches_eager(
        dictionary: &Dictionary<'_>,
        request: &GimfihiRequest,
    ) -> GimfihiOutput {
        let actual = compose_gismu(
            dictionary,
            request,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("optimized output");
        let expected =
            compose_gismu_eager_for_test(dictionary, request).expect("eager oracle output");
        assert_outputs_bit_exact(&actual, &expected);
        actual
    }

    #[requires(true)]
    #[ensures(true)]
    #[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
    fn compose_gismu_eager_for_test(
        dictionary: &Dictionary<'_>,
        request: &GimfihiRequest,
    ) -> Result<GimfihiOutput, GimfihiError> {
        let resolved_sources = resolve_sources(request.preset, &request.sources)?;
        if request.shapes.is_empty() {
            return Err(GimfihiError::NoShapes);
        }
        let shapes = unique_shapes(&request.shapes);
        let collision_index = CollisionIndex::from_dictionary(dictionary, request.check_collisions);
        let phonetic_scorer = (request.scorer == GimfihiScorer::Phonetic)
            .then(|| prepare_gimfihi_phonetic_scorer(request.phonetic_parameters.clone()));
        let candidates = generate_candidates(
            &resolved_sources,
            &shapes,
            request.all_letters || request.scorer == GimfihiScorer::Phonetic,
        )
        .into_iter()
        .filter(|word| valid_gismu_candidate(word, &jbotci_interrupt::CancellationToken::never()))
        .map(|word| {
            score_candidate_eager_for_test(
                dictionary,
                &collision_index,
                &resolved_sources,
                word,
                request.require_free_short_rafsi,
                request.scorer,
                phonetic_scorer.as_ref(),
            )
        })
        .collect::<Vec<_>>();
        let candidate_count = candidates.len();
        let mut filtered = candidates
            .into_iter()
            .filter(|candidate| candidate_passes_filters(candidate, request))
            .collect::<Vec<_>>();
        filtered.sort_by(compare_candidates);
        let filtered_count = filtered.len();
        let winner = filtered
            .iter()
            .find(|candidate| candidate.collision.is_none())
            .map(|candidate| candidate.word.clone());
        let requested_highlight = request
            .highlight
            .as_ref()
            .map(|value| normalize_gismu(value))
            .filter(|value| !value.is_empty());
        let highlighted_word = requested_highlight
            .as_ref()
            .filter(|word| filtered.iter().any(|candidate| &candidate.word == *word))
            .cloned()
            .or_else(|| winner.clone());
        let mut displayed = filtered
            .iter()
            .take(request.count)
            .cloned()
            .collect::<Vec<_>>();
        if let Some(highlighted_word) = &highlighted_word
            && !displayed
                .iter()
                .any(|candidate| &candidate.word == highlighted_word)
            && let Some(candidate) = filtered
                .iter()
                .find(|candidate| &candidate.word == highlighted_word)
        {
            displayed.push(candidate.clone());
        }
        for candidate in &mut displayed {
            candidate.highlighted = highlighted_word
                .as_ref()
                .is_some_and(|highlighted| highlighted == &candidate.word);
            if candidate.rafsi.is_none() {
                candidate.rafsi = Some(dictionary.short_rafsi_candidates(&candidate.word));
            }
        }
        Ok(GimfihiOutput {
            scorer: request.scorer,
            phonetic_parameters: (request.scorer == GimfihiScorer::Phonetic
                && request.phonetic_parameters != AlineParameters::default())
            .then(|| request.phonetic_parameters.clone()),
            resolved_sources,
            candidate_count,
            filtered_count,
            winner,
            highlighted_word,
            candidates: displayed,
        })
    }

    #[requires(!word.is_empty())]
    #[requires(!sources.is_empty())]
    #[ensures(!ret.word.is_empty())]
    fn score_candidate_eager_for_test(
        dictionary: &Dictionary<'_>,
        collision_index: &CollisionIndex,
        sources: &[ResolvedSource],
        word: String,
        include_rafsi: bool,
        scorer_kind: GimfihiScorer,
        phonetic_scorer: Option<&PreparedGimfihiPhoneticScorer>,
    ) -> GimfihiCandidate {
        let candidate_targets = (scorer_kind == GimfihiScorer::Phonetic).then(|| {
            word.chars()
                .map(|letter| phonetic_target_index(letter).expect("validated target letter"))
                .collect::<Vec<_>>()
        });
        let mut scratch = AlineSimilarityScratch::default();
        let candidate_self = candidate_targets.as_ref().map(|targets| {
            phonetic_scorer
                .expect("phonetic scorer")
                .targets
                .self_similarity_with_scratch(targets, &mut scratch)
        });
        let source_scores = sources
            .iter()
            .map(|source| match candidate_targets.as_ref() {
                None => score_source_eager_for_test(word.as_str(), source),
                Some(targets) => score_phonetic_source_oracle_for_test(
                    targets,
                    candidate_self.expect("candidate self similarity"),
                    source,
                    phonetic_scorer.expect("phonetic scorer"),
                    &mut scratch,
                ),
            })
            .collect::<Vec<_>>();
        let score = source_scores
            .iter()
            .map(|source_score| source_score.weighted_score)
            .sum::<f64>();
        let collision = collision_index.find(&word);
        let rafsi = include_rafsi.then(|| dictionary.short_rafsi_candidates(&word));
        GimfihiCandidate {
            word,
            score,
            source_scores,
            collision,
            rafsi,
            highlighted: false,
        }
    }

    #[requires(!candidate.is_empty())]
    #[requires(!source.word.is_empty())]
    #[ensures(ret.weight == source.weight)]
    fn score_source_eager_for_test(candidate: &str, source: &ResolvedSource) -> SourceScore {
        let raw_score = gismu_match_score(candidate, &source.word) as f64;
        let scaled_weight = f64::from(source.weight) / GIMFIHI_WEIGHT_SCALE;
        let weighted_score = raw_score / source.word.chars().count() as f64 * scaled_weight;
        new!(SourceScore {
            language: source.language.clone(),
            word: source.word.clone(),
            weight: source.weight,
            raw_score,
            weighted_score,
        })
    }

    #[requires(!candidate.is_empty())]
    #[requires(candidate_self.is_finite() && candidate_self > 0.0)]
    #[requires(!source.word.is_empty())]
    #[ensures(ret.weight == source.weight)]
    fn score_phonetic_source_oracle_for_test(
        candidate: &[usize],
        candidate_self: f64,
        source: &ResolvedSource,
        scorer: &PreparedGimfihiPhoneticScorer,
        scratch: &mut AlineSimilarityScratch,
    ) -> SourceScore {
        let source_segments = source_ipa_segments(source).expect("resolved source IPA");
        let candidate_targets = candidate
            .iter()
            .map(|index| scorer.targets.target(*index))
            .collect::<Vec<_>>();
        let raw = brute_force_target_concrete_raw(
            &scorer.scorer,
            &candidate_targets,
            &source_segments,
            scratch,
        );
        let source_self = scorer
            .scorer
            .self_similarity_with_scratch(&source_segments, scratch);
        let raw_score = scorer.scorer.normalize(raw, candidate_self, source_self);
        let scaled_weight = f64::from(source.weight) / GIMFIHI_WEIGHT_SCALE;
        let weighted_score = raw_score * scaled_weight;
        new!(SourceScore {
            language: source.language.clone(),
            word: source.word.clone(),
            weight: source.weight,
            raw_score,
            weighted_score,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn find_collision(
        dictionary: &Dictionary<'_>,
        scope: CollisionScope,
        candidate: &str,
    ) -> Option<GismuCollision> {
        CollisionIndex::from_dictionary(dictionary, scope).find(candidate)
    }

    #[requires(true)]
    #[ensures(true)]
    fn refreshed_snapshot_collision_delta(
        dictionary: &Dictionary<'_>,
        request: &GimfihiRequest,
    ) -> usize {
        const NEW_EXPERIMENTAL_GISMU: &[&str] = &[
            "bevda", "daste", "farje", "garja", "grepu", "jenri", "kirfa", "letsu", "merji",
            "nocni", "pekni", "prova", "purba", "sekse", "tcoka", "tcuka",
        ];

        let mut previous_collisions = BTreeMap::new();
        for entry in dictionary.entries().iter().filter(|entry| {
            collision_scope_includes(request.check_collisions, entry.word_type)
                && !NEW_EXPERIMENTAL_GISMU.contains(&entry.word)
        }) {
            insert_collision_entry(&mut previous_collisions, entry.word, entry.word_type);
        }
        for removed_word in ["cketi", "jvoso"] {
            insert_collision_entry(
                &mut previous_collisions,
                removed_word,
                WordType::ExperimentalGismu,
            );
        }
        let previous_collision_index = new!(CollisionIndex {
            collisions: previous_collisions,
        });
        let current_collision_index =
            CollisionIndex::from_dictionary(dictionary, request.check_collisions);
        let resolved_sources =
            resolve_sources(request.preset, &request.sources).expect("valid test sources");
        let shapes = unique_shapes(&request.shapes);
        let mut delta = 0_isize;
        for word in generate_candidates(
            &resolved_sources,
            &shapes,
            request.all_letters || request.scorer == GimfihiScorer::Phonetic,
        )
        .into_iter()
        .filter(|word| valid_gismu_candidate(word, &jbotci_interrupt::CancellationToken::never()))
        {
            match (
                previous_collision_index.find(&word),
                current_collision_index.find(&word),
            ) {
                (None, Some(collision)) => {
                    assert!(
                        NEW_EXPERIMENTAL_GISMU.contains(&collision.existing_word.as_str()),
                        "unexpected new collision source {}",
                        collision.existing_word
                    );
                    delta += 1;
                }
                (Some(collision), None) => {
                    assert!(
                        matches!(collision.existing_word.as_str(), "cketi" | "jvoso"),
                        "unexpected removed collision source {}",
                        collision.existing_word
                    );
                    delta -= 1;
                }
                _ => {}
            }
        }
        usize::try_from(delta)
            .expect("this snapshot adds more candidate collisions than it removes")
    }

    #[requires(true)]
    #[ensures(true)]
    fn find_collision_by_scan(
        dictionary: &Dictionary<'_>,
        scope: CollisionScope,
        candidate: &str,
    ) -> Option<GismuCollision> {
        if scope == CollisionScope::None {
            return None;
        }
        dictionary
            .entries()
            .iter()
            .filter(|entry| collision_scope_includes(scope, entry.word_type))
            .filter_map(|entry| collision_with_entry(candidate, entry.word, entry.word_type))
            .min_by(|left, right| {
                collision_kind_order(left.kind)
                    .cmp(&collision_kind_order(right.kind))
                    .then_with(|| left.existing_word.cmp(&right.existing_word))
            })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn scoring_uses_cll_lcs_rules() {
        assert_eq!(gismu_match_score("kanpe", "ekspekt"), 3);
        assert_eq!(gismu_match_score("kanpe", "uan"), 2);
        assert_eq!(gismu_match_score("kanpe", "na"), 0);
        assert_eq!(gismu_match_score("kanpe", "ap"), 0);
        assert_eq!(gismu_match_score("kanpe", "akp"), 2);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_sources_with_empty_preset_weight() {
        let source = parse_source_spec("eng::ekspekt").expect("source");
        assert_eq!(source.language, "eng");
        assert_eq!(source.explicit_weight, None);
        assert_eq!(source.word, "ekspekt");

        let source = parse_source_spec("eng:160:ekspekt").expect("source");
        assert_eq!(source.explicit_weight, Some(160));
    }

    /// Issue #1468: an unfinished source code is a language error, and a
    /// supplied weight outside 1–999 is a weight error, before IPA or presets.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unfinished_source_rows_name_the_language_and_the_weight() {
        let language_message = |language: &str| {
            format!(
                "Invalid source language {language:?}. Use a nonempty code without spaces, such as old-english."
            )
        };
        let expect_language = |source: GimfihiSourceInput, language: &str| {
            let error = resolve_sources(None, std::slice::from_ref(&source)).expect_err(language);
            assert_eq!(
                error,
                GimfihiError::InvalidSourceLanguage {
                    language: language.to_owned(),
                }
            );
            assert_eq!(error.to_string(), language_message(language));
        };

        assert!(matches!(
            parse_source_spec(""),
            Err(GimfihiError::InvalidSourceSpec { message, .. })
                if message == "expected LANG:WORD or LANG:WEIGHT:WORD"
        ));
        for spec in [":", "::", ":5:", ":5:kat"] {
            let error = parse_source_spec(spec).expect_err(spec);
            assert_eq!(
                error,
                GimfihiError::InvalidSourceLanguage {
                    language: String::new(),
                },
                "{spec}"
            );
            assert_eq!(error.to_string(), language_message(""));
        }
        let spaced = parse_source_spec("Old English:5:kat").expect_err("spaced code");
        assert_eq!(spaced.to_string(), language_message("old english"));

        expect_language(raw_source("", 1, ""), "");
        expect_language(raw_source("", 1, "kat"), "");
        expect_language(raw_source("a b", 1, "["), "a b");

        let bad_ipa = GimfihiSourceInput::from_ipa_fields("Old\tEnglish", "kæt", Some(5));
        expect_language(bad_ipa, "old\tenglish");
        let resolved_ipa = resolve_sources(
            None,
            &[GimfihiSourceInput::from_ipa_fields(" ENG ", "kæt", Some(5))],
        )
        .expect("spaced english resolves");
        assert_eq!(resolved_ipa[0].language, "eng");
        assert_eq!(resolved_ipa[0].weight, 5);
        assert_eq!(resolved_ipa[0].word, "kat");

        for (weight, preset) in [
            (0_u16, None),
            (1000, None),
            (1995, None),
            (1995, Some(GimfihiPreset::Data1995)),
            (1000, Some(GimfihiPreset::Data1995)),
            (0, Some(GimfihiPreset::Data1995)),
        ] {
            let source: GimfihiSourceInput = serde_json::from_str(&format!(
                r#"{{"language":"eng","explicit-weight":{weight},"word":"kat"}}"#
            ))
            .expect("source json");
            let error = resolve_sources(preset, &[source]).expect_err("weight");
            assert_eq!(
                error,
                GimfihiError::InvalidWeight {
                    value: weight.to_string(),
                }
            );
        }
        assert_eq!(
            parse_weight("").expect_err("empty weight"),
            GimfihiError::InvalidWeight {
                value: String::new(),
            }
        );
    }

    /// Issue #1468: finished rows keep the previous resolution rules.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn source_row_controls_keep_known_results() {
        let hyphenated = parse_source_spec(" Old-English :5:Kat").expect("hyphenated code");
        let resolved = resolve_sources(None, &[hyphenated]).expect("resolved hyphenated code");
        assert_eq!(resolved[0].language, "old-english");
        assert_eq!(resolved[0].weight, 5);
        assert_eq!(resolved[0].word, "kat");
        assert_eq!(resolved[0].ipa, None);

        let omitted = parse_source_spec("eng::kat").expect("omitted weight");
        assert_eq!(omitted.explicit_weight, None);
        assert_eq!(omitted.language, "eng");
        assert_eq!(omitted.word, "kat");

        let empty_word = parse_source_spec("eng:5:").expect("empty word still parses");
        assert_eq!(
            resolve_sources(None, &[empty_word]).expect_err("empty word"),
            GimfihiError::InvalidSourceWord {
                language: "eng".to_owned(),
                word: String::new(),
            }
        );
        assert_eq!(
            resolve_sources(
                None,
                &[
                    parse_source_spec("eng:5:kat").expect("eng"),
                    parse_source_spec(" ENG :1:kat").expect("ENG"),
                ]
            )
            .expect_err("duplicate"),
            GimfihiError::DuplicateSourceLanguage {
                language: "eng".to_owned(),
            }
        );
    }

    #[requires(true)]
    #[ensures(ret.explicit_weight == Some(weight))]
    fn raw_source(language: &str, weight: u16, word: &str) -> GimfihiSourceInput {
        GimfihiSourceInput {
            language: language.to_owned(),
            explicit_weight: Some(weight),
            word: word.to_owned(),
            ipa: None,
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn resolves_individual_source_words_through_the_shared_path() {
        let plain = resolve_source_word("  Kla Ma  ").expect("plain source word");
        assert_eq!(plain.word, "klama");
        assert_eq!(plain.ipa, None);

        let ipa = resolve_source_word("[kæt]").expect("IPA source word");
        assert_eq!(ipa.word, "kat");
        assert_eq!(ipa.ipa.as_deref(), Some("kæt"));

        assert!(matches!(
            resolve_source_word("[ka•ma]").expect_err("unsupported segment"),
            GimfihiError::InvalidIpa { .. }
        ));
        assert!(matches!(
            resolve_source_word("[əbaut]").expect_err("bare schwa"),
            GimfihiError::InvalidIpa { .. }
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn resolves_preset_languages_in_preset_order() {
        let sources = [
            parse_source_spec("eng::ekspekt").expect("source"),
            parse_source_spec("hin::rakan").expect("source"),
            parse_source_spec("cmn::uan").expect("source"),
            parse_source_spec("spa::esper").expect("source"),
            parse_source_spec("rus::predpologa").expect("source"),
            parse_source_spec("ara::mulud").expect("source"),
        ];
        let resolved = resolve_sources(Some(GimfihiPreset::Data1995), &sources).expect("resolved");
        assert_eq!(
            resolved
                .iter()
                .map(|source| source.language.as_str())
                .collect::<Vec<_>>(),
            ["cmn", "hin", "eng", "spa", "rus", "ara"]
        );
        assert_eq!(resolved[2].weight, 160);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejects_wrong_preset_language_set() {
        let sources = [
            parse_source_spec("eng::ekspekt").expect("source"),
            parse_source_spec("hin::rakan").expect("source"),
        ];
        let error = resolve_sources(Some(GimfihiPreset::Data1995), &sources)
            .expect_err("missing preset language");
        assert!(matches!(error, GimfihiError::MissingPresetLanguage { .. }));

        let sources = [
            parse_source_spec("eng::ekspekt").expect("source"),
            parse_source_spec("hin::rakan").expect("source"),
            parse_source_spec("cmn::uan").expect("source"),
            parse_source_spec("spa::esper").expect("source"),
            parse_source_spec("rus::predpologa").expect("source"),
            parse_source_spec("ara::mulud").expect("source"),
            parse_source_spec("fra::esper").expect("source"),
        ];
        let error = resolve_sources(Some(GimfihiPreset::Data1995), &sources)
            .expect_err("extra preset language");
        assert!(matches!(error, GimfihiError::ExtraPresetLanguage { .. }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_shapes_and_collision_scopes() {
        assert_eq!(parse_shape("ccvcv").expect("shape"), GismuShape::Ccvcv);
        assert!(parse_shape("cvcvv").is_err());
        assert_eq!(
            parse_collision_scope("official").expect("scope"),
            CollisionScope::Official
        );
        assert!(parse_collision_scope("some").is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn detects_cll_collision_kinds() {
        let dictionary = jbotci_dictionary_data::english();
        assert_eq!(
            find_collision(dictionary, CollisionScope::Official, "klama")
                .expect("identical")
                .kind,
            CollisionKind::Identical
        );
        assert_eq!(
            find_collision(dictionary, CollisionScope::Official, "klami")
                .expect("final vowel")
                .kind,
            CollisionKind::FinalVowel
        );
        assert_eq!(
            find_collision(dictionary, CollisionScope::Official, "plama")
                .expect("similar consonant")
                .kind,
            CollisionKind::SimilarConsonant
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indexed_collisions_match_dictionary_scan() {
        let dictionary = jbotci_dictionary_data::english();
        for scope in [CollisionScope::Official, CollisionScope::All] {
            let index = CollisionIndex::from_dictionary(dictionary, scope);
            for candidate in [
                "klama", "klami", "plama", "trado", "ctado", "nanpe", "zzzzz",
            ] {
                assert_eq!(
                    index.find(candidate),
                    find_collision_by_scan(dictionary, scope, candidate),
                    "{scope:?} {candidate}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn compose_finds_highlighted_candidate_outside_count() {
        let dictionary = jbotci_dictionary_data::english();
        let sources = [
            parse_source_spec("cmn::uan").expect("source"),
            parse_source_spec("hin::rakan").expect("source"),
            parse_source_spec("eng::ekspekt").expect("source"),
            parse_source_spec("spa::esper").expect("source"),
            parse_source_spec("rus::predpologa").expect("source"),
            parse_source_spec("ara::mulud").expect("source"),
        ];
        let request = GimfihiRequest {
            scorer: GimfihiScorer::Classic,
            phonetic_parameters: AlineParameters::default(),
            preset: Some(GimfihiPreset::Data1995),
            sources: sources.to_vec(),
            shapes: default_shapes(),
            all_letters: false,
            check_collisions: CollisionScope::None,
            show_collisions: false,
            require_free_short_rafsi: false,
            skip: 0,
            count: 1,
            highlight: Some("nanpe".to_owned()),
        };
        let output = compose_gismu(
            dictionary,
            &request,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("output");
        assert_eq!(
            output
                .candidates
                .first()
                .map(|candidate| candidate.word.as_str()),
            output.winner.as_deref()
        );
        assert!(
            output
                .candidates
                .iter()
                .any(|candidate| candidate.word == "nanpe" && candidate.highlighted)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_window_deep_in_the_ranking_is_that_stretch_of_it_and_costs_a_window() {
        let dictionary = jbotci_dictionary_data::english();
        let sources = [
            parse_source_spec("cmn::uan").expect("source"),
            parse_source_spec("hin::rakan").expect("source"),
            parse_source_spec("eng::ekspekt").expect("source"),
            parse_source_spec("spa::esper").expect("source"),
            parse_source_spec("rus::predpologa").expect("source"),
            parse_source_spec("ara::mulud").expect("source"),
        ];
        let request = GimfihiRequest {
            scorer: GimfihiScorer::Classic,
            phonetic_parameters: AlineParameters::default(),
            preset: Some(GimfihiPreset::Data1995),
            sources: sources.to_vec(),
            shapes: default_shapes(),
            all_letters: false,
            check_collisions: CollisionScope::None,
            show_collisions: false,
            require_free_short_rafsi: false,
            skip: 0,
            count: 205,
            highlight: None,
        };
        let whole = compose_gismu(
            dictionary,
            &request,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("output");
        assert_eq!(whole.candidates.len(), 205);

        // The fortieth page of the same ranking: the same five candidates,
        // and five candidates' worth of detail however deep the window is.
        let deep = GimfihiRequest {
            skip: 200,
            count: 5,
            ..request.clone()
        };
        let window = compose_gismu(
            dictionary,
            &deep,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("output");
        assert_eq!(window.candidates.len(), 5);
        assert_eq!(
            window
                .candidates
                .iter()
                .map(|candidate| (candidate.word.as_str(), candidate.score))
                .collect::<Vec<_>>(),
            whole.candidates[200..205]
                .iter()
                .map(|candidate| (candidate.word.as_str(), candidate.score))
                .collect::<Vec<_>>()
        );
        // What the whole enumeration knows is the same either way: the window
        // moves, the corpus behind it does not.
        assert_eq!(window.candidate_count, whole.candidate_count);
        assert_eq!(window.filtered_count, whole.filtered_count);
        assert_eq!(window.winner, whole.winner);

        // The free-rafsi filter works the rafsi out for every candidate it
        // tests, and the ranking does not keep them: the window's own
        // candidates carry them because they are worked out again when the
        // candidate is built.
        let free_rafsi = GimfihiRequest {
            require_free_short_rafsi: true,
            skip: 5,
            count: 5,
            ..request.clone()
        };
        let filtered = compose_gismu(
            dictionary,
            &free_rafsi,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("output");
        assert!(!filtered.candidates.is_empty());
        for candidate in &filtered.candidates {
            assert!(
                candidate
                    .rafsi()
                    .iter()
                    .any(|rafsi| rafsi.availability.is_free()),
                "{} kept the rafsi its filter asked for",
                candidate.word
            );
        }

        // A window past the end of the ranking is empty rather than clamped
        // back to results someone has already seen.
        let past_the_end = GimfihiRequest {
            skip: whole.filtered_count,
            count: 5,
            ..request
        };
        let nothing = compose_gismu(
            dictionary,
            &past_the_end,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("output");
        assert!(nothing.candidates.is_empty());
        assert_eq!(nothing.filtered_count, whole.filtered_count);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn compose_high_inventory_request_uses_indexed_collisions() {
        let dictionary = jbotci_dictionary_data::english();
        let sources = [
            parse_source_spec("eng::tradicon").expect("source"),
            parse_source_spec("cmn::tcuanton").expect("source"),
            parse_source_spec("hin::parampara").expect("source"),
            parse_source_spec("spa::tradision").expect("source"),
            parse_source_spec("ara::taklid").expect("source"),
            parse_source_spec("fra::tradision").expect("source"),
        ];
        let request = GimfihiRequest {
            scorer: GimfihiScorer::Classic,
            phonetic_parameters: AlineParameters::default(),
            preset: Some(GimfihiPreset::Ilmen6),
            sources: sources.to_vec(),
            shapes: default_shapes(),
            all_letters: false,
            check_collisions: CollisionScope::All,
            show_collisions: false,
            require_free_short_rafsi: false,
            skip: 0,
            count: 20,
            highlight: None,
        };

        // 19 before the 2026-10-02 refresh: its new experimental gismu `dastu`
        // also blocks `dasto` and `dastu`, so they no longer count as
        // collisions caused only by #672's `daste`.
        let collision_delta = refreshed_snapshot_collision_delta(dictionary, &request);
        assert_eq!(collision_delta, 17);
        let output = compose_gismu(
            dictionary,
            &request,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("output");
        assert_eq!(output.candidate_count, 16_320);
        // The 35 new experimental gismu of the 2026-12-24 snapshot block 53
        // more candidates. The delta still isolates the experimental roots
        // added for #672.
        assert_eq!(output.filtered_count, 11_643 - collision_delta);
        assert_eq!(output.winner.as_deref(), Some("trado"));
        assert_eq!(
            output
                .candidates
                .first()
                .map(|candidate| candidate.word.as_str()),
            Some("trado")
        );

        let request = GimfihiRequest {
            show_collisions: true,
            ..request
        };
        let output = compose_gismu(
            dictionary,
            &request,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("output");
        assert_eq!(output.filtered_count, output.candidate_count);
        assert!(
            output
                .candidates
                .iter()
                .any(|candidate| candidate.collision.is_some())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bounded_selection_matches_full_total_order_with_ties() {
        const CANDIDATE_COUNT: usize = 1_024;
        let candidates = (0..CANDIDATE_COUNT)
            .map(|index| {
                new!(ScoredGimfihiCandidate {
                    word: format!("candidate-{index:04}"),
                    // Every score has 128 equal-score ties, so the word tie
                    // break is exercised at every retained size.
                    score: (index % 8) as f64,
                    collision: None,
                    rafsi: None,
                })
            })
            .collect::<Vec<_>>();
        let mut expected = candidates.clone();
        expected.sort_by(compare_scored_candidates);
        let input_orders = [
            (0..CANDIDATE_COUNT).collect::<Vec<_>>(),
            (0..CANDIDATE_COUNT).rev().collect::<Vec<_>>(),
            (0..CANDIDATE_COUNT)
                .map(|index| (index + 317) % CANDIDATE_COUNT)
                .collect::<Vec<_>>(),
            // 513 and 1024 are coprime, so this visits every input exactly
            // once in a nonlocal permutation.
            (0..CANDIDATE_COUNT)
                .map(|index| index * 513 % CANDIDATE_COUNT)
                .collect::<Vec<_>>(),
        ];

        for limit in 1..=GIMFIHI_MAX_COUNT {
            let expected = &expected[..limit];
            for input_order in &input_orders {
                let mut heap = BinaryHeap::new();
                for &index in input_order {
                    retain_top_candidate(&mut heap, candidates[index].clone(), limit);
                }
                let mut actual = heap
                    .into_iter()
                    .map(|entry| entry.into_data().candidate)
                    .collect::<Vec<_>>();
                actual.sort_by(compare_scored_candidates);
                assert_eq!(actual, expected);
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn issue_587_any_rhotic_ferment_reproduction_has_r_bearing_top_result() {
        let dictionary = jbotci_dictionary_data::english();
        let source_specs = [
            "cmn::[fat͡ɕjɑʊ]",
            "eng::[fɚmɛnt]",
            "spa::[feɾment]",
            "hin::[kɪɳʋan]",
            "ara::[taxamːur]",
            "ben::[ɡãd͡ʒɔn]",
            "rus::[fʲermʲent]",
            "por::[feʁmẽt]",
            "msa::[pɘnapaian]",
            "jpn::[hakːoː]",
            "deu::[ɡɛːʁ]",
            "fra::[fɛʁmɑ̃t]",
        ];
        let request = GimfihiRequest {
            scorer: GimfihiScorer::Phonetic,
            phonetic_parameters: AlineParameters::default(),
            preset: Some(GimfihiPreset::Ilmen12),
            sources: source_specs
                .into_iter()
                .map(|spec| parse_source_spec(spec).expect("source"))
                .collect(),
            shapes: default_shapes(),
            all_letters: false,
            check_collisions: CollisionScope::All,
            show_collisions: false,
            require_free_short_rafsi: false,
            skip: 0,
            count: 160,
            highlight: None,
        };

        // 128 before the 2026-10-02 refresh: its new experimental gismu `dastu`
        // also blocks `daste`, `dasto` and `dastu`, so they no longer count as
        // collisions caused only by #672's `daste`.
        let collision_delta = refreshed_snapshot_collision_delta(dictionary, &request);
        assert_eq!(collision_delta, 125);
        let output = compose_gismu(
            dictionary,
            &request,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("#587 reproduction");
        assert_eq!(output.candidate_count, 96_475);
        // The 35 new experimental gismu of the 2026-12-24 snapshot block 243
        // more candidates. The removal of `podji` frees three: `bodji`,
        // `fodji`, and `podzi`. The delta still isolates the experimental
        // roots added for #672.
        assert_eq!(output.filtered_count, 79_771 - collision_delta);
        assert_eq!(output.candidates.len(), 160);
        let top = output
            .candidates
            .iter()
            .take(3)
            .map(|candidate| (candidate.word.as_str(), candidate.score.to_bits()))
            .collect::<Vec<_>>();
        let first_r_bearing = output
            .candidates
            .iter()
            .position(|candidate| candidate.word.contains('r'))
            .map(|index| {
                (
                    index + 1,
                    output.candidates[index].word.as_str(),
                    output.candidates[index].score.to_bits(),
                )
            });
        // `ferme` and `ferma` led until the 2026-10-02 refresh added the
        // experimental gismu `fermi` (fermium), which clashes with both, so
        // `farme` now wins. Giving `d͡ʒ` its palato-alveolar release place
        // (0.75 instead of the 0.5 fallback) ends the accidental uvular `ʁ`
        // match in `ben::[ɡãd͡ʒɔn]`. That shifts all three scores by
        // -(9 / 135) * (66 / 1000) = -0.0044 and keeps the same order.
        assert_eq!(
            (output.winner.as_deref(), top, first_r_bearing),
            (
                Some("farme"),
                vec![
                    ("farme", 4_602_068_748_479_219_102),
                    ("farmo", 4_602_016_323_919_780_466),
                    ("serme", 4_601_967_764_525_021_793),
                ],
                Some((1, "farme", 4_602_068_748_479_219_102)),
            )
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn optimized_phonetic_pipeline_matches_eager_oracle_for_every_normalizer() {
        let dictionary = jbotci_dictionary_data::english();
        let sources = vec![
            GimfihiSourceInput::from_ipa_fields("short", "a", Some(375)),
            GimfihiSourceInput::from_ipa_fields("pair", "feɾment", Some(625)),
        ];
        for normalizer in [
            AlineNormalizer::SourceSide,
            AlineNormalizer::CandidateSide,
            AlineNormalizer::Symmetric,
        ] {
            let request = GimfihiRequest {
                scorer: GimfihiScorer::Phonetic,
                phonetic_parameters: nondefault_phonetic_parameters(normalizer),
                preset: None,
                sources: sources.clone(),
                shapes: vec![GismuShape::Ccvcv],
                all_letters: false,
                check_collisions: CollisionScope::None,
                show_collisions: false,
                require_free_short_rafsi: false,
                skip: 0,
                count: 11,
                highlight: Some("branu".to_owned()),
            };
            assert_optimized_matches_eager(dictionary, &request);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn prepared_target_alignment_matches_direct_target_tables_for_every_valid_gismu() {
        let source = tokenize_ipa_text("feɾment").expect("source");
        let scorer = AlineScorer::new(AlineParameters::default());
        let target_ids = PHONETIC_TARGET_LETTERS
            .iter()
            .copied()
            .map(|letter| {
                lojban_gismu_letter_to_pronunciation_target(letter)
                    .expect("phonetic pronunciation target")
            })
            .collect::<Vec<_>>();
        let targets = scorer.prepare_target_inventory(&target_ids);
        let prepared = scorer.prepare_target_source(&targets, source.segments());
        let resolved = resolve_sources(
            None,
            &[parse_source_spec("source:1:klama").expect("generation source")],
        )
        .expect("resolved source");
        let candidates = generate_candidates(&resolved, &default_shapes(), true);
        let mut dense_candidate = Vec::with_capacity(5);
        let mut target_candidate = Vec::with_capacity(5);
        let mut prepared_scratch = AlineSimilarityScratch::default();
        let mut oracle_scratch = AlineSimilarityScratch::default();
        let mut compared = 0;

        for candidate in candidates.iter().filter(|candidate| {
            valid_gismu_candidate(candidate, &jbotci_interrupt::CancellationToken::never())
        }) {
            dense_candidate.clear();
            target_candidate.clear();
            for letter in candidate.chars() {
                let target = phonetic_target_index(letter).expect("valid target letter");
                dense_candidate.push(target);
                target_candidate.push(targets.target(target));
            }
            let actual =
                prepared.raw_similarity_with_scratch(&dense_candidate, &mut prepared_scratch);
            let expected = brute_force_target_concrete_raw(
                &scorer,
                &target_candidate,
                source.segments(),
                &mut oracle_scratch,
            );
            assert_eq!(
                actual.to_bits(),
                expected.to_bits(),
                "prepared score differs for {candidate}"
            );
            compared += 1;
        }
        assert_eq!(compared, 96_475);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn compose_lazy_details_match_eager_materialization() {
        let dictionary = jbotci_dictionary_data::english();
        let outside_highlight_sources = [
            parse_source_spec("primary:999:klama").expect("source"),
            parse_source_spec("highlight:1:plini").expect("source"),
        ];
        let outside_highlight_request = GimfihiRequest {
            scorer: GimfihiScorer::Classic,
            phonetic_parameters: AlineParameters::default(),
            preset: None,
            sources: outside_highlight_sources.to_vec(),
            shapes: vec![GismuShape::Ccvcv],
            all_letters: false,
            check_collisions: CollisionScope::None,
            show_collisions: false,
            require_free_short_rafsi: false,
            skip: 0,
            count: 1,
            highlight: Some("plini".to_owned()),
        };
        let outside_highlight =
            assert_optimized_matches_eager(dictionary, &outside_highlight_request);
        assert_eq!(outside_highlight.highlighted_word.as_deref(), Some("plini"));
        assert_eq!(
            outside_highlight
                .candidates
                .iter()
                .position(|candidate| candidate.word == "plini"),
            Some(outside_highlight_request.count)
        );

        let zero_count_request = GimfihiRequest {
            count: 0,
            highlight: None,
            ..outside_highlight_request.clone()
        };
        let zero_count = assert_optimized_matches_eager(dictionary, &zero_count_request);
        assert_eq!(zero_count.candidates.len(), 1);
        assert_eq!(
            zero_count
                .candidates
                .first()
                .map(|candidate| candidate.word.as_str()),
            zero_count.winner.as_deref()
        );

        let collision_sources = [parse_source_spec("eng:100:klama").expect("source")];
        let shown_collision_request = GimfihiRequest {
            scorer: GimfihiScorer::Classic,
            phonetic_parameters: AlineParameters::default(),
            preset: None,
            sources: collision_sources.to_vec(),
            shapes: vec![GismuShape::Ccvcv],
            all_letters: false,
            check_collisions: CollisionScope::All,
            show_collisions: true,
            require_free_short_rafsi: false,
            skip: 0,
            count: 3,
            highlight: Some("klama".to_owned()),
        };
        let shown_collision = assert_optimized_matches_eager(dictionary, &shown_collision_request);
        assert!(
            shown_collision
                .candidates
                .iter()
                .any(|candidate| candidate.collision.is_some())
        );
        assert!(
            shown_collision
                .candidates
                .iter()
                .any(|candidate| candidate.rafsi.is_some())
        );
        assert!(
            shown_collision
                .candidates
                .iter()
                .position(|candidate| candidate.word == "klama")
                .is_some_and(|index| index < shown_collision_request.count)
        );

        let hidden_official_collision_request = GimfihiRequest {
            check_collisions: CollisionScope::Official,
            show_collisions: false,
            count: 5,
            highlight: None,
            ..shown_collision_request
        };
        let hidden_official_collision =
            assert_optimized_matches_eager(dictionary, &hidden_official_collision_request);
        assert!(
            hidden_official_collision
                .candidates
                .iter()
                .all(|candidate| candidate.collision.is_none())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dotted_nasal_ipa_matches_undotted_classic_and_phonetic_results() {
        let dictionary = jbotci_dictionary_data::english();
        let dotted = [GimfihiSourceInput::from_fields(
            "por",
            "[ˈkɐ̃.pu]",
            Some(500),
        )];
        let undotted = [GimfihiSourceInput::from_fields("por", "[ˈkɐ̃pu]", Some(500))];

        let resolved_dotted = resolve_sources(None, &dotted).expect("dotted source");
        let resolved_undotted = resolve_sources(None, &undotted).expect("undotted source");
        assert_eq!(resolved_dotted[0].word, "kampu");
        assert_eq!(resolved_undotted[0].word, "kampu");
        assert_eq!(resolved_dotted[0].ipa.as_deref(), Some("ˈkɐ̃.pu"));
        assert_eq!(resolved_undotted[0].ipa.as_deref(), Some("ˈkɐ̃pu"));
        assert_eq!(
            source_ipa_segments(&resolved_dotted[0]).expect("dotted phonetic segments"),
            source_ipa_segments(&resolved_undotted[0]).expect("undotted phonetic segments")
        );

        let classic_request = |sources: Vec<GimfihiSourceInput>| GimfihiRequest {
            scorer: GimfihiScorer::Classic,
            phonetic_parameters: AlineParameters::default(),
            preset: None,
            sources,
            shapes: default_shapes(),
            all_letters: false,
            check_collisions: CollisionScope::All,
            show_collisions: false,
            require_free_short_rafsi: false,
            skip: 0,
            count: 1,
            highlight: None,
        };
        let classic_dotted = compose_gismu(
            dictionary,
            &classic_request(dotted.to_vec()),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("classic dotted");
        let classic_undotted = compose_gismu(
            dictionary,
            &classic_request(undotted.to_vec()),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("classic undotted");
        for output in [&classic_dotted, &classic_undotted] {
            assert_eq!(output.resolved_sources[0].word, "kampu");
            assert_eq!(output.winner.as_deref(), Some("kakmu"));
            assert_eq!(output.candidates.len(), 1);
            assert_eq!(output.candidates[0].word, "kakmu");
            assert_eq!(output.candidates[0].source_scores[0].word, "kampu");
            assert!((output.candidates[0].source_scores[0].raw_score - 4.0).abs() < 1e-12);
            assert!((output.candidates[0].source_scores[0].weighted_score - 0.4).abs() < 1e-12);
            assert!((output.candidates[0].score - 0.4).abs() < 1e-12);
        }

        let phonetic_request = |sources: Vec<GimfihiSourceInput>| GimfihiRequest {
            scorer: GimfihiScorer::Phonetic,
            ..classic_request(sources)
        };
        let phonetic_dotted = compose_gismu(
            dictionary,
            &phonetic_request(dotted.to_vec()),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("phonetic dotted");
        let phonetic_undotted = compose_gismu(
            dictionary,
            &phonetic_request(undotted.to_vec()),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("phonetic undotted");
        assert_eq!(phonetic_dotted.resolved_sources[0].word, "kampu");
        assert_eq!(phonetic_undotted.resolved_sources[0].word, "kampu");
        assert_eq!(
            phonetic_dotted.resolved_sources[0].ipa.as_deref(),
            Some("ˈkɐ̃.pu")
        );
        assert_eq!(phonetic_dotted.winner, phonetic_undotted.winner);
        assert_eq!(phonetic_dotted.candidates.len(), 1);
        assert_eq!(phonetic_undotted.candidates.len(), 1);
        assert_eq!(
            phonetic_dotted.candidates[0].word,
            phonetic_undotted.candidates[0].word
        );
        assert_eq!(phonetic_dotted.candidates[0].source_scores[0].word, "kampu");
        assert_eq!(
            phonetic_undotted.candidates[0].source_scores[0].word,
            "kampu"
        );
        assert_eq!(
            phonetic_dotted.candidates[0].score,
            phonetic_undotted.candidates[0].score
        );
        assert_eq!(
            phonetic_dotted.candidates[0].source_scores[0].raw_score,
            phonetic_undotted.candidates[0].source_scores[0].raw_score
        );
        assert_eq!(
            phonetic_dotted.candidates[0].source_scores[0].weighted_score,
            phonetic_undotted.candidates[0].source_scores[0].weighted_score
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn marked_and_plain_nasal_hiatus_and_glide_pairs_resolve_identically() {
        for (marked, plain, expected_word) in [
            ("ɑ̃.o", "ɑ̃o", "ano"),
            ("sɐ̃.ˈa.ba", "sɐ̃aba", "sanaba"),
            ("ĩ.ˈɐ̃.mi", "ĩɐ̃mi", "inammi"),
            ("ˈĩ.ɐ̃", "ĩɐ̃", "inan"),
            ("mɐ̃.j", "mɐ̃j", "main"),
            ("kã.w̃pa", "kãw̃pa", "kaumpa"),
            ("ˈpɐ̃.ʊ̯̃", "ˈpɐ̃ʊ̯̃", "paun"),
            ("ˈmɐ̃.ɪ̯̃", "ˈmɐ̃ɪ̯̃", "main"),
            ("œ̃.ja.uʁ", "œ̃jauʁ", "eniaur"),
            ("kã.wa", "kãwa", "kanua"),
        ] {
            let marked_sources = [GimfihiSourceInput::from_fields(
                "por",
                &format!("[{marked}]"),
                Some(500),
            )];
            let plain_sources = [GimfihiSourceInput::from_fields(
                "por",
                &format!("[{plain}]"),
                Some(500),
            )];
            let resolved_marked = resolve_sources(None, &marked_sources).expect("marked source");
            let resolved_plain = resolve_sources(None, &plain_sources).expect("plain source");
            assert_eq!(resolved_marked[0].word, expected_word, "{marked}");
            assert_eq!(resolved_plain[0].word, expected_word, "{plain}");
            assert_eq!(resolved_marked[0].ipa.as_deref(), Some(marked));
            assert_eq!(resolved_plain[0].ipa.as_deref(), Some(plain));
            assert_eq!(
                source_ipa_segments(&resolved_marked[0]).expect("marked phonetic segments"),
                source_ipa_segments(&resolved_plain[0]).expect("plain phonetic segments"),
                "{marked} vs {plain}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn phonetic_scorer_uses_full_inventory_and_scores_identity_exactly() {
        let dictionary = jbotci_dictionary_data::english();
        let request = GimfihiRequest {
            scorer: GimfihiScorer::Phonetic,
            phonetic_parameters: AlineParameters::default(),
            preset: None,
            sources: vec![GimfihiSourceInput::from_ipa_fields(
                "eng",
                "ˈkla.ma",
                Some(100),
            )],
            shapes: default_shapes(),
            all_letters: false,
            check_collisions: CollisionScope::None,
            show_collisions: false,
            require_free_short_rafsi: false,
            skip: 0,
            count: 1,
            highlight: Some("klama".to_owned()),
        };
        let resolved = resolve_sources(request.preset, &request.sources).expect("sources");
        let restricted_count = generate_candidates(&resolved, &request.shapes, false)
            .into_iter()
            .filter(|word| {
                valid_gismu_candidate(word, &jbotci_interrupt::CancellationToken::never())
            })
            .count();
        let full_count = generate_candidates(&resolved, &request.shapes, true)
            .into_iter()
            .filter(|word| {
                valid_gismu_candidate(word, &jbotci_interrupt::CancellationToken::never())
            })
            .count();
        assert!(full_count > restricted_count);

        let output = compose_gismu(
            dictionary,
            &request,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("phonetic output");
        assert_eq!(output.scorer, GimfihiScorer::Phonetic);
        assert_eq!(output.candidate_count, full_count);
        let identity = output
            .candidates
            .iter()
            .find(|candidate| candidate.word == "klama")
            .expect("highlighted identity candidate");
        assert_eq!(identity.source_scores[0].raw_score, 1.0);
        assert_eq!(identity.source_scores[0].weighted_score, 0.1);
        assert!(output.candidates.iter().all(|candidate| {
            candidate
                .source_scores
                .iter()
                .all(|score| (0.0..=1.0).contains(&score.raw_score))
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn phonetic_q_near_miss_ranks_k_above_unrelated_consonant_twin() {
        let dictionary = jbotci_dictionary_data::english();
        let request = GimfihiRequest {
            scorer: GimfihiScorer::Phonetic,
            phonetic_parameters: AlineParameters::default(),
            preset: None,
            sources: vec![
                GimfihiSourceInput::from_ipa_fields("src", "qalma", Some(700)),
                GimfihiSourceInput::from_ipa_fields("support", "alma", Some(300)),
            ],
            shapes: vec![GismuShape::Cvccv],
            all_letters: false,
            check_collisions: CollisionScope::None,
            show_collisions: false,
            require_free_short_rafsi: false,
            skip: 0,
            count: 2,
            highlight: None,
        };
        let resolved = resolve_sources(request.preset, &request.sources).expect("sources");
        let scorer = prepare_gimfihi_phonetic_scorer(request.phonetic_parameters.clone());
        let prepared = prepare_scoring_sources(&resolved, GimfihiScorer::Phonetic, Some(&scorer))
            .expect("prepared sources");
        let collision_index = CollisionIndex::from_dictionary(dictionary, CollisionScope::None);
        let mut scratch = GismuScoreScratch::default();
        let mut candidates = ["kalma", "salma"]
            .into_iter()
            .map(|word| {
                assert!(
                    valid_gismu_candidate(word, &jbotci_interrupt::CancellationToken::never()),
                    "{word}"
                );
                score_candidate_for_ranking_with_scratch(
                    dictionary,
                    &collision_index,
                    &prepared,
                    word.to_owned(),
                    false,
                    Some(&scorer),
                    &mut scratch,
                )
            })
            .collect::<Vec<_>>();
        candidates.sort_by(compare_scored_candidates);
        assert_eq!(
            candidates
                .iter()
                .map(|candidate| candidate.word.as_str())
                .collect::<Vec<_>>(),
            ["kalma", "salma"]
        );
        assert!(candidates[0].score > candidates[1].score);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn scoring_calma_against_affricate_ipa_uses_release_place() {
        let dictionary = jbotci_dictionary_data::english();
        let sources = [GimfihiSourceInput::from_fields(
            "eng",
            "[tʃalma]",
            Some(500),
        )];
        let resolved = resolve_sources(None, &sources).expect("resolved affricate source");
        assert_eq!(resolved[0].word, "calma");
        assert_eq!(resolved[0].ipa.as_deref(), Some("tʃalma"));

        let collision_index = CollisionIndex::from_dictionary(dictionary, CollisionScope::None);
        let mut scratch = GismuScoreScratch::default();

        let phonetic_scorer = prepare_gimfihi_phonetic_scorer(AlineParameters::default());
        let phonetic_prepared =
            prepare_scoring_sources(&resolved, GimfihiScorer::Phonetic, Some(&phonetic_scorer))
                .expect("prepared phonetic source");
        let phonetic_ranked = score_candidate_for_ranking_with_scratch(
            dictionary,
            &collision_index,
            &phonetic_prepared,
            "calma".to_owned(),
            false,
            Some(&phonetic_scorer),
            &mut scratch,
        );
        let expected_raw = 130.0 / 135.0;
        let expected_total = 65.0 / 135.0;
        assert!(
            (phonetic_ranked.score - expected_total).abs() < 1e-12,
            "phonetic ranking score {} != {}",
            phonetic_ranked.score,
            expected_total
        );
        let phonetic_details = materialize_candidate_details(
            dictionary,
            &phonetic_prepared,
            phonetic_ranked,
            None,
            Some(&phonetic_scorer),
            &mut scratch,
        );
        assert!(
            (phonetic_details.score - expected_total).abs() < 1e-12,
            "phonetic detail score {} != {}",
            phonetic_details.score,
            expected_total
        );
        assert!(
            (phonetic_details.source_scores[0].raw_score - expected_raw).abs() < 1e-12,
            "phonetic detail raw {} != {}",
            phonetic_details.source_scores[0].raw_score,
            expected_raw
        );
        assert!(
            (phonetic_details.source_scores[0].weighted_score - expected_total).abs() < 1e-12,
            "phonetic detail weighted {} != {}",
            phonetic_details.source_scores[0].weighted_score,
            expected_total
        );

        let classic_prepared = prepare_scoring_sources(&resolved, GimfihiScorer::Classic, None)
            .expect("prepared classic source");
        let classic_ranked = score_candidate_for_ranking_with_scratch(
            dictionary,
            &collision_index,
            &classic_prepared,
            "calma".to_owned(),
            false,
            None,
            &mut scratch,
        );
        assert!((classic_ranked.score - 0.5).abs() < 1e-12);
        let classic_details = materialize_candidate_details(
            dictionary,
            &classic_prepared,
            classic_ranked,
            None,
            None,
            &mut scratch,
        );
        assert_eq!(classic_details.source_scores[0].word, "calma");
        assert!((classic_details.source_scores[0].raw_score - 5.0).abs() < 1e-12);
        assert!((classic_details.source_scores[0].weighted_score - 0.5).abs() < 1e-12);
        assert!((classic_details.score - 0.5).abs() < 1e-12);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_lojbanized_sources_remain_concrete_and_deterministic() {
        let plain = resolve_sources(
            None,
            &[GimfihiSourceInput::from_fields("plain", "ra", Some(1))],
        )
        .expect("plain source");
        let observed = resolve_sources(
            None,
            &[GimfihiSourceInput::from_ipa_fields(
                "observed",
                "ɾa",
                Some(1),
            )],
        )
        .expect("IPA source");
        let plain = source_ipa_segments(&plain[0]).expect("plain concrete segments");
        let observed = source_ipa_segments(&observed[0]).expect("observed concrete segments");
        assert_eq!(
            plain,
            [
                lojban_gismu_letter_to_ipa_segment('r').expect("canonical r"),
                lojban_gismu_letter_to_ipa_segment('a').expect("canonical a"),
            ]
        );
        assert_eq!(jbotci_phonetic::ipa_segment_symbol(observed[0]), Some("ɾ"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn allocation_free_gismu_segment_mapping_matches_existing_ipa_renderer() {
        let sources = [GimfihiSourceInput::from_fields("src", "klama", Some(1))];
        let resolved = resolve_sources(None, &sources).expect("sources");
        let candidates = generate_candidates(&resolved, &default_shapes(), true);
        let mut uncovered = CONSONANTS
            .iter()
            .chain(VOWELS.iter())
            .copied()
            .collect::<BTreeSet<_>>();
        for candidate in candidates.iter().filter(|candidate| {
            valid_gismu_candidate(candidate, &jbotci_interrupt::CancellationToken::never())
        }) {
            if !candidate.chars().any(|letter| uncovered.contains(&letter)) {
                continue;
            }
            let rendered = jbotci_phonetic::lojban_text_to_tokenized_ipa(
                candidate,
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("existing renderer");
            let mapped = candidate
                .chars()
                .map(|letter| {
                    lojban_gismu_letter_to_ipa_segment(letter).expect("gismu letter segment")
                })
                .collect::<Vec<_>>();
            assert_eq!(mapped, rendered.token_sequence.segments(), "{candidate}");
            for letter in candidate.chars() {
                uncovered.remove(&letter);
            }
            if uncovered.is_empty() {
                break;
            }
        }
        assert!(uncovered.is_empty(), "uncovered letters: {uncovered:?}");
    }

    #[requires(true)]
    #[ensures(true)]
    fn small_scoring_request() -> GimfihiRequest {
        GimfihiRequest {
            scorer: GimfihiScorer::Classic,
            phonetic_parameters: AlineParameters::default(),
            preset: None,
            sources: vec![parse_source_spec("eng:1:bla").expect("source")],
            shapes: vec![GismuShape::Ccvcv],
            all_letters: false,
            check_collisions: CollisionScope::None,
            show_collisions: false,
            require_free_short_rafsi: false,
            skip: 0,
            count: 1,
            highlight: None,
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_late_trip_stops_inside_gismu_scoring() {
        let dictionary = jbotci_dictionary_data::english();
        let request = small_scoring_request();
        let finished = assert_exit_check(
            |token| compose_gismu(dictionary, &request, token),
            |error| matches!(error, GimfihiError::Interrupted),
        );
        assert!(
            finished.candidate_count >= 2,
            "the exit check must sit after more than one pass of the candidate loop"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_the_full_shape_set() {
        let dictionary = jbotci_dictionary_data::english();
        // Both default shapes over two source words give hundreds of
        // candidates: productive work for the stage trigger, while an
        // uncancelled control finishes and fails on the stage assertion.
        let request = GimfihiRequest {
            sources: vec![
                parse_source_spec("eng:1:klama").expect("source"),
                parse_source_spec("zho:1:zarci").expect("source"),
            ],
            shapes: default_shapes(),
            all_letters: false,
            ..small_scoring_request()
        };
        let stage = jbotci_interrupt::CancellationStage::new("gimfihi.compose");
        for after_first_clear in [false, true] {
            let source = jbotci_interrupt::CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let result = compose_gismu(dictionary, &request, &token);
            assert!(observer.trigger_fired(), "the compose trigger must fire");
            assert!(
                observer.work_saw(stage, &token),
                "compose work must see the root flag"
            );
            assert!(
                matches!(result, Err(GimfihiError::Interrupted)),
                "the stage trip must be an interrupt, not a finished score"
            );
        }
    }
}
