//! IPA rendering and ALINE-style sound similarity.

use jbotci_process_table::ProcessTable;
#[cfg(feature = "aline_work_counter")]
use std::cell::Cell;
use std::cmp::Ordering;
use std::fmt::{self, Write};

use bityzba::{data, invariant, new, requires};
#[allow(unused_imports)]
use bityzba::{ensures, expensive_ensures, expensive_invariant};
use jbotci_interrupt::CancellationToken;
use jbotci_morphology::{
    LeadingPauseContext, LeadingPauseVowelMode, MorphologyError, MorphologyOptions, Phonemes,
    Verbatim, Word, WordLike, WordLikeData, has_period_separator_between, pronunciation_syllables,
    segment_words_with_modifiers_with_options_and_source_id, word_is_cy_cmavo,
    word_needs_leading_pause_in_context,
};
use jbotci_source::SourceSpan;
use serde::{Deserialize, Serialize};
use thiserror::Error;
use unicode_normalization::UnicodeNormalization;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[invariant(::Morphology { .. } => true)]
#[invariant(::Interrupted => true)]
#[invariant(::NoPronounceableWords { .. } => true)]
#[invariant(::UnsupportedSegment { .. } => true)]
#[invariant(::EmptyQuery => true)]
#[invariant(::EmptyBracketedIpa => true)]
#[invariant(::NestedBrackets => true)]
#[invariant(::MissingClosingBracket => true)]
#[invariant(::MissingOpeningBracket => true)]
#[invariant(::PartialBracketedQuery => true)]
#[invariant(::Syllabification { .. } => true)]
#[invariant(::OutputLimit { .. } => true)]
pub enum PhoneticError {
    #[error("The generated output exceeds the server limit.")]
    OutputLimit { limit: jbotci_budget::ByteLimit },
    #[error("{message}")]
    Morphology { message: String },
    /// The cancellation flag was set during segmentation. This is not a bad query.
    #[error("computation interrupted")]
    Interrupted,
    #[error("no pronounceable words in `{input}`")]
    NoPronounceableWords { input: String },
    #[error("Unsupported IPA segment near `{near}` for ALINE sound search.")]
    UnsupportedSegment { near: String },
    #[error("Sound search requires at least one IPA segment.")]
    EmptyQuery,
    #[error("Bracketed IPA input must not be empty.")]
    EmptyBracketedIpa,
    #[error("IPA input must use one pair of brackets around the whole query.")]
    NestedBrackets,
    #[error("IPA input starts with `[` but does not end with `]`.")]
    MissingClosingBracket,
    #[error("IPA input ends with `]` but does not start with `[`.")]
    MissingOpeningBracket,
    #[error("Use `[ ... ]` around the whole IPA query.")]
    PartialBracketedQuery,
    #[error("{message}")]
    Syllabification { message: String },
}

impl PhoneticError {
    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Interrupted))]
    pub fn is_interrupted(&self) -> bool {
        matches!(self, Self::Interrupted)
    }
}

#[invariant(::SourceSide => true)]
#[invariant(::CandidateSide => true)]
#[invariant(::Symmetric => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlineNormalizer {
    SourceSide,
    CandidateSide,
    Symmetric,
}

impl Default for AlineNormalizer {
    #[requires(true)]
    #[ensures(ret == AlineNormalizer::SourceSide)]
    fn default() -> Self {
        Self::SourceSide
    }
}

#[invariant(::Syllabic => true)]
#[invariant(::Place => true)]
#[invariant(::Manner => true)]
#[invariant(::Voice => true)]
#[invariant(::Nasal => true)]
#[invariant(::Retroflex => true)]
#[invariant(::Lateral => true)]
#[invariant(::Aspirated => true)]
#[invariant(::High => true)]
#[invariant(::Back => true)]
#[invariant(::Round => true)]
#[invariant(::Long => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum AlineFeature {
    Syllabic,
    Place,
    Manner,
    Voice,
    Nasal,
    Retroflex,
    Lateral,
    Aspirated,
    High,
    Back,
    Round,
    Long,
}

impl AlineFeature {
    #[requires(true)]
    #[ensures(ret.len() == 12)]
    pub const fn all() -> &'static [Self] {
        &[
            Self::Syllabic,
            Self::Place,
            Self::Manner,
            Self::Voice,
            Self::Nasal,
            Self::Retroflex,
            Self::Lateral,
            Self::Aspirated,
            Self::High,
            Self::Back,
            Self::Round,
            Self::Long,
        ]
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Syllabic => "syllabic",
            Self::Place => "place",
            Self::Manner => "manner",
            Self::Voice => "voice",
            Self::Nasal => "nasal",
            Self::Retroflex => "retroflex",
            Self::Lateral => "lateral",
            Self::Aspirated => "aspirated",
            Self::High => "high",
            Self::Back => "back",
            Self::Round => "round",
            Self::Long => "long",
        }
    }
}

#[invariant(
    syllabic.is_finite() && *syllabic >= 0.0
        && place.is_finite() && *place >= 0.0
        && manner.is_finite() && *manner >= 0.0
        && voice.is_finite() && *voice >= 0.0
        && nasal.is_finite() && *nasal >= 0.0
        && retroflex.is_finite() && *retroflex >= 0.0
        && lateral.is_finite() && *lateral >= 0.0
        && aspirated.is_finite() && *aspirated >= 0.0
        && high.is_finite() && *high >= 0.0
        && back.is_finite() && *back >= 0.0
        && round.is_finite() && *round >= 0.0
        && long.is_finite() && *long >= 0.0
)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct AlineSaliences {
    pub syllabic: f64,
    pub place: f64,
    pub manner: f64,
    pub voice: f64,
    pub nasal: f64,
    pub retroflex: f64,
    pub lateral: f64,
    pub aspirated: f64,
    pub high: f64,
    pub back: f64,
    pub round: f64,
    pub long: f64,
}

impl Default for AlineSaliences {
    #[requires(true)]
    #[ensures(ret.value(AlineFeature::Manner) == 50.0)]
    fn default() -> Self {
        new!(AlineSaliences {
            syllabic: 5.0,
            place: 40.0,
            manner: 50.0,
            voice: 10.0,
            nasal: 10.0,
            retroflex: 10.0,
            lateral: 10.0,
            aspirated: 5.0,
            high: 5.0,
            back: 5.0,
            round: 5.0,
            long: 1.0,
        })
    }
}

impl AlineSaliences {
    #[requires(true)]
    #[ensures(ret.is_finite() && ret >= 0.0)]
    pub fn value(&self, feature: AlineFeature) -> f64 {
        match feature {
            AlineFeature::Syllabic => self.syllabic,
            AlineFeature::Place => self.place,
            AlineFeature::Manner => self.manner,
            AlineFeature::Voice => self.voice,
            AlineFeature::Nasal => self.nasal,
            AlineFeature::Retroflex => self.retroflex,
            AlineFeature::Lateral => self.lateral,
            AlineFeature::Aspirated => self.aspirated,
            AlineFeature::High => self.high,
            AlineFeature::Back => self.back,
            AlineFeature::Round => self.round,
            AlineFeature::Long => self.long,
        }
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|saliences| saliences.value(feature) == value) || ret.is_err())]
    pub fn with_feature(
        self,
        feature: AlineFeature,
        value: f64,
    ) -> Result<Self, AlineParameterError> {
        validate_nonnegative_finite(feature.as_str(), value)?;
        Ok(match feature {
            AlineFeature::Syllabic => self.with_data(data! { syllabic: value }),
            AlineFeature::Place => self.with_data(data! { place: value }),
            AlineFeature::Manner => self.with_data(data! { manner: value }),
            AlineFeature::Voice => self.with_data(data! { voice: value }),
            AlineFeature::Nasal => self.with_data(data! { nasal: value }),
            AlineFeature::Retroflex => self.with_data(data! { retroflex: value }),
            AlineFeature::Lateral => self.with_data(data! { lateral: value }),
            AlineFeature::Aspirated => self.with_data(data! { aspirated: value }),
            AlineFeature::High => self.with_data(data! { high: value }),
            AlineFeature::Back => self.with_data(data! { back: value }),
            AlineFeature::Round => self.with_data(data! { round: value }),
            AlineFeature::Long => self.with_data(data! { long: value }),
        })
    }
}

#[invariant(c_sub.is_finite() && *c_sub > 2.0 * *c_vwl)]
#[invariant(c_exp.is_finite())]
#[invariant(c_skip.is_finite() && *c_skip <= 0.0)]
#[invariant(c_vwl.is_finite() && *c_vwl >= 0.0)]
#[invariant(c_flank.is_finite() && *c_flank >= *c_skip && *c_flank <= 0.0)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct AlineParameters {
    pub saliences: AlineSaliences,
    pub c_sub: f64,
    pub c_exp: f64,
    pub c_skip: f64,
    pub c_vwl: f64,
    pub c_flank: f64,
    pub normalizer: AlineNormalizer,
}

impl Default for AlineParameters {
    #[requires(true)]
    #[ensures(ret.normalizer == AlineNormalizer::SourceSide)]
    fn default() -> Self {
        new!(AlineParameters {
            saliences: AlineSaliences::default(),
            c_sub: ALINE_SUBSTITUTION_CEILING,
            c_exp: ALINE_EXPANSION_CEILING,
            c_skip: ALINE_SKIP_SCORE,
            c_vwl: ALINE_VOWEL_PENALTY,
            c_flank: 0.0,
            normalizer: AlineNormalizer::SourceSide,
        })
    }
}

impl AlineParameters {
    #[allow(clippy::too_many_arguments)]
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|parameters| parameters.c_sub == c_sub) || ret.is_err())]
    pub fn try_new(
        saliences: AlineSaliences,
        c_sub: f64,
        c_exp: f64,
        c_skip: f64,
        c_vwl: f64,
        c_flank: f64,
        normalizer: AlineNormalizer,
    ) -> Result<Self, AlineParameterError> {
        validate_finite("c-sub", c_sub)?;
        validate_finite("c-exp", c_exp)?;
        validate_finite("c-skip", c_skip)?;
        validate_finite("c-vwl", c_vwl)?;
        validate_finite("c-flank", c_flank)?;
        if c_vwl < 0.0 {
            return Err(invalid_parameter("c-vwl", "must be nonnegative"));
        }
        if c_sub <= 2.0 * c_vwl {
            return Err(invalid_parameter(
                "c-sub",
                "must be greater than twice c-vwl so identity normalization is positive",
            ));
        }
        if c_skip > 0.0 {
            return Err(invalid_parameter("c-skip", "must be nonpositive"));
        }
        if c_flank < c_skip || c_flank > 0.0 {
            return Err(invalid_parameter(
                "c-flank",
                "must lie between c-skip and 0",
            ));
        }
        Ok(new!(AlineParameters {
            saliences,
            c_sub,
            c_exp,
            c_skip,
            c_vwl,
            c_flank,
            normalizer,
        }))
    }
}

#[invariant(pair_feature_differences.len() == IPA_SEGMENT_SYMBOLS.len() * IPA_SEGMENT_SYMBOLS.len())]
#[invariant(vowel_penalties.len() == IPA_SEGMENT_SYMBOLS.len())]
#[derive(Debug, Clone, PartialEq)]
pub struct AlineScorer {
    parameters: AlineParameters,
    pair_feature_differences: Vec<f64>,
    vowel_penalties: Vec<f64>,
}

impl AlineScorer {
    #[requires(true)]
    #[ensures(ret.parameters == parameters)]
    pub fn new(parameters: AlineParameters) -> Self {
        let segment_count = IPA_SEGMENT_SYMBOLS.len();
        let mut pair_feature_differences = Vec::with_capacity(segment_count * segment_count);
        for left in 0..segment_count {
            for right in 0..segment_count {
                pair_feature_differences.push(parameterized_feature_difference(
                    IpaSegmentId::from_static_index(left as u16),
                    IpaSegmentId::from_static_index(right as u16),
                    &parameters.saliences,
                ));
            }
        }
        let vowel_penalties = IPA_SEGMENT_FEATURES
            .iter()
            .map(|features| {
                if features.is_consonant {
                    0.0
                } else {
                    parameters.c_vwl
                }
            })
            .collect();
        new!(AlineScorer {
            parameters: parameters.clone(),
            pair_feature_differences,
            vowel_penalties,
        })
    }

    #[requires(true)]
    #[ensures(ret == &self.parameters)]
    pub fn parameters(&self) -> &AlineParameters {
        &self.parameters
    }

    #[requires(!candidate.is_empty())]
    #[requires(!source.is_empty())]
    #[ensures(ret.is_finite())]
    pub fn raw_similarity_with_scratch(
        &self,
        candidate: &[IpaSegmentId],
        source: &[IpaSegmentId],
        scratch: &mut AlineSimilarityScratch,
    ) -> f64 {
        semiglobal_raw_similarity_with_scratch(candidate, source, self, scratch)
    }

    #[requires(!sequence.is_empty())]
    #[ensures(ret.is_finite() && ret > 0.0)]
    pub fn self_similarity_with_scratch(
        &self,
        sequence: &[IpaSegmentId],
        scratch: &mut AlineSimilarityScratch,
    ) -> f64 {
        self.raw_similarity_with_scratch(sequence, sequence, scratch)
    }

    #[requires(raw.is_finite())]
    #[requires(candidate_self.is_finite() && candidate_self > 0.0)]
    #[requires(source_self.is_finite() && source_self > 0.0)]
    #[ensures((0.0..=1.0).contains(&ret))]
    pub fn normalize(&self, raw: f64, candidate_self: f64, source_self: f64) -> f64 {
        let normalizer = match self.parameters.normalizer {
            AlineNormalizer::SourceSide => source_self,
            AlineNormalizer::CandidateSide => candidate_self,
            AlineNormalizer::Symmetric => (candidate_self + source_self) / 2.0,
        };
        (raw / normalizer).clamp(0.0, 1.0)
    }

    #[requires(true)]
    #[ensures(ret.is_finite() && ret >= 0.0)]
    fn feature_difference(&self, left: IpaSegmentId, right: IpaSegmentId) -> f64 {
        let segment_count = IPA_SEGMENT_SYMBOLS.len();
        self.pair_feature_differences[(left.get() as usize) * segment_count + right.get() as usize]
    }

    #[requires(true)]
    #[ensures(ret == 0.0 || ret == self.parameters.c_vwl)]
    fn vowel_penalty(&self, segment: IpaSegmentId) -> f64 {
        self.vowel_penalties[segment.get() as usize]
    }

    #[requires(true)]
    #[ensures(ret.is_finite())]
    fn substitution_score(&self, left: IpaSegmentId, right: IpaSegmentId) -> f64 {
        self.parameters.c_sub
            - self.feature_difference(left, right)
            - self.vowel_penalty(left)
            - self.vowel_penalty(right)
    }

    #[requires(true)]
    #[ensures(ret.is_finite())]
    fn expansion_score(
        &self,
        single: IpaSegmentId,
        first_second: IpaSegmentId,
        second_second: IpaSegmentId,
    ) -> f64 {
        self.parameters.c_exp
            - self.feature_difference(single, first_second)
            - self.feature_difference(single, second_second)
            - self.vowel_penalty(single)
            - self
                .vowel_penalty(first_second)
                .max(self.vowel_penalty(second_second))
    }

    #[requires(true)]
    #[ensures(ret.is_finite())]
    fn maximized_substitution_score(
        &self,
        left: PronunciationUnit,
        right: PronunciationUnit,
    ) -> f64 {
        let mut best = f64::NEG_INFINITY;
        for left_index in 0..left.realization_count() {
            let left = left.realization(left_index);
            for right_index in 0..right.realization_count() {
                best = best.max(self.substitution_score(left, right.realization(right_index)));
            }
        }
        best
    }

    /// Maximize one complete one-to-two ALINE operation. `single` is chosen
    /// once and used for both feature comparisons; the two target occurrences
    /// on the other side choose realizations independently.
    #[requires(true)]
    #[ensures(ret.is_finite())]
    fn maximized_expansion_score(
        &self,
        single: PronunciationUnit,
        first_second: PronunciationUnit,
        second_second: PronunciationUnit,
    ) -> f64 {
        let mut best = f64::NEG_INFINITY;
        for single_index in 0..single.realization_count() {
            let single = single.realization(single_index);
            for first_index in 0..first_second.realization_count() {
                let first = first_second.realization(first_index);
                for second_index in 0..second_second.realization_count() {
                    best = best.max(self.expansion_score(
                        single,
                        first,
                        second_second.realization(second_index),
                    ));
                }
            }
        }
        best
    }

    /// Precompute target-to-target operations for a dense target inventory.
    #[requires(!targets.is_empty())]
    #[requires(targets.iter().enumerate().all(|(index, target)| !targets[..index].contains(target)))]
    #[requires(targets.len().checked_mul(targets.len()).and_then(|count| count.checked_mul(targets.len())).is_some())]
    #[ensures(ret.target_count() == targets.len())]
    pub fn prepare_target_inventory(
        &self,
        targets: &[PronunciationTargetId],
    ) -> PreparedAlineTargetInventory {
        let target_count = targets.len();
        let pair_count = target_count
            .checked_mul(target_count)
            .expect("the precondition guarantees a representable target-pair count");
        let triple_count = pair_count
            .checked_mul(target_count)
            .expect("the precondition guarantees a representable target-triple count");
        let mut substitution = Vec::with_capacity(pair_count);
        for &left in targets {
            substitution.extend(targets.iter().map(|&right| {
                self.maximized_substitution_score(
                    PronunciationUnit::target(left),
                    PronunciationUnit::target(right),
                )
            }));
        }
        let mut single_to_pair = Vec::with_capacity(triple_count);
        for &single in targets {
            for &first_second in targets {
                single_to_pair.extend(targets.iter().map(|&second_second| {
                    self.maximized_expansion_score(
                        PronunciationUnit::target(single),
                        PronunciationUnit::target(first_second),
                        PronunciationUnit::target(second_second),
                    )
                }));
            }
        }
        new!(PreparedAlineTargetInventory {
            targets: targets.to_vec(),
            substitution,
            single_to_pair,
            c_skip: self.parameters.c_skip,
            c_flank: self.parameters.c_flank,
        })
    }

    /// Precompute target-to-concrete operations for one fixed source.
    #[requires(!source.is_empty())]
    #[requires(targets.target_count().checked_mul(source.len()).is_some())]
    #[requires(targets.target_count().checked_mul(source.len().saturating_sub(1)).is_some())]
    #[requires(targets.target_count().checked_mul(targets.target_count()).and_then(|count| count.checked_mul(source.len())).is_some())]
    #[ensures(ret.target_count() == targets.target_count())]
    pub fn prepare_target_source(
        &self,
        targets: &PreparedAlineTargetInventory,
        source: &[IpaSegmentId],
    ) -> PreparedAlineSource {
        let target_count = targets.target_count();
        let substitution_count = target_count
            .checked_mul(source.len())
            .expect("the precondition guarantees a representable substitution table");
        let target_to_source_pair_count = target_count
            .checked_mul(source.len().saturating_sub(1))
            .expect("the precondition guarantees a representable source-pair table");
        let target_pair_count = target_count
            .checked_mul(target_count)
            .expect("the precondition guarantees a representable target-pair table");
        let source_to_target_pair_count = target_pair_count
            .checked_mul(source.len())
            .expect("the precondition guarantees a representable target-pair table");
        let mut substitution = Vec::with_capacity(substitution_count);
        let mut target_to_source_pair = Vec::with_capacity(target_to_source_pair_count);
        for &target in &targets.targets {
            substitution.extend(source.iter().map(|&source_segment| {
                self.maximized_substitution_score(
                    PronunciationUnit::target(target),
                    PronunciationUnit::concrete(source_segment),
                )
            }));
            target_to_source_pair.extend(source.windows(2).map(|pair| {
                self.maximized_expansion_score(
                    PronunciationUnit::target(target),
                    PronunciationUnit::concrete(pair[0]),
                    PronunciationUnit::concrete(pair[1]),
                )
            }));
        }

        let mut source_to_target_pair = Vec::with_capacity(source_to_target_pair_count);
        for &source_segment in source {
            for &left_target in &targets.targets {
                source_to_target_pair.extend(targets.targets.iter().map(|&right_target| {
                    self.maximized_expansion_score(
                        PronunciationUnit::concrete(source_segment),
                        PronunciationUnit::target(left_target),
                        PronunciationUnit::target(right_target),
                    )
                }));
            }
        }

        new!(PreparedAlineSource {
            target_count,
            source_len: source.len(),
            substitution,
            target_to_source_pair,
            source_to_target_pair,
            c_skip: self.parameters.c_skip,
            c_flank: self.parameters.c_flank,
        })
    }

    /// Precompute every alignment operation involving a fixed source and a
    /// caller-defined dense target inventory.
    #[requires(!target_segments.is_empty())]
    #[requires(!source.is_empty())]
    #[requires(target_segments.len().checked_mul(source.len()).is_some())]
    #[requires(target_segments.len().checked_mul(source.len().saturating_sub(1)).is_some())]
    #[requires(target_segments.len().checked_mul(target_segments.len()).and_then(|count| count.checked_mul(source.len())).is_some())]
    #[ensures(ret.target_count() == target_segments.len())]
    pub fn prepare_source(
        &self,
        target_segments: &[IpaSegmentId],
        source: &[IpaSegmentId],
    ) -> PreparedAlineSource {
        let target_count = target_segments.len();
        let substitution_count = target_count
            .checked_mul(source.len())
            .expect("the precondition guarantees a representable substitution table");
        let target_to_source_pair_count = target_count
            .checked_mul(source.len().saturating_sub(1))
            .expect("the precondition guarantees a representable source-pair table");
        let target_pair_count = target_count
            .checked_mul(target_count)
            .expect("the precondition guarantees a representable target-pair table");
        let source_to_target_pair_count = target_pair_count
            .checked_mul(source.len())
            .expect("the precondition guarantees a representable target-pair table");
        let mut substitution = Vec::with_capacity(substitution_count);
        let mut target_to_source_pair = Vec::with_capacity(target_to_source_pair_count);
        for &target in target_segments {
            substitution.extend(
                source
                    .iter()
                    .map(|&source_segment| self.substitution_score(target, source_segment)),
            );
            target_to_source_pair.extend(
                source
                    .windows(2)
                    .map(|pair| self.expansion_score(target, pair[0], pair[1])),
            );
        }

        let mut source_to_target_pair = Vec::with_capacity(source_to_target_pair_count);
        for &source_segment in source {
            for &left_target in target_segments {
                source_to_target_pair.extend(target_segments.iter().map(|&right_target| {
                    self.expansion_score(source_segment, left_target, right_target)
                }));
            }
        }

        new!(PreparedAlineSource {
            target_count,
            source_len: source.len(),
            substitution,
            target_to_source_pair,
            source_to_target_pair,
            c_skip: self.parameters.c_skip,
            c_flank: self.parameters.c_flank,
        })
    }
}

impl PreparedAlineSource {
    #[requires(true)]
    #[ensures(ret > 0)]
    pub fn target_count(&self) -> usize {
        self.target_count
    }

    /// Align dense target indices against the prepared source. Every dynamic
    /// programming transition uses a constant-time table lookup.
    #[requires(!candidate.is_empty())]
    #[requires(candidate.iter().all(|index| *index < self.target_count()))]
    #[ensures(ret.is_finite())]
    pub fn raw_similarity_with_scratch(
        &self,
        candidate: &[usize],
        scratch: &mut AlineSimilarityScratch,
    ) -> f64 {
        let target_count = self.target_count();
        let target_pair_count = target_count
            .checked_mul(target_count)
            .expect("the prepared table invariant guarantees a representable target-pair count");
        let source_pair_count = self.source_len.saturating_sub(1);
        let row_width = self.source_len + 1;
        scratch.previous_previous.resize(row_width, 0.0);
        scratch.previous.resize(row_width, 0.0);
        scratch.current.resize(row_width, 0.0);
        for (source_index, cell) in scratch.previous.iter_mut().enumerate() {
            *cell = source_index as f64 * self.c_flank;
        }

        for candidate_index in 1..=candidate.len() {
            let target = candidate[candidate_index - 1];
            scratch.current[0] = candidate_index as f64 * self.c_skip;
            for source_index in 1..=self.source_len {
                let substitute = scratch.previous[source_index - 1]
                    + self.substitution[target * self.source_len + source_index - 1];
                let skip_candidate = scratch.previous[source_index] + self.c_skip;
                let skip_source = scratch.current[source_index - 1] + self.c_skip;
                let expand_source = if source_index >= 2 {
                    scratch.previous[source_index - 2]
                        + self.target_to_source_pair[target * source_pair_count + source_index - 2]
                } else {
                    f64::NEG_INFINITY
                };
                let expand_candidate = if candidate_index >= 2 {
                    let left_target = candidate[candidate_index - 2];
                    scratch.previous_previous[source_index - 1]
                        + self.source_to_target_pair[(source_index - 1) * target_pair_count
                            + left_target * target_count
                            + target]
                } else {
                    f64::NEG_INFINITY
                };
                scratch.current[source_index] = substitute
                    .max(skip_candidate)
                    .max(skip_source)
                    .max(expand_source)
                    .max(expand_candidate);
            }
            std::mem::swap(&mut scratch.previous_previous, &mut scratch.previous);
            std::mem::swap(&mut scratch.previous, &mut scratch.current);
        }

        scratch
            .previous
            .iter()
            .enumerate()
            .map(|(source_index, score)| {
                score + (self.source_len - source_index) as f64 * self.c_flank
            })
            .fold(f64::NEG_INFINITY, f64::max)
    }
}

impl PreparedAlineTargetInventory {
    #[requires(true)]
    #[ensures(ret == self.targets.len())]
    pub fn target_count(&self) -> usize {
        self.targets.len()
    }

    #[requires(index < self.target_count())]
    #[ensures(ret == self.targets[index])]
    pub fn target(&self, index: usize) -> PronunciationTargetId {
        self.targets[index]
    }

    /// Align two sequences of dense indices into this target inventory.
    /// Every transition is a fixed-size table lookup; target realization
    /// counts do not affect this loop.
    #[requires(!candidate.is_empty())]
    #[requires(!source.is_empty())]
    #[requires(candidate.iter().all(|index| *index < self.target_count()))]
    #[requires(source.iter().all(|index| *index < self.target_count()))]
    #[ensures(ret.is_finite())]
    pub fn raw_similarity_with_scratch(
        &self,
        candidate: &[usize],
        source: &[usize],
        scratch: &mut AlineSimilarityScratch,
    ) -> f64 {
        let target_count = self.target_count();
        let target_pair_count = target_count
            .checked_mul(target_count)
            .expect("the target inventory invariant guarantees a representable pair count");
        let row_width = source.len() + 1;
        scratch.previous_previous.resize(row_width, 0.0);
        scratch.previous.resize(row_width, 0.0);
        scratch.current.resize(row_width, 0.0);
        for (source_index, cell) in scratch.previous.iter_mut().enumerate() {
            *cell = source_index as f64 * self.c_flank;
        }

        for candidate_index in 1..=candidate.len() {
            let candidate_target = candidate[candidate_index - 1];
            scratch.current[0] = candidate_index as f64 * self.c_skip;
            for source_index in 1..=source.len() {
                let source_target = source[source_index - 1];
                let substitute = scratch.previous[source_index - 1]
                    + self.substitution[candidate_target * target_count + source_target];
                let skip_candidate = scratch.previous[source_index] + self.c_skip;
                let skip_source = scratch.current[source_index - 1] + self.c_skip;
                let expand_source = if source_index >= 2 {
                    let first_source = source[source_index - 2];
                    scratch.previous[source_index - 2]
                        + self.single_to_pair[candidate_target * target_pair_count
                            + first_source * target_count
                            + source_target]
                } else {
                    f64::NEG_INFINITY
                };
                let expand_candidate = if candidate_index >= 2 {
                    let first_candidate = candidate[candidate_index - 2];
                    scratch.previous_previous[source_index - 1]
                        + self.single_to_pair[source_target * target_pair_count
                            + first_candidate * target_count
                            + candidate_target]
                } else {
                    f64::NEG_INFINITY
                };
                scratch.current[source_index] = substitute
                    .max(skip_candidate)
                    .max(skip_source)
                    .max(expand_source)
                    .max(expand_candidate);
            }
            std::mem::swap(&mut scratch.previous_previous, &mut scratch.previous);
            std::mem::swap(&mut scratch.previous, &mut scratch.current);
        }

        scratch
            .previous
            .iter()
            .enumerate()
            .map(|(source_index, score)| {
                score + (source.len() - source_index) as f64 * self.c_flank
            })
            .fold(f64::NEG_INFINITY, f64::max)
    }

    #[requires(!sequence.is_empty())]
    #[requires(sequence.iter().all(|index| *index < self.target_count()))]
    #[ensures(ret.is_finite() && ret > 0.0)]
    pub fn self_similarity_with_scratch(
        &self,
        sequence: &[usize],
        scratch: &mut AlineSimilarityScratch,
    ) -> f64 {
        self.raw_similarity_with_scratch(sequence, sequence, scratch)
    }
}

/// Prepare one local sound-search query for fixed-cost scoring of target
/// candidates.
///
/// Callers that have no deadline pass [`CancellationToken::never`]. A set
/// flag drops the partial tables and returns [`jbotci_interrupt::Interrupted`].
/// The expansion table is one row per query phone, and that row is the long
/// part of this function. Each row loads the flag before it is built.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|prepared| prepared.query_len > 0) || ret.is_err())]
pub fn prepare_sound_query(
    query: &SoundQuerySequence,
    cancellation: &CancellationToken,
) -> Result<PreparedAlineQuery, jbotci_interrupt::Interrupted> {
    // A flag that is already set must not allocate the tables.
    if cancellation.is_cancelled_entry() {
        return Err(jbotci_interrupt::Interrupted);
    }
    let query_units = match query.as_data() {
        data!(SoundQuerySequence::Concrete(sequence)) => sequence
            .segments()
            .iter()
            .copied()
            .map(PronunciationUnit::concrete)
            .collect::<Vec<_>>(),
        data!(SoundQuerySequence::Targets(sequence)) => sequence
            .targets()
            .iter()
            .copied()
            .map(PronunciationUnit::target)
            .collect::<Vec<_>>(),
    };
    let target_count = PRONUNCIATION_TARGET_COUNT;
    let query_len = query_units.len();
    let target_pair_count = target_count
        .checked_mul(target_count)
        .expect("the static target inventory has a representable pair count");
    let mut substitution = Vec::with_capacity(target_count * query_len);
    let mut target_to_query_pair = Vec::with_capacity(target_count * query_len.saturating_sub(1));
    let mut query_to_target_pair = Vec::with_capacity(target_pair_count * query_len);
    {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "phonetic.prepare",
        ));
        for target_index in 0..target_count {
            let target = PronunciationUnit::target(PronunciationTargetId::from_static_index(
                target_index as u16,
            ));
            substitution.extend(
                query_units
                    .iter()
                    .copied()
                    .map(|query| maximized_substitution_score(target, query)),
            );
            target_to_query_pair.extend(
                query_units
                    .windows(2)
                    .map(|pair| maximized_expansion_score(target, pair[0], pair[1])),
            );
        }

        for query in query_units.iter().copied() {
            // This row is every target pair for one query phone. A set flag
            // drops the rows already stored instead of finishing the table.
            if cancellation.is_cancelled() {
                return Err(jbotci_interrupt::Interrupted);
            }
            for first_index in 0..target_count {
                let first = PronunciationUnit::target(PronunciationTargetId::from_static_index(
                    first_index as u16,
                ));
                query_to_target_pair.extend((0..target_count).map(|second_index| {
                    maximized_expansion_score(
                        query,
                        first,
                        PronunciationUnit::target(PronunciationTargetId::from_static_index(
                            second_index as u16,
                        )),
                    )
                }));
            }
        }
    }

    Ok(new!(PreparedAlineQuery {
        target_count,
        query_len,
        substitution,
        target_to_query_pair,
        query_to_target_pair,
        query_self_similarity: query.self_similarity(),
    }))
}

impl PreparedAlineQuery {
    /// Return normalized local ALINE similarity for one target candidate.
    #[requires(true)]
    #[ensures((0.0..=1.0).contains(&ret))]
    pub fn similarity_with_scratch(
        &self,
        candidate: PronunciationTargetSequenceView<'_>,
        scratch: &mut AlineSimilarityScratch,
    ) -> f64 {
        let raw = self.raw_similarity_with_scratch(candidate.targets, scratch);
        (2.0 * raw / (candidate.self_similarity + self.query_self_similarity)).clamp(0.0, 1.0)
    }

    /// Raw local ALINE similarity. Every transition is a fixed-size lookup.
    #[requires(!candidate.is_empty())]
    #[ensures(ret.is_finite())]
    fn raw_similarity_with_scratch(
        &self,
        candidate: &[PronunciationTargetId],
        scratch: &mut AlineSimilarityScratch,
    ) -> f64 {
        let target_count = self.target_count;
        let target_pair_count = target_count
            .checked_mul(target_count)
            .expect("the prepared query invariant guarantees a representable pair count");
        let query_pair_count = self.query_len.saturating_sub(1);
        let row_width = self.query_len + 1;
        scratch.previous_previous.resize(row_width, 0.0);
        scratch.previous.resize(row_width, 0.0);
        scratch.current.resize(row_width, 0.0);
        scratch.previous.fill(0.0);

        let mut has_previous_previous = false;
        let mut best: f64 = 0.0;
        let mut table_cells = 0usize;
        // One call fills one table. The predicted size is the product of both
        // lengths. Cell notes count writes so a second pass is visible.
        note_aline_table(candidate.len(), self.query_len);
        for candidate_index in 0..candidate.len() {
            let candidate_target = candidate[candidate_index].get() as usize;
            scratch.current[0] = 0.0;
            for query_index in 1..=self.query_len {
                let delete_candidate = scratch.previous[query_index] + ALINE_SKIP_SCORE;
                let insert_query = scratch.current[query_index - 1] + ALINE_SKIP_SCORE;
                let substitute = scratch.previous[query_index - 1]
                    + self.substitution[candidate_target * self.query_len + query_index - 1];
                let compress_candidate = if has_previous_previous && candidate_index > 0 {
                    let first_candidate = candidate[candidate_index - 1].get() as usize;
                    scratch.previous_previous[query_index - 1]
                        + self.query_to_target_pair[(query_index - 1) * target_pair_count
                            + first_candidate * target_count
                            + candidate_target]
                } else {
                    0.0
                };
                let expand_query = if query_index > 1 {
                    scratch.previous[query_index - 2]
                        + self.target_to_query_pair
                            [candidate_target * query_pair_count + query_index - 2]
                } else {
                    0.0
                };
                let cell = delete_candidate
                    .max(insert_query)
                    .max(substitute)
                    .max(compress_candidate)
                    .max(expand_query)
                    .max(0.0);
                scratch.current[query_index] = cell;
                best = best.max(cell);
                table_cells = table_cells.saturating_add(1);
                note_aline_table_cell();
            }
            std::mem::swap(&mut scratch.previous_previous, &mut scratch.previous);
            std::mem::swap(&mut scratch.previous, &mut scratch.current);
            has_previous_previous = true;
        }
        debug_assert_eq!(
            table_cells,
            candidate.len().saturating_mul(self.query_len),
            "ALINE similarity writes one cell per candidate-by-query position"
        );
        best
    }
}

/// Record one similarity table and its predicted cell count.
#[inline(always)]
#[requires(true)]
#[ensures(true)]
fn note_aline_table(candidate_len: usize, query_len: usize) {
    #[cfg(feature = "aline_work_counter")]
    {
        ALINE_CALLS.with(|calls| calls.set(calls.get().saturating_add(1)));
        let cells = (candidate_len as u64).saturating_mul(query_len as u64);
        ALINE_EXPECTED.with(|expected| expected.set(expected.get().saturating_add(cells)));
    }
    #[cfg(not(feature = "aline_work_counter"))]
    {
        let _ = (candidate_len, query_len);
    }
}

/// Record one written cell of a similarity table.
#[inline(always)]
#[requires(true)]
#[ensures(true)]
fn note_aline_table_cell() {
    #[cfg(feature = "aline_work_counter")]
    ALINE_CELLS.with(|cells| cells.set(cells.get().saturating_add(1)));
}

#[cfg(feature = "aline_work_counter")]
thread_local! {
    static ALINE_CELLS: Cell<u64> = const { Cell::new(0) };
    static ALINE_EXPECTED: Cell<u64> = const { Cell::new(0) };
    static ALINE_CALLS: Cell<u64> = const { Cell::new(0) };
}

/// Return cells written, cells predicted from table shapes, and tables filled,
/// then reset all three counts to zero. Normal builds do not compile this counter.
#[cfg(feature = "aline_work_counter")]
#[doc(hidden)]
#[requires(true)]
#[ensures(ret.0 == old(ALINE_CELLS.with(Cell::get)))]
#[ensures(ret.1 == old(ALINE_EXPECTED.with(Cell::get)))]
#[ensures(ret.2 == old(ALINE_CALLS.with(Cell::get)))]
#[ensures(ALINE_CELLS.with(Cell::get) == 0)]
#[ensures(ALINE_EXPECTED.with(Cell::get) == 0)]
#[ensures(ALINE_CALLS.with(Cell::get) == 0)]
pub fn take_aline_work() -> (u64, u64, u64) {
    let cells = ALINE_CELLS.with(|cells| cells.replace(0));
    let expected = ALINE_EXPECTED.with(|expected| expected.replace(0));
    let calls = ALINE_CALLS.with(|calls| calls.replace(0));
    (cells, expected, calls)
}

#[invariant(::InvalidValue { parameter, reason } => !parameter.is_empty() && !reason.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AlineParameterError {
    InvalidValue { parameter: String, reason: String },
}

impl std::fmt::Display for AlineParameterError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let data!(AlineParameterError::InvalidValue { parameter, reason }) = self.as_data();
        write!(formatter, "invalid ALINE parameter `{parameter}`: {reason}")
    }
}

impl std::error::Error for AlineParameterError {}

#[requires(!parameter.is_empty())]
#[requires(!reason.is_empty())]
#[ensures(matches!(ret.as_data(), data!(AlineParameterError::InvalidValue { .. })))]
fn invalid_parameter(parameter: &str, reason: &str) -> AlineParameterError {
    new!(AlineParameterError::InvalidValue {
        parameter: parameter.to_owned(),
        reason: reason.to_owned(),
    })
}

#[requires(!parameter.is_empty())]
#[ensures(ret.is_ok() -> value.is_finite())]
fn validate_finite(parameter: &str, value: f64) -> Result<(), AlineParameterError> {
    if value.is_finite() {
        Ok(())
    } else {
        Err(invalid_parameter(parameter, "must be finite"))
    }
}

#[requires(!parameter.is_empty())]
#[ensures(ret.is_ok() -> (value.is_finite() && value >= 0.0))]
fn validate_nonnegative_finite(parameter: &str, value: f64) -> Result<(), AlineParameterError> {
    validate_finite(parameter, value)?;
    if value < 0.0 {
        Err(invalid_parameter(parameter, "must be nonnegative"))
    } else {
        Ok(())
    }
}

#[invariant((self.as_data().0 as usize) < IPA_SEGMENT_SYMBOLS.len())]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct IpaSegmentId(u16);

impl IpaSegmentId {
    #[requires(true)]
    #[ensures(true)]
    pub const fn from_static_index(index: u16) -> Self {
        assert!(
            (index as usize) < IPA_SEGMENT_SYMBOLS.len(),
            "static IPA segment id must index IPA_SEGMENT_SYMBOLS"
        );
        Self(data!(IpaSegmentId(index)))
    }

    #[requires(true)]
    #[ensures((ret as usize) < IPA_SEGMENT_SYMBOLS.len())]
    pub fn get(self) -> u16 {
        self.as_data().0
    }
}

/// Dense identifier for one Lojban pronunciation target.
///
/// Most targets admit exactly one concrete IPA realization. The additional
/// target for Lojban `r` admits every consonantal rhotic that CLL 3.2 treats
/// as equally acceptable. Keeping this distinct from [`IpaSegmentId`] ensures
/// that concrete observations retain their actual ALINE features.
#[invariant((self.as_data().0 as usize) < PRONUNCIATION_TARGET_COUNT)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct PronunciationTargetId(u16);

impl PronunciationTargetId {
    #[requires(true)]
    #[ensures(true)]
    pub const fn from_static_index(index: u16) -> Self {
        assert!(
            (index as usize) < PRONUNCIATION_TARGET_COUNT,
            "static pronunciation target id must index the target inventory"
        );
        Self(data!(PronunciationTargetId(index)))
    }

    /// Construct the singleton target for one concrete IPA segment.
    #[requires(true)]
    #[ensures(ret.realization_count() == 1)]
    #[ensures(ret.realization(0) == Some(segment))]
    pub fn concrete(segment: IpaSegmentId) -> Self {
        Self::from_static_index(segment.get())
    }

    #[requires(true)]
    #[ensures((ret as usize) < PRONUNCIATION_TARGET_COUNT)]
    pub fn get(self) -> u16 {
        self.as_data().0
    }

    #[requires(true)]
    #[ensures(ret > 0)]
    pub fn realization_count(self) -> usize {
        if self == lojban_r_pronunciation_target() {
            LOJBAN_R_REALIZATIONS.len()
        } else {
            1
        }
    }

    #[requires(true)]
    #[ensures(ret.is_some() == (index < self.realization_count()))]
    pub fn realization(self, index: usize) -> Option<IpaSegmentId> {
        if self == lojban_r_pronunciation_target() {
            LOJBAN_R_REALIZATIONS.get(index).copied()
        } else {
            (index == 0).then(|| IpaSegmentId::from_static_index(self.get()))
        }
    }
}

#[invariant(!segments.is_empty())]
#[invariant(self_similarity.is_finite())]
#[invariant(*self_similarity > 0.0)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct IpaTokenSequenceView<'a> {
    pub segments: &'a [IpaSegmentId],
    pub self_similarity: f64,
}

impl<'a> IpaTokenSequenceView<'a> {
    #[requires(!segments.is_empty())]
    #[requires(self_similarity.is_finite())]
    #[requires(self_similarity > 0.0)]
    #[ensures(ret.segment_count() == segments.len())]
    pub fn new(segments: &'a [IpaSegmentId], self_similarity: f64) -> Self {
        new!(IpaTokenSequenceView {
            segments,
            self_similarity,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn from_static_parts(segments: &'a [IpaSegmentId], self_similarity: f64) -> Self {
        assert!(
            !segments.is_empty(),
            "static IPA token sequence must contain at least one segment"
        );
        assert!(
            self_similarity.is_finite(),
            "static IPA token sequence self-similarity must be finite"
        );
        assert!(
            self_similarity > 0.0,
            "static IPA token sequence self-similarity must be positive"
        );
        Self(data!(IpaTokenSequenceView {
            segments,
            self_similarity,
        }))
    }

    #[requires(true)]
    #[ensures(ret == self.segments.len())]
    pub fn segment_count(self) -> usize {
        self.segments.len()
    }
}

#[invariant(!segments.is_empty())]
#[invariant(self_similarity.is_finite())]
#[invariant(*self_similarity > 0.0)]
#[expensive_invariant(*self_similarity == aline_raw_similarity(segments, segments))]
#[derive(Debug, Clone, PartialEq)]
pub struct IpaTokenSequence {
    segments: Vec<IpaSegmentId>,
    self_similarity: f64,
}

impl IpaTokenSequence {
    #[requires(true)]
    #[ensures(ret == self.segments.len())]
    pub fn segment_count(&self) -> usize {
        self.segments.len()
    }

    #[requires(true)]
    #[ensures(ret.len() == self.segments.len())]
    pub fn segments(&self) -> &[IpaSegmentId] {
        &self.segments
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn self_similarity(&self) -> f64 {
        self.self_similarity
    }

    #[requires(true)]
    #[ensures(ret.segment_count() == self.segment_count())]
    pub fn view(&self) -> IpaTokenSequenceView<'_> {
        IpaTokenSequenceView::new(&self.segments, self.self_similarity)
    }
}

#[invariant(!targets.is_empty())]
#[invariant(self_similarity.is_finite())]
#[invariant(*self_similarity > 0.0)]
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PronunciationTargetSequenceView<'a> {
    pub targets: &'a [PronunciationTargetId],
    pub self_similarity: f64,
}

impl<'a> PronunciationTargetSequenceView<'a> {
    #[requires(!targets.is_empty())]
    #[requires(self_similarity.is_finite() && self_similarity > 0.0)]
    #[ensures(ret.target_count() == targets.len())]
    pub fn new(targets: &'a [PronunciationTargetId], self_similarity: f64) -> Self {
        new!(PronunciationTargetSequenceView {
            targets,
            self_similarity,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn from_static_parts(
        targets: &'a [PronunciationTargetId],
        self_similarity: f64,
    ) -> Self {
        assert!(
            !targets.is_empty(),
            "static pronunciation target sequence must not be empty"
        );
        assert!(
            self_similarity.is_finite() && self_similarity > 0.0,
            "static pronunciation target self-similarity must be positive and finite"
        );
        Self(data!(PronunciationTargetSequenceView {
            targets,
            self_similarity,
        }))
    }

    #[requires(true)]
    #[ensures(ret == self.targets.len())]
    pub fn target_count(self) -> usize {
        self.targets.len()
    }
}

#[invariant(!targets.is_empty())]
#[invariant(self_similarity.is_finite())]
#[invariant(*self_similarity > 0.0)]
#[expensive_invariant(*self_similarity == target_raw_similarity(targets, targets))]
#[derive(Debug, Clone, PartialEq)]
pub struct PronunciationTargetSequence {
    targets: Vec<PronunciationTargetId>,
    self_similarity: f64,
}

impl PronunciationTargetSequence {
    #[requires(true)]
    #[ensures(ret == self.targets.len())]
    pub fn target_count(&self) -> usize {
        self.targets.len()
    }

    #[requires(true)]
    #[ensures(ret.len() == self.targets.len())]
    pub fn targets(&self) -> &[PronunciationTargetId] {
        &self.targets
    }

    #[requires(true)]
    #[ensures(ret.is_finite() && ret > 0.0)]
    pub fn self_similarity(&self) -> f64 {
        self.self_similarity
    }

    #[requires(true)]
    #[ensures(ret.target_count() == self.target_count())]
    pub fn view(&self) -> PronunciationTargetSequenceView<'_> {
        PronunciationTargetSequenceView::new(&self.targets, self.self_similarity)
    }
}

#[invariant(::Concrete(sequence) => sequence.segment_count() > 0)]
#[invariant(::Targets(sequence) => sequence.target_count() > 0)]
#[derive(Debug, Clone, PartialEq)]
pub enum SoundQuerySequence {
    Concrete(IpaTokenSequence),
    Targets(PronunciationTargetSequence),
}

impl SoundQuerySequence {
    #[requires(true)]
    #[ensures(ret.is_finite() && ret > 0.0)]
    pub fn self_similarity(&self) -> f64 {
        match self.as_data() {
            data!(SoundQuerySequence::Concrete(sequence)) => sequence.self_similarity(),
            data!(SoundQuerySequence::Targets(sequence)) => sequence.self_similarity(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
#[invariant(true)]
pub struct IpaTokenizedText {
    pub ipa: String,
    pub token_sequence: IpaTokenSequence,
}

/// Canonical IPA and scoring targets for the same parsed Lojban text.
#[invariant(!tokenized.ipa.is_empty())]
#[invariant(tokenized.token_sequence.segment_count() == targets.target_count())]
#[derive(Debug, Clone, PartialEq)]
pub struct LojbanPronunciation {
    pub tokenized: IpaTokenizedText,
    pub targets: PronunciationTargetSequence,
}

#[derive(Debug, Default, Clone, PartialEq)]
#[invariant(true)]
pub struct AlineSimilarityScratch {
    previous_previous: Vec<f64>,
    previous: Vec<f64>,
    current: Vec<f64>,
}

/// Source-specific ALINE operation scores for a fixed dense target inventory.
///
/// Preparing these tables moves feature-distance and vowel-penalty arithmetic
/// out of callers that align many short candidates against the same source.
/// Target realization-set maxima are resolved at this boundary, preserving one
/// constant-time lookup per candidate-loop transition.
#[invariant(*target_count > 0)]
#[invariant(*source_len > 0)]
#[invariant((*target_count).checked_mul(*source_len) == Some(substitution.len()))]
#[invariant((*target_count).checked_mul(source_len.saturating_sub(1)) == Some(target_to_source_pair.len()))]
#[invariant((*target_count).checked_mul(*target_count).and_then(|count| count.checked_mul(*source_len)) == Some(source_to_target_pair.len()))]
#[invariant(c_skip.is_finite() && *c_skip <= 0.0)]
#[invariant(c_flank.is_finite() && *c_flank >= *c_skip && *c_flank <= 0.0)]
#[expensive_invariant(substitution.iter().all(|score| score.is_finite()) && target_to_source_pair.iter().all(|score| score.is_finite()) && source_to_target_pair.iter().all(|score| score.is_finite()))]
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedAlineSource {
    target_count: usize,
    source_len: usize,
    substitution: Vec<f64>,
    target_to_source_pair: Vec<f64>,
    source_to_target_pair: Vec<f64>,
    c_skip: f64,
    c_flank: f64,
}

/// Target-to-target ALINE operation tables for a caller-defined dense target
/// inventory. Realization-set maxima are fully resolved while constructing
/// this value, so dynamic-programming transitions remain fixed-size lookups.
#[invariant(!targets.is_empty())]
#[invariant(targets.len().checked_mul(targets.len()) == Some(substitution.len()))]
#[invariant(targets.len().checked_mul(targets.len()).and_then(|count| count.checked_mul(targets.len())) == Some(single_to_pair.len()))]
#[invariant(c_skip.is_finite() && *c_skip <= 0.0)]
#[invariant(c_flank.is_finite() && *c_flank >= *c_skip && *c_flank <= 0.0)]
#[expensive_invariant(targets.iter().enumerate().all(|(index, target)| !targets[..index].contains(target)))]
#[expensive_invariant(substitution.iter().all(|score| score.is_finite()) && single_to_pair.iter().all(|score| score.is_finite()))]
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedAlineTargetInventory {
    targets: Vec<PronunciationTargetId>,
    substitution: Vec<f64>,
    single_to_pair: Vec<f64>,
    c_skip: f64,
    c_flank: f64,
}

/// Request-specific local-ALINE tables for comparing many Lojban target
/// sequences with one concrete or target query.
#[invariant(*target_count == PRONUNCIATION_TARGET_COUNT)]
#[invariant(*query_len > 0)]
#[invariant((*target_count).checked_mul(*query_len) == Some(substitution.len()))]
#[invariant((*target_count).checked_mul(query_len.saturating_sub(1)) == Some(target_to_query_pair.len()))]
#[invariant((*target_count).checked_mul(*target_count).and_then(|count| count.checked_mul(*query_len)) == Some(query_to_target_pair.len()))]
#[invariant(query_self_similarity.is_finite() && *query_self_similarity > 0.0)]
#[expensive_invariant(substitution.iter().all(|score| score.is_finite()) && target_to_query_pair.iter().all(|score| score.is_finite()) && query_to_target_pair.iter().all(|score| score.is_finite()))]
#[derive(Debug, Clone, PartialEq)]
pub struct PreparedAlineQuery {
    target_count: usize,
    query_len: usize,
    substitution: Vec<f64>,
    target_to_query_pair: Vec<f64>,
    query_to_target_pair: Vec<f64>,
    query_self_similarity: f64,
}

#[invariant(::Concrete(segment) => ((*segment).get() as usize) < IPA_SEGMENT_SYMBOLS.len())]
#[invariant(::Target(target) => ((*target).get() as usize) < PRONUNCIATION_TARGET_COUNT)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PronunciationUnit {
    Concrete(IpaSegmentId),
    Target(PronunciationTargetId),
}

impl PronunciationUnit {
    #[requires(true)]
    #[ensures(matches!(ret.as_data(), data!(PronunciationUnit::Concrete(value)) if *value == segment))]
    fn concrete(segment: IpaSegmentId) -> Self {
        new!(PronunciationUnit::Concrete(segment))
    }

    #[requires(true)]
    #[ensures(matches!(ret.as_data(), data!(PronunciationUnit::Target(value)) if *value == target))]
    fn target(target: PronunciationTargetId) -> Self {
        new!(PronunciationUnit::Target(target))
    }

    #[requires(true)]
    #[ensures(ret > 0)]
    fn realization_count(self) -> usize {
        match self.as_data() {
            data!(PronunciationUnit::Concrete(_)) => 1,
            data!(PronunciationUnit::Target(target)) => target.realization_count(),
        }
    }

    #[requires(index < self.realization_count())]
    #[ensures(true)]
    fn realization(self, index: usize) -> IpaSegmentId {
        match self.as_data() {
            data!(PronunciationUnit::Concrete(segment)) => {
                debug_assert_eq!(index, 0);
                *segment
            }
            data!(PronunciationUnit::Target(target)) => target
                .realization(index)
                .expect("the precondition bounds the realization index"),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
#[invariant(true)]
struct AlineFeatures {
    is_consonant: bool,
    syllabic_value: f64,
    place_value: f64,
    manner_value: f64,
    voice_value: f64,
    nasal_value: f64,
    retroflex_value: f64,
    lateral_value: f64,
    aspirated_value: f64,
    high_value: f64,
    back_value: f64,
    round_value: f64,
    long_value: f64,
}

#[invariant(::Word { .. } => true)]
#[invariant(::Verbatim(_) => true)]
enum IpaSurfaceChunk<'word> {
    Word {
        word: &'word Word,
        leading_pause_context: LeadingPauseContext,
    },
    Verbatim(&'word Verbatim),
}

#[invariant(true)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum BoundaryWordKind {
    Cmevla,
    Brivla,
    Cy,
    Other,
}

#[invariant(::Word => *kind != BoundaryWordKind::Cmevla || *leading_pause)]
#[invariant(::Verbatim => true)]
#[derive(Clone, Copy)]
enum BoundaryFacts {
    Word {
        kind: BoundaryWordKind,
        leading_pause: bool,
        final_stress: bool,
    },
    Verbatim,
}

#[invariant(true)]
struct AttributedBoundary<'a> {
    facts: BoundaryFacts,
    span: &'a SourceSpan,
}

#[invariant(::Parsed(syllables) => !syllables.is_empty())]
#[invariant(::CommaDivided(syllables) => !syllables.is_empty())]
enum WordSyllables<'a> {
    Parsed(Vec<String>),
    CommaDivided(Vec<&'a str>),
}

impl WordSyllables<'_> {
    #[requires(true)]
    #[ensures(ret > 0)]
    fn len(&self) -> usize {
        match self.as_data() {
            data!(WordSyllables::Parsed(syllables)) => syllables.len(),
            data!(WordSyllables::CommaDivided(syllables)) => syllables.len(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn iter(&self) -> impl DoubleEndedIterator<Item = &str> {
        let (parsed, comma_divided) = match self.as_data() {
            data!(WordSyllables::Parsed(syllables)) => (syllables.as_slice(), &[][..]),
            data!(WordSyllables::CommaDivided(syllables)) => (&[][..], syllables.as_slice()),
        };
        parsed
            .iter()
            .map(String::as_str)
            .chain(comma_divided.iter().copied())
    }
}

#[invariant(::Syllabified => stress_index.is_none_or(|index| index < syllables.len()))]
#[invariant(::UnsyllabifiedCmevla(text) => !text.is_empty())]
enum WordPronunciation<'a> {
    Syllabified {
        syllables: WordSyllables<'a>,
        stress_index: Option<usize>,
    },
    UnsyllabifiedCmevla(&'a str),
}

#[invariant(::Word(_) => true)]
#[invariant(::Verbatim(text) => !text.text.is_empty())]
enum IpaPronunciation<'a> {
    Word(WordPronunciation<'a>),
    Verbatim(&'a Verbatim),
}

const ALINE_SKIP_SCORE: f64 = -10.0;
const ALINE_SUBSTITUTION_CEILING: f64 = 35.0;
const ALINE_EXPANSION_CEILING: f64 = 45.0;
const ALINE_VOWEL_PENALTY: f64 = 10.0;

const BILABIAL_SYMBOLS: &[&str] = &["p", "b", "m", "ʙ", "β", "ɸ"];
// The mixed bilabial-labiodental affricate pf follows its labiodental release on
// ALINE's single-valued place scale.
const LABIODENTAL_SYMBOLS: &[&str] = &["f", "v", "ʋ", "ɱ", "pf"];
const DENTAL_SYMBOLS: &[&str] = &["θ", "ð"];
// Kondrak's feature inventory has no velarization feature, so dark ɫ is
// intentionally identical to alveolar l rather than receiving an ad hoc value.
// The alveolar affricates ts and dz follow their alveolar release.
const ALVEOLAR_SYMBOLS: &[&str] = &[
    "t", "d", "n", "s", "z", "r", "l", "ɫ", "ɹ", "ɾ", "ɬ", "ɮ", "ts", "dz",
];
// Retroflex affricates use ALINE place 0.8 and the retroflex flag. The same flag
// is the closest ALINE analogue for both retroflex lateral ɭ and r-coloured
// vowels ɚ/ɝ, since the model has no separate vowel-rhoticity feature.
const RETROFLEX_SYMBOLS: &[&str] = &["ʈ", "ɖ", "ɳ", "ʂ", "ʐ", "ɻ", "ɽ", "ʈʂ", "ɖʐ", "ɭ", "ɚ", "ɝ"];
// The palato-alveolar affricates follow their palato-alveolar release.
const PALATO_ALVEOLAR_SYMBOLS: &[&str] = &["ʃ", "ʒ", "tʃ", "dʒ", "t͡ʃ", "d͡ʒ"];
// Alveolo-palatals receive place 0.725, the midpoint between ALINE's adjacent
// palato-alveolar (0.75) and palatal (0.70) positions.
const ALVEOLO_PALATAL_SYMBOLS: &[&str] = &["ɕ", "ʑ", "tɕ", "dʑ"];
const PALATAL_SYMBOLS: &[&str] = &["j", "c", "ɟ", "ɲ", "ç", "ʝ", "ɥ", "ʎ"];
const VELAR_SYMBOLS: &[&str] = &["k", "g", "x", "ɣ", "ŋ", "w", "ʍ", "ɰ"];
const UVULAR_SYMBOLS: &[&str] = &["q", "ɢ", "χ", "ʁ", "ʀ", "ɴ"];
const PHARYNGEAL_SYMBOLS: &[&str] = &["ħ", "ʕ"];
const GLOTTAL_SYMBOLS: &[&str] = &["h", "ɦ", "ʔ"];
const CONSONANT_PLACE_SETS: &[(&[&str], f64)] = &[
    (BILABIAL_SYMBOLS, 1.0),
    (LABIODENTAL_SYMBOLS, 0.95),
    (DENTAL_SYMBOLS, 0.9),
    (ALVEOLAR_SYMBOLS, 0.85),
    (RETROFLEX_SYMBOLS, 0.8),
    (PALATO_ALVEOLAR_SYMBOLS, 0.75),
    (ALVEOLO_PALATAL_SYMBOLS, 0.725),
    (PALATAL_SYMBOLS, 0.7),
    (VELAR_SYMBOLS, 0.6),
    (UVULAR_SYMBOLS, 0.5),
    (PHARYNGEAL_SYMBOLS, 0.3),
    (GLOTTAL_SYMBOLS, 0.1),
];
const AFFRICATE_SYMBOLS: &[&str] = &[
    "t͡ʃ", "d͡ʒ", "tʃ", "dʒ", "ts", "dz", "tɕ", "dʑ", "ʈʂ", "ɖʐ", "pf",
];
const TRILL_SYMBOLS: &[&str] = &["r", "ʀ", "ʙ"];
const TAP_SYMBOLS: &[&str] = &["ɾ", "ɽ"];
// ɥ shares j's palatal approximant features plus rounding; ʍ shares w's velar
// rounded approximant features but is deliberately absent from the voiced list.
const APPROXIMANT_SYMBOLS: &[&str] = &["j", "w", "ɥ", "ʍ", "ʋ", "ɹ", "ɻ", "ɰ"];
const FRICATIVE_SYMBOLS: &[&str] = &[
    "ɸ", "β", "f", "v", "θ", "ð", "s", "z", "ʃ", "ʒ", "ɕ", "ʑ", "ʂ", "ʐ", "ç", "ʝ", "x", "ɣ", "χ",
    "ʁ", "ħ", "ʕ", "h", "ɦ", "ɬ", "ɮ",
];
const VOICED_CONSONANT_SYMBOLS: &[&str] = &[
    "b", "d", "ɖ", "ɟ", "g", "ɢ", "m", "ɱ", "n", "ɳ", "ɲ", "ŋ", "ɴ", "ʙ", "r", "ʀ", "ɾ", "ɽ", "β",
    "v", "ð", "z", "ʒ", "ʑ", "ʐ", "ʝ", "ɣ", "ʁ", "ʕ", "ɦ", "ɮ", "ʋ", "ɹ", "ɻ", "ɰ", "j", "w", "ɥ",
    "l", "ɫ", "ɭ", "ʎ", "d͡ʒ", "dʒ", "dz", "dʑ", "ɖʐ",
];
const NASAL_SYMBOLS: &[&str] = &["m", "ɱ", "n", "ɳ", "ɲ", "ŋ", "ɴ"];
// ɭ is both retroflex and lateral; palatal ʎ and velarized ɫ remain laterals.
const LATERAL_SYMBOLS: &[&str] = &["l", "ɫ", "ɭ", "ʎ", "ɬ", "ɮ"];
// ALINE has no tenseness or near-high feature, so lax ɪ/ʊ/ʏ intentionally use
// the same high/front/back/round values as their close counterparts i/u/y.
const HIGH_VOWEL_SYMBOLS: &[&str] = &["i", "y", "ɨ", "ʉ", "ɯ", "u", "ɪ", "ʊ", "ʏ"];
const MID_VOWEL_SYMBOLS: &[&str] = &[
    "e", "ø", "ɘ", "ɵ", "ɤ", "o", "ə", "ɛ", "œ", "ɜ", "ɞ", "ʌ", "ɔ", "ɚ", "ɝ",
];
const FRONT_VOWEL_SYMBOLS: &[&str] = &["i", "y", "ɪ", "ʏ", "e", "ø", "ɛ", "œ", "æ", "a", "ɶ"];
// Mid-central ɚ/ɝ share ə's height and backness; their r-colouring is carried by
// RETROFLEX_SYMBOLS because ALINE has no vowel-rhoticity feature.
const CENTRAL_VOWEL_SYMBOLS: &[&str] = &["ɨ", "ʉ", "ɘ", "ɵ", "ə", "ɜ", "ɞ", "ɐ", "ä", "ɚ", "ɝ"];
// Round is compared only for vowels by ALINE, but keeping it accurate on ɥ, w,
// and ʍ makes the derived feature vectors faithful to the rounded glides.
const ROUNDED_SYMBOLS: &[&str] = &[
    "y", "ʏ", "ʉ", "u", "ʊ", "ø", "ɵ", "o", "œ", "ɞ", "ɔ", "ɶ", "ɒ", "ɥ", "w", "ʍ",
];

// This is a real-IPA inventory. The historical Kondrak ASCII stand-ins
// I/U/E/O/N/R/B had no producer outside this table and duplicated IPA entries.
const IPA_SEGMENT_SYMBOLS: &[&str] = &[
    "p", "b", "m", "ʙ", "β", "ɸ", "f", "v", "ʋ", "ɱ", "θ", "ð", "t", "d", "n", "s", "z", "r", "l",
    "ɹ", "ɾ", "ɬ", "ɮ", "ʈ", "ɖ", "ɳ", "ʂ", "ʐ", "ɻ", "ɽ", "ʃ", "ʒ", "j", "c", "ɟ", "ɲ", "ç", "ʝ",
    "k", "g", "x", "ɣ", "ŋ", "w", "ɰ", "q", "ɢ", "χ", "ʁ", "ʀ", "ɴ", "ħ", "ʕ", "h", "ɦ", "ʔ", "t͡ʃ",
    "d͡ʒ", "tʃ", "dʒ", "ts", "dz", "i", "y", "ɨ", "ʉ", "ɯ", "u", "e", "ø", "ɘ", "ɵ", "ɤ", "o", "ə",
    "ɛ", "œ", "ɜ", "ɞ", "ʌ", "ɔ", "æ", "ɐ", "a", "ɶ", "ä", "ɑ", "ɒ", "iː", "yː", "ɨː", "ʉː", "ɯː",
    "uː", "eː", "øː", "ɘː", "ɵː", "ɤː", "oː", "əː", "ɛː", "œː", "ɜː", "ɞː", "ʌː", "ɔː", "æː", "ɐː",
    "aː", "ɶː", "äː", "ɑː", "ɒː",
    // Aspiration and breathy voice are contrastively notated on plosives and affricates.
    "pʰ", "bʰ", "tʰ", "dʰ", "ʈʰ", "ɖʰ", "cʰ", "ɟʰ", "kʰ", "gʰ", "qʰ", "ɢʰ", "tʃʰ", "dʒʰ", "tsʰ",
    "dzʰ",
    // Source-language IPA accepted by gimfihi. New entries stay append-only so
    // generated dictionary segment IDs are rebuilt rather than silently reused.
    "ɕ", "ʑ", "tɕ", "dʑ", "ʈʂ", "ɖʐ", "pf", "tɕʰ", "dʑʰ", "ʈʂʰ", "ɖʐʰ", "ɥ", "ʍ", "ɫ", "ɭ", "ʎ",
    "ɪ", "ʊ", "ʏ", "ɚ", "ɝ",
];

const PRONUNCIATION_TARGET_COUNT: usize = IPA_SEGMENT_SYMBOLS.len() + 1;
const LOJBAN_R_TARGET_INDEX: u16 = IPA_SEGMENT_SYMBOLS.len() as u16;

const CONSONANT_RELEVANT_FEATURES: &[AlineFeature] = &[
    AlineFeature::Syllabic,
    AlineFeature::Manner,
    AlineFeature::Voice,
    AlineFeature::Nasal,
    AlineFeature::Retroflex,
    AlineFeature::Lateral,
    AlineFeature::Aspirated,
    AlineFeature::Place,
];

const VOWEL_RELEVANT_FEATURES: &[AlineFeature] = &[
    AlineFeature::Syllabic,
    AlineFeature::Nasal,
    AlineFeature::Retroflex,
    AlineFeature::High,
    AlineFeature::Back,
    AlineFeature::Round,
    AlineFeature::Long,
];

static IPA_SEGMENT_FEATURES: ProcessTable<Vec<AlineFeatures>> = ProcessTable::new(|| {
    IPA_SEGMENT_SYMBOLS
        .iter()
        .map(|symbol| derive_aline_features(symbol))
        .collect()
});

static IPA_SEGMENT_NORMALIZED_SYMBOLS: ProcessTable<Vec<String>> = ProcessTable::new(|| {
    IPA_SEGMENT_SYMBOLS
        .iter()
        .map(|symbol| normalize_ipa_query(symbol))
        .collect()
});

static ALINE_PAIR_FEATURE_DIFFERENCES: ProcessTable<Vec<f64>> = ProcessTable::new(|| {
    let segment_count = IPA_SEGMENT_SYMBOLS.len();
    let mut differences = Vec::with_capacity(segment_count * segment_count);
    for left in IPA_SEGMENT_FEATURES.iter().copied() {
        for right in IPA_SEGMENT_FEATURES.iter().copied() {
            differences.push(feature_difference_from_features(left, right));
        }
    }
    differences
});

static ALINE_VOWEL_PENALTIES: ProcessTable<Vec<f64>> = ProcessTable::new(|| {
    IPA_SEGMENT_FEATURES
        .iter()
        .map(|features| {
            if features.is_consonant {
                0.0
            } else {
                ALINE_VOWEL_PENALTY
            }
        })
        .collect()
});

static LOJBAN_R_REALIZATIONS: ProcessTable<[IpaSegmentId; 7]> = ProcessTable::new(|| {
    ["r", "ɾ", "ɹ", "ʀ", "ɻ", "ʁ", "ɽ"].map(|symbol| {
        let index = IPA_SEGMENT_SYMBOLS
            .iter()
            .position(|candidate| *candidate == symbol)
            .expect("every accepted Lojban r realization is in the concrete IPA inventory");
        IpaSegmentId::from_static_index(index as u16)
    })
});

static LOJBAN_GISMU_LETTER_SEGMENTS: ProcessTable<[Option<IpaSegmentId>; 128]> =
    ProcessTable::new(|| {
        let mut segments = [None; 128];
        for letter in "bcdfgjklmnprstvxzaeiou".chars() {
            let index = IPA_SEGMENT_SYMBOLS
                .iter()
                .position(|symbol| match letter {
                    'c' => *symbol == "ʃ",
                    'j' => *symbol == "ʒ",
                    _ => symbol.chars().eq([letter]),
                })
                .expect("every Lojban gismu letter has an IPA segment");
            segments[letter as usize] = Some(IpaSegmentId::from_static_index(index as u16));
        }
        segments
    });

static LOJBAN_GISMU_LETTER_TARGETS: ProcessTable<[Option<PronunciationTargetId>; 128]> =
    ProcessTable::new(|| {
        let mut targets = [None; 128];
        for letter in "bcdfgjklmnprstvxzaeiou".chars() {
            targets[letter as usize] = Some(if letter == 'r' {
                lojban_r_pronunciation_target()
            } else {
                PronunciationTargetId::concrete(
                    lojban_gismu_letter_to_ipa_segment(letter)
                        .expect("every Lojban gismu letter has a concrete IPA segment"),
                )
            });
        }
        targets
    });

#[requires(true)]
#[ensures(true)]
pub const fn lojban_r_pronunciation_target() -> PronunciationTargetId {
    PronunciationTargetId::from_static_index(LOJBAN_R_TARGET_INDEX)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|sequence| sequence.segment_count() > 0) || ret.is_err())]
pub fn sound_query_to_token_sequence(
    raw_query: &str,
    cancellation: &CancellationToken,
) -> Result<IpaTokenSequence, PhoneticError> {
    let ipa = sound_query_to_ipa(raw_query, cancellation)?;
    tokenize_ipa_text(&ipa)
}

/// Parse a sound-search query without erasing whether it is a concrete IPA
/// observation or a Lojban pronunciation target sequence.
///
/// An unbracketed query is segmented with `cancellation`. A bracketed IPA
/// query does not segment. Callers that have no deadline pass
/// [`CancellationToken::never`].
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|sequence| sequence.self_similarity() > 0.0) || ret.is_err())]
pub fn sound_query_to_sequence(
    raw_query: &str,
    cancellation: &CancellationToken,
) -> Result<SoundQuerySequence, PhoneticError> {
    match bracketed_ipa_query(raw_query)? {
        Some(ipa) => {
            tokenize_ipa_text(&ipa).map(|sequence| new!(SoundQuerySequence::Concrete(sequence)))
        }
        None => lojban_text_to_pronunciation_targets(raw_query, cancellation)
            .map(|sequence| new!(SoundQuerySequence::Targets(sequence))),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.trim().is_empty()) || ret.is_err())]
pub fn sound_query_to_ipa(
    raw_query: &str,
    cancellation: &CancellationToken,
) -> Result<String, PhoneticError> {
    match bracketed_ipa_query(raw_query)? {
        Some(ipa) => Ok(ipa),
        None => lojban_text_to_ipa(raw_query, cancellation),
    }
}

/// Render Lojban text as IPA.
///
/// Callers that have no deadline pass [`CancellationToken::never`]. An
/// interrupt is [`PhoneticError::Interrupted`], not a morphology message.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.trim().is_empty()) || ret.is_err())]
pub fn lojban_text_to_ipa(
    raw_text: &str,
    cancellation: &CancellationToken,
) -> Result<String, PhoneticError> {
    let words = segment_lojban_text(raw_text, cancellation)?;
    ipa_morphology_text(&words, raw_text)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.ipa.trim().is_empty()) || ret.is_err())]
pub fn lojban_text_to_tokenized_ipa(
    raw_text: &str,
    cancellation: &CancellationToken,
) -> Result<IpaTokenizedText, PhoneticError> {
    tokenize_rendered_ipa(lojban_text_to_ipa(raw_text, cancellation)?)
}

#[requires(!ipa.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|text| !text.ipa.is_empty()) || ret.is_err())]
fn tokenize_rendered_ipa(ipa: String) -> Result<IpaTokenizedText, PhoneticError> {
    let token_sequence = tokenize_ipa_text(&ipa)?;
    Ok(IpaTokenizedText {
        ipa,
        token_sequence,
    })
}

/// Segment once and produce both pronunciation forms in the same walk.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|result| {
    result.tokenized.token_sequence.segment_count() == result.targets.target_count()
        && result.tokenized.token_sequence.self_similarity().is_finite()
        && result.tokenized.token_sequence.self_similarity() > 0.0
        && result.targets.self_similarity().is_finite()
        && result.targets.self_similarity() > 0.0
}) || ret.is_err())]
pub fn lojban_text_to_pronunciation(
    raw_text: &str,
    cancellation: &CancellationToken,
) -> Result<LojbanPronunciation, PhoneticError> {
    let words = segment_lojban_text(raw_text, cancellation)?;
    let limit = unlimited_ipa_limit();
    let scope = jbotci_budget::TextScope::new(limit);
    let mut rendered = scope.buffer();
    let mut targets = Vec::new();
    let pronounced = walk_ipa(&words, raw_text, |chunk, pause_before| {
        append_ipa(&mut rendered, &chunk, pause_before)
            .map_err(|_| PhoneticError::OutputLimit { limit })?;
        append_pronunciation_targets(&mut targets, &chunk, pause_before)
    })?;
    if !pronounced {
        return Err(PhoneticError::NoPronounceableWords {
            input: raw_text.to_owned(),
        });
    }
    let ipa = scope
        .finish(rendered.into_piece())
        .map_err(|_| PhoneticError::OutputLimit { limit })?;
    let tokenized = tokenize_rendered_ipa(ipa)?;
    Ok(new!(LojbanPronunciation {
        tokenized,
        targets: make_target_sequence(targets)
    }))
}

/// Convert Lojban text directly to pronunciation targets. This deliberately
/// follows parsed phonemes instead of tokenizing the canonical display IPA,
/// so display rendering and scoring semantics remain separate.
///
/// Callers that have no deadline pass [`CancellationToken::never`].
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|sequence| sequence.target_count() > 0) || ret.is_err())]
pub fn lojban_text_to_pronunciation_targets(
    raw_text: &str,
    cancellation: &CancellationToken,
) -> Result<PronunciationTargetSequence, PhoneticError> {
    let words = segment_lojban_text(raw_text, cancellation)?;
    let mut targets = Vec::new();
    let pronounced = walk_ipa(&words, raw_text, |chunk, pause_before| {
        append_pronunciation_targets(&mut targets, &chunk, pause_before)
    })?;
    if !pronounced {
        Err(PhoneticError::NoPronounceableWords {
            input: raw_text.to_owned(),
        })
    } else if targets.is_empty() {
        Err(PhoneticError::EmptyQuery)
    } else {
        Ok(make_target_sequence(targets))
    }
}

/// Segment Lojban text on the caller token. Other morphology failures stay
/// morphology messages. An interrupt does not.
#[requires(true)]
#[ensures(matches!(ret, Ok(_) | Err(PhoneticError::Interrupted | PhoneticError::Morphology { .. })))]
fn segment_lojban_text(
    raw_text: &str,
    cancellation: &CancellationToken,
) -> Result<Vec<WordLike>, PhoneticError> {
    let options = MorphologyOptions::default().with_cancellation(cancellation);
    segment_words_with_modifiers_with_options_and_source_id(raw_text, &options, None)
        .map_err(phonetic_error_from_morphology)
}

#[requires(true)]
#[ensures(error.is_interrupted() == matches!(ret, PhoneticError::Interrupted))]
fn phonetic_error_from_morphology(error: MorphologyError) -> PhoneticError {
    if error.is_interrupted() {
        PhoneticError::Interrupted
    } else {
        PhoneticError::Morphology {
            message: error.to_string(),
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
pub fn ipa_morphology_text(words: &[WordLike], source: &str) -> Result<String, PhoneticError> {
    ipa_morphology_text_with_limit(words, source, unlimited_ipa_limit())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|sequence| sequence.segment_count() > 0) || ret.is_err())]
pub fn tokenize_ipa_text(text: &str) -> Result<IpaTokenSequence, PhoneticError> {
    let mut segments = Vec::new();
    let normalized = normalize_ipa_query(text);
    let mut remaining = normalized.trim();
    while !remaining.is_empty() {
        let Some(first) = remaining.chars().next() else {
            break;
        };
        if is_ipa_boundary(first) {
            remaining = &remaining[first.len_utf8()..];
            continue;
        }
        if is_ipa_ignored_modifier(first) {
            remaining = &remaining[first.len_utf8()..];
            continue;
        }
        let Some((segment_id, segment_length)) = match_longest_segment(remaining) else {
            return Err(PhoneticError::UnsupportedSegment {
                near: remaining.chars().take(12).collect::<String>(),
            });
        };
        segments.push(segment_id);
        remaining = &remaining[segment_length..];
        while let Some(modifier) = remaining.chars().next() {
            if is_ipa_ignored_modifier(modifier) {
                remaining = &remaining[modifier.len_utf8()..];
            } else {
                break;
            }
        }
    }
    if segments.is_empty() {
        Err(PhoneticError::EmptyQuery)
    } else {
        Ok(make_token_sequence(segments))
    }
}

#[requires(true)]
#[ensures(true)]
fn normalize_ipa_query(text: &str) -> String {
    text.nfd()
        .filter_map(|value| match value {
            '\u{0261}' => Some('g'),
            value if is_ipa_tie_bar(value) => None,
            value => Some(value),
        })
        .collect()
}

#[requires(true)]
#[ensures((0.0..=1.0).contains(&ret))]
pub fn aline_phonetic_similarity(
    source: IpaTokenSequenceView<'_>,
    target: IpaTokenSequenceView<'_>,
) -> f64 {
    let mut scratch = AlineSimilarityScratch::default();
    aline_phonetic_similarity_with_scratch(source, target, &mut scratch)
}

#[requires(true)]
#[ensures((0.0..=1.0).contains(&ret))]
pub fn aline_phonetic_similarity_with_scratch(
    source: IpaTokenSequenceView<'_>,
    target: IpaTokenSequenceView<'_>,
    scratch: &mut AlineSimilarityScratch,
) -> f64 {
    let raw_similarity =
        aline_raw_similarity_with_scratch(source.segments, target.segments, scratch);
    let normalizer = source.self_similarity + target.self_similarity;
    (2.0 * raw_similarity / normalizer).clamp(0.0, 1.0)
}

/// Score an alignment in which the candidate is consumed in full while source
/// prefixes and suffixes use the configured flank rate.
#[requires(!candidate.is_empty())]
#[requires(!source.is_empty())]
#[ensures(ret.is_finite())]
pub fn aline_semiglobal_raw_similarity(
    candidate: &[IpaSegmentId],
    source: &[IpaSegmentId],
    parameters: &AlineParameters,
) -> f64 {
    let scorer = AlineScorer::new(parameters.clone());
    let mut scratch = AlineSimilarityScratch::default();
    scorer.raw_similarity_with_scratch(candidate, source, &mut scratch)
}

/// Scratch-reusing form of [`aline_semiglobal_raw_similarity`].
#[requires(!candidate.is_empty())]
#[requires(!source.is_empty())]
#[ensures(ret.is_finite())]
pub fn aline_semiglobal_raw_similarity_with_scratch(
    candidate: &[IpaSegmentId],
    source: &[IpaSegmentId],
    parameters: &AlineParameters,
    scratch: &mut AlineSimilarityScratch,
) -> f64 {
    AlineScorer::new(parameters.clone()).raw_similarity_with_scratch(candidate, source, scratch)
}

/// Return the semi-global score normalized according to `parameters`.
#[requires(!candidate.is_empty())]
#[requires(!source.is_empty())]
#[ensures((0.0..=1.0).contains(&ret))]
pub fn aline_semiglobal_similarity(
    candidate: &[IpaSegmentId],
    source: &[IpaSegmentId],
    parameters: &AlineParameters,
) -> f64 {
    let scorer = AlineScorer::new(parameters.clone());
    let mut scratch = AlineSimilarityScratch::default();
    let raw = scorer.raw_similarity_with_scratch(candidate, source, &mut scratch);
    let candidate_self = scorer.self_similarity_with_scratch(candidate, &mut scratch);
    let source_self = scorer.self_similarity_with_scratch(source, &mut scratch);
    scorer.normalize(raw, candidate_self, source_self)
}

/// Scratch-reusing form of [`aline_semiglobal_similarity`].
#[requires(!candidate.is_empty())]
#[requires(!source.is_empty())]
#[ensures((0.0..=1.0).contains(&ret))]
pub fn aline_semiglobal_similarity_with_scratch(
    candidate: &[IpaSegmentId],
    source: &[IpaSegmentId],
    parameters: &AlineParameters,
    scratch: &mut AlineSimilarityScratch,
) -> f64 {
    let scorer = AlineScorer::new(parameters.clone());
    let raw = scorer.raw_similarity_with_scratch(candidate, source, scratch);
    let candidate_self = scorer.self_similarity_with_scratch(candidate, scratch);
    let source_self = scorer.self_similarity_with_scratch(source, scratch);
    scorer.normalize(raw, candidate_self, source_self)
}

#[requires(true)]
#[ensures(matches!(ret, Ordering::Less | Ordering::Equal | Ordering::Greater))]
pub fn compare_similarity_then_index(left: (usize, f64), right: (usize, f64)) -> Ordering {
    right
        .1
        .partial_cmp(&left.1)
        .unwrap_or(Ordering::Equal)
        .then_with(|| left.0.cmp(&right.0))
}

#[requires(true)]
#[ensures(ret.is_some_and(|symbol| !symbol.is_empty()))]
pub fn ipa_segment_symbol(id: IpaSegmentId) -> Option<&'static str> {
    Some(IPA_SEGMENT_SYMBOLS[id.get() as usize])
}

/// Map one letter from the gismu consonant/vowel inventory to the segment
/// emitted by the deterministic Lojban IPA renderer.
#[requires(true)]
#[ensures(ret.is_some() == matches!(letter, 'b' | 'c' | 'd' | 'f' | 'g' | 'j' | 'k' | 'l' | 'm' | 'n' | 'p' | 'r' | 's' | 't' | 'v' | 'x' | 'z' | 'a' | 'e' | 'i' | 'o' | 'u'))]
pub fn lojban_gismu_letter_to_ipa_segment(letter: char) -> Option<IpaSegmentId> {
    usize::try_from(u32::from(letter))
        .ok()
        .and_then(|index| LOJBAN_GISMU_LETTER_SEGMENTS.get(index))
        .copied()
        .flatten()
}

/// Map one gismu letter to its scoring target. Only `r` is non-singleton.
#[requires(true)]
#[ensures(ret.is_some() == matches!(letter, 'b' | 'c' | 'd' | 'f' | 'g' | 'j' | 'k' | 'l' | 'm' | 'n' | 'p' | 'r' | 's' | 't' | 'v' | 'x' | 'z' | 'a' | 'e' | 'i' | 'o' | 'u'))]
pub fn lojban_gismu_letter_to_pronunciation_target(letter: char) -> Option<PronunciationTargetId> {
    usize::try_from(u32::from(letter))
        .ok()
        .and_then(|index| LOJBAN_GISMU_LETTER_TARGETS.get(index))
        .copied()
        .flatten()
}

#[requires(true)]
#[ensures(true)]
fn bracketed_ipa_query(raw_query: &str) -> Result<Option<String>, PhoneticError> {
    let trimmed = raw_query.trim();
    let starts = trimmed.starts_with('[');
    let ends = trimmed.ends_with(']');
    match (starts, ends) {
        (true, true) => {
            let inner = trimmed[1..trimmed.len() - 1].trim();
            if inner.is_empty() {
                Err(PhoneticError::EmptyBracketedIpa)
            } else if inner.contains('[') || inner.contains(']') {
                Err(PhoneticError::NestedBrackets)
            } else {
                Ok(Some(inner.to_owned()))
            }
        }
        (true, false) => Err(PhoneticError::MissingClosingBracket),
        (false, true) => Err(PhoneticError::MissingOpeningBracket),
        (false, false) if trimmed.contains('[') || trimmed.contains(']') => {
            Err(PhoneticError::PartialBracketedQuery)
        }
        (false, false) => Ok(None),
    }
}

#[requires(true)]
#[ensures(true)]
fn is_ipa_boundary(value: char) -> bool {
    value.is_whitespace()
        || matches!(value, '.' | '/' | '|' | '‖' | 'ˈ' | 'ˌ')
        || ('\u{02E5}'..='\u{02E9}').contains(&value)
}

#[requires(true)]
#[ensures(true)]
fn is_ipa_tie_bar(value: char) -> bool {
    matches!(value, '\u{0361}' | '\u{035C}')
}

#[requires(true)]
#[ensures(true)]
fn is_ipa_ignored_modifier(value: char) -> bool {
    matches!(value, '\u{0300}'..='\u{036F}' | '\u{02B0}'..='\u{02FF}')
        && !is_ipa_boundary(value)
        && !is_ipa_tie_bar(value)
}

#[requires(!remaining.is_empty())]
#[ensures(ret.as_ref().is_some_and(|(_id, length)| *length > 0) || ret.is_none())]
fn match_longest_segment(remaining: &str) -> Option<(IpaSegmentId, usize)> {
    IPA_SEGMENT_NORMALIZED_SYMBOLS
        .iter()
        .enumerate()
        .filter(|(_, symbol)| remaining.starts_with(symbol.as_str()))
        .max_by(|(_, left), (_, right)| left.len().cmp(&right.len()).then_with(|| right.cmp(left)))
        .and_then(|(index, _)| u16::try_from(index).ok())
        .map(|index| {
            let id = new!(IpaSegmentId(index));
            let normalized_symbol = &IPA_SEGMENT_NORMALIZED_SYMBOLS[id.get() as usize];
            (id, normalized_symbol.len())
        })
}

#[requires(!segments.is_empty())]
#[ensures(ret.segment_count() > 0)]
fn make_token_sequence(segments: Vec<IpaSegmentId>) -> IpaTokenSequence {
    let self_similarity = aline_raw_similarity(&segments, &segments);
    new!(IpaTokenSequence {
        segments,
        self_similarity,
    })
}

#[requires(!targets.is_empty())]
#[ensures(ret.target_count() > 0)]
fn make_target_sequence(targets: Vec<PronunciationTargetId>) -> PronunciationTargetSequence {
    let self_similarity = target_raw_similarity(&targets, &targets);
    new!(PronunciationTargetSequence {
        targets,
        self_similarity,
    })
}

#[requires(!source.is_empty())]
#[requires(!target.is_empty())]
#[ensures(ret.is_finite())]
fn target_raw_similarity(
    source: &[PronunciationTargetId],
    target: &[PronunciationTargetId],
) -> f64 {
    let mut scratch = AlineSimilarityScratch::default();
    target_raw_similarity_with_scratch(source, target, &mut scratch)
}

#[requires(!source.is_empty())]
#[requires(!target.is_empty())]
#[ensures(ret.is_finite())]
fn target_raw_similarity_with_scratch(
    source: &[PronunciationTargetId],
    target: &[PronunciationTargetId],
    scratch: &mut AlineSimilarityScratch,
) -> f64 {
    let row_width = target.len() + 1;
    scratch.previous_previous.resize(row_width, 0.0);
    scratch.previous.resize(row_width, 0.0);
    scratch.current.resize(row_width, 0.0);
    scratch.previous.fill(0.0);

    let mut has_previous_previous = false;
    let mut best: f64 = 0.0;
    for source_index in 0..source.len() {
        scratch.current[0] = 0.0;
        for target_index in 1..=target.len() {
            let delete_source = scratch.previous[target_index] + ALINE_SKIP_SCORE;
            let insert_target = scratch.current[target_index - 1] + ALINE_SKIP_SCORE;
            let substitute = scratch.previous[target_index - 1]
                + maximized_substitution_score(
                    PronunciationUnit::target(source[source_index]),
                    PronunciationUnit::target(target[target_index - 1]),
                );
            let compress_source = if has_previous_previous && source_index > 0 {
                scratch.previous_previous[target_index - 1]
                    + maximized_expansion_score(
                        PronunciationUnit::target(target[target_index - 1]),
                        PronunciationUnit::target(source[source_index - 1]),
                        PronunciationUnit::target(source[source_index]),
                    )
            } else {
                0.0
            };
            let expand_target = if target_index > 1 {
                scratch.previous[target_index - 2]
                    + maximized_expansion_score(
                        PronunciationUnit::target(source[source_index]),
                        PronunciationUnit::target(target[target_index - 2]),
                        PronunciationUnit::target(target[target_index - 1]),
                    )
            } else {
                0.0
            };
            let cell = delete_source
                .max(insert_target)
                .max(substitute)
                .max(compress_source)
                .max(expand_target)
                .max(0.0);
            scratch.current[target_index] = cell;
            best = best.max(cell);
        }
        std::mem::swap(&mut scratch.previous_previous, &mut scratch.previous);
        std::mem::swap(&mut scratch.previous, &mut scratch.current);
        has_previous_previous = true;
    }
    best
}

#[requires(!source.is_empty())]
#[requires(!target.is_empty())]
#[ensures(true)]
fn aline_raw_similarity(source: &[IpaSegmentId], target: &[IpaSegmentId]) -> f64 {
    let mut scratch = AlineSimilarityScratch::default();
    aline_raw_similarity_with_scratch(source, target, &mut scratch)
}

#[requires(!source.is_empty())]
#[requires(!target.is_empty())]
#[ensures(true)]
fn aline_raw_similarity_with_scratch(
    source: &[IpaSegmentId],
    target: &[IpaSegmentId],
    scratch: &mut AlineSimilarityScratch,
) -> f64 {
    let row_width = target.len() + 1;
    scratch.previous_previous.resize(row_width, 0.0);
    scratch.previous.resize(row_width, 0.0);
    scratch.current.resize(row_width, 0.0);
    scratch.previous.fill(0.0);

    let mut has_previous_previous = false;
    let mut best: f64 = 0.0;
    for source_index in 0..source.len() {
        scratch.current[0] = 0.0;
        for target_index in 1..=target.len() {
            let delete_source = scratch.previous[target_index] + ALINE_SKIP_SCORE;
            let insert_target = scratch.current[target_index - 1] + ALINE_SKIP_SCORE;
            let substitute = scratch.previous[target_index - 1]
                + substitution_score(source[source_index], target[target_index - 1]);
            let compress_source = if has_previous_previous && source_index > 0 {
                scratch.previous_previous[target_index - 1]
                    + expansion_score(
                        target[target_index - 1],
                        source[source_index - 1],
                        source[source_index],
                    )
            } else {
                0.0
            };
            let expand_target = if target_index > 1 {
                scratch.previous[target_index - 2]
                    + expansion_score(
                        source[source_index],
                        target[target_index - 2],
                        target[target_index - 1],
                    )
            } else {
                0.0
            };
            let cell = delete_source
                .max(insert_target)
                .max(substitute)
                .max(compress_source)
                .max(expand_target)
                .max(0.0);
            scratch.current[target_index] = cell;
            best = best.max(cell);
        }
        std::mem::swap(&mut scratch.previous_previous, &mut scratch.previous);
        std::mem::swap(&mut scratch.previous, &mut scratch.current);
        has_previous_previous = true;
    }
    best
}

#[requires(!candidate.is_empty())]
#[requires(!source.is_empty())]
#[ensures(ret.is_finite())]
fn semiglobal_raw_similarity_with_scratch(
    candidate: &[IpaSegmentId],
    source: &[IpaSegmentId],
    scorer: &AlineScorer,
    scratch: &mut AlineSimilarityScratch,
) -> f64 {
    let parameters = scorer.parameters();
    let row_width = source.len() + 1;
    scratch.previous_previous.resize(row_width, 0.0);
    scratch.previous.resize(row_width, 0.0);
    scratch.current.resize(row_width, 0.0);
    for (source_index, cell) in scratch.previous.iter_mut().enumerate() {
        *cell = source_index as f64 * parameters.c_flank;
    }

    for candidate_index in 1..=candidate.len() {
        scratch.current[0] = candidate_index as f64 * parameters.c_skip;
        for source_index in 1..=source.len() {
            let substitute = scratch.previous[source_index - 1]
                + scorer
                    .substitution_score(candidate[candidate_index - 1], source[source_index - 1]);
            let skip_candidate = scratch.previous[source_index] + parameters.c_skip;
            let skip_source = scratch.current[source_index - 1] + parameters.c_skip;
            let expand_source = if source_index >= 2 {
                scratch.previous[source_index - 2]
                    + scorer.expansion_score(
                        candidate[candidate_index - 1],
                        source[source_index - 2],
                        source[source_index - 1],
                    )
            } else {
                f64::NEG_INFINITY
            };
            let expand_candidate = if candidate_index >= 2 {
                scratch.previous_previous[source_index - 1]
                    + scorer.expansion_score(
                        source[source_index - 1],
                        candidate[candidate_index - 2],
                        candidate[candidate_index - 1],
                    )
            } else {
                f64::NEG_INFINITY
            };
            scratch.current[source_index] = substitute
                .max(skip_candidate)
                .max(skip_source)
                .max(expand_source)
                .max(expand_candidate);
        }
        std::mem::swap(&mut scratch.previous_previous, &mut scratch.previous);
        std::mem::swap(&mut scratch.previous, &mut scratch.current);
    }

    scratch
        .previous
        .iter()
        .enumerate()
        .map(|(source_index, score)| {
            score + (source.len() - source_index) as f64 * parameters.c_flank
        })
        .fold(f64::NEG_INFINITY, f64::max)
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret.is_finite())]
fn parameterized_substitution_score(
    left: IpaSegmentId,
    right: IpaSegmentId,
    parameters: &AlineParameters,
) -> f64 {
    parameters.c_sub
        - parameterized_feature_difference(left, right, &parameters.saliences)
        - parameterized_vowel_penalty(left, parameters.c_vwl)
        - parameterized_vowel_penalty(right, parameters.c_vwl)
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret.is_finite())]
fn parameterized_expansion_score(
    single: IpaSegmentId,
    first_second: IpaSegmentId,
    second_second: IpaSegmentId,
    parameters: &AlineParameters,
) -> f64 {
    parameters.c_exp
        - parameterized_feature_difference(single, first_second, &parameters.saliences)
        - parameterized_feature_difference(single, second_second, &parameters.saliences)
        - parameterized_vowel_penalty(single, parameters.c_vwl)
        - parameterized_vowel_penalty(first_second, parameters.c_vwl)
            .max(parameterized_vowel_penalty(second_second, parameters.c_vwl))
}

#[requires(true)]
#[ensures(ret.is_finite() && ret >= 0.0)]
fn parameterized_feature_difference(
    left: IpaSegmentId,
    right: IpaSegmentId,
    saliences: &AlineSaliences,
) -> f64 {
    let left_features = segment_features(left);
    let right_features = segment_features(right);
    relevant_features(left_features, right_features)
        .iter()
        .map(|feature| {
            (feature_value(*feature, left_features) - feature_value(*feature, right_features)).abs()
                * saliences.value(*feature)
        })
        .sum()
}

#[cfg(test)]
#[requires(c_vwl.is_finite() && c_vwl >= 0.0)]
#[ensures(ret == 0.0 || ret == c_vwl)]
fn parameterized_vowel_penalty(segment: IpaSegmentId, c_vwl: f64) -> f64 {
    if segment_features(segment).is_consonant {
        0.0
    } else {
        c_vwl
    }
}

#[requires(true)]
#[ensures(true)]
fn substitution_score(left: IpaSegmentId, right: IpaSegmentId) -> f64 {
    ALINE_SUBSTITUTION_CEILING
        - feature_difference(left, right)
        - vowel_penalty(left)
        - vowel_penalty(right)
}

#[requires(true)]
#[ensures(true)]
fn expansion_score(
    single: IpaSegmentId,
    first_second: IpaSegmentId,
    second_second: IpaSegmentId,
) -> f64 {
    ALINE_EXPANSION_CEILING
        - feature_difference(single, first_second)
        - feature_difference(single, second_second)
        - vowel_penalty(single)
        - vowel_penalty(first_second).max(vowel_penalty(second_second))
}

#[requires(true)]
#[ensures(ret.is_finite())]
fn maximized_substitution_score(left: PronunciationUnit, right: PronunciationUnit) -> f64 {
    let mut best = f64::NEG_INFINITY;
    for left_index in 0..left.realization_count() {
        let left = left.realization(left_index);
        for right_index in 0..right.realization_count() {
            best = best.max(substitution_score(left, right.realization(right_index)));
        }
    }
    best
}

#[requires(true)]
#[ensures(ret.is_finite())]
fn maximized_expansion_score(
    single: PronunciationUnit,
    first_second: PronunciationUnit,
    second_second: PronunciationUnit,
) -> f64 {
    let mut best = f64::NEG_INFINITY;
    for single_index in 0..single.realization_count() {
        let single = single.realization(single_index);
        for first_index in 0..first_second.realization_count() {
            let first = first_second.realization(first_index);
            for second_index in 0..second_second.realization_count() {
                best = best.max(expansion_score(
                    single,
                    first,
                    second_second.realization(second_index),
                ));
            }
        }
    }
    best
}

#[requires(true)]
#[ensures(true)]
fn feature_difference(left: IpaSegmentId, right: IpaSegmentId) -> f64 {
    let segment_count = IPA_SEGMENT_SYMBOLS.len();
    let index = (left.get() as usize) * segment_count + (right.get() as usize);
    // The ALINE tables are built from IPA_SEGMENT_SYMBOLS, and IpaSegmentId
    // guarantees every id indexes that same symbol table.
    ALINE_PAIR_FEATURE_DIFFERENCES[index]
}

#[requires(true)]
#[ensures(true)]
fn feature_difference_from_features(
    left_features: AlineFeatures,
    right_features: AlineFeatures,
) -> f64 {
    relevant_features(left_features, right_features)
        .iter()
        .map(|feature| {
            (feature_value(*feature, left_features) - feature_value(*feature, right_features)).abs()
                * feature_salience(*feature)
        })
        .sum()
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn relevant_features(left: AlineFeatures, right: AlineFeatures) -> &'static [AlineFeature] {
    if left.is_consonant || right.is_consonant {
        CONSONANT_RELEVANT_FEATURES
    } else {
        VOWEL_RELEVANT_FEATURES
    }
}

#[requires(true)]
#[ensures(true)]
fn feature_value(feature: AlineFeature, values: AlineFeatures) -> f64 {
    match feature {
        AlineFeature::Syllabic => values.syllabic_value,
        AlineFeature::Place => values.place_value,
        AlineFeature::Manner => values.manner_value,
        AlineFeature::Voice => values.voice_value,
        AlineFeature::Nasal => values.nasal_value,
        AlineFeature::Retroflex => values.retroflex_value,
        AlineFeature::Lateral => values.lateral_value,
        AlineFeature::Aspirated => values.aspirated_value,
        AlineFeature::High => values.high_value,
        AlineFeature::Back => values.back_value,
        AlineFeature::Round => values.round_value,
        AlineFeature::Long => values.long_value,
    }
}

#[requires(true)]
#[ensures(ret > 0.0)]
fn feature_salience(feature: AlineFeature) -> f64 {
    match feature {
        AlineFeature::Syllabic => 5.0,
        AlineFeature::Voice => 10.0,
        AlineFeature::Lateral => 10.0,
        AlineFeature::High => 5.0,
        AlineFeature::Manner => 50.0,
        AlineFeature::Long => 1.0,
        AlineFeature::Place => 40.0,
        AlineFeature::Nasal => 10.0,
        AlineFeature::Aspirated => 5.0,
        AlineFeature::Retroflex => 10.0,
        AlineFeature::Round => 5.0,
        AlineFeature::Back => 5.0,
    }
}

#[requires(true)]
#[ensures(true)]
fn vowel_penalty(segment: IpaSegmentId) -> f64 {
    ALINE_VOWEL_PENALTIES[segment.get() as usize]
}

#[requires(true)]
#[ensures(true)]
fn segment_features(segment: IpaSegmentId) -> AlineFeatures {
    IPA_SEGMENT_FEATURES[segment.get() as usize]
}

#[requires(!symbol.is_empty())]
#[ensures((!ret.is_consonant && ret.place_value == -1.0) || (ret.is_consonant && (0.1..=1.0).contains(&ret.place_value)))]
fn derive_aline_features(symbol: &str) -> AlineFeatures {
    let base_symbol = strip_length_mark(strip_aspiration_mark(symbol));
    let is_consonant = !all_short_vowel_symbols().contains(&base_symbol);
    AlineFeatures {
        is_consonant,
        syllabic_value: if is_consonant { 0.0 } else { 1.0 },
        place_value: derive_place_value(base_symbol, is_consonant),
        manner_value: derive_manner_value(base_symbol, is_consonant),
        voice_value: derive_voice_value(base_symbol, is_consonant),
        nasal_value: flag(NASAL_SYMBOLS.contains(&base_symbol)),
        retroflex_value: flag(RETROFLEX_SYMBOLS.contains(&base_symbol)),
        lateral_value: flag(LATERAL_SYMBOLS.contains(&base_symbol)),
        aspirated_value: flag(symbol.ends_with('ʰ')),
        high_value: derive_high_value(base_symbol),
        back_value: derive_back_value(base_symbol),
        round_value: flag(ROUNDED_SYMBOLS.contains(&base_symbol)),
        long_value: flag(symbol.ends_with('ː')),
    }
}

#[requires(true)]
#[ensures(matches!(ret, 0.0 | 1.0))]
fn flag(value: bool) -> f64 {
    if value { 1.0 } else { 0.0 }
}

#[requires(!symbol.is_empty())]
#[ensures(!ret.is_empty())]
fn strip_length_mark(symbol: &str) -> &str {
    symbol.strip_suffix('ː').unwrap_or(symbol)
}

#[requires(true)]
#[ensures(ret.len() <= symbol.len())]
fn strip_aspiration_mark(symbol: &str) -> &str {
    symbol.strip_suffix('ʰ').unwrap_or(symbol)
}

#[requires(!is_consonant || CONSONANT_PLACE_SETS.iter().filter(|(symbols, _)| symbols.contains(&symbol)).count() == 1)]
#[ensures((!is_consonant && ret == -1.0) || (is_consonant && (0.1..=1.0).contains(&ret)))]
fn derive_place_value(symbol: &str, is_consonant: bool) -> f64 {
    if !is_consonant {
        return -1.0;
    }
    CONSONANT_PLACE_SETS
        .iter()
        .find_map(|(symbols, value)| symbols.contains(&symbol).then_some(*value))
        .expect("the precondition guarantees every consonant belongs to one place set")
}

#[requires(true)]
#[ensures(true)]
fn derive_manner_value(symbol: &str, is_consonant: bool) -> f64 {
    if !is_consonant {
        vowel_manner_value(symbol)
    } else if TRILL_SYMBOLS.contains(&symbol) {
        0.7
    } else if TAP_SYMBOLS.contains(&symbol) {
        0.65
    } else if APPROXIMANT_SYMBOLS.contains(&symbol) {
        0.6
    } else if AFFRICATE_SYMBOLS.contains(&symbol) {
        0.9
    } else if FRICATIVE_SYMBOLS.contains(&symbol) {
        0.8
    } else {
        1.0
    }
}

#[requires(true)]
#[ensures(true)]
fn derive_voice_value(symbol: &str, is_consonant: bool) -> f64 {
    if !is_consonant || VOICED_CONSONANT_SYMBOLS.contains(&symbol) {
        1.0
    } else {
        0.0
    }
}

#[requires(true)]
#[ensures(true)]
fn vowel_manner_value(symbol: &str) -> f64 {
    if HIGH_VOWEL_SYMBOLS.contains(&symbol) {
        0.4
    } else if MID_VOWEL_SYMBOLS.contains(&symbol) {
        0.2
    } else {
        0.0
    }
}

#[requires(true)]
#[ensures(true)]
fn derive_high_value(symbol: &str) -> f64 {
    if HIGH_VOWEL_SYMBOLS.contains(&symbol) {
        1.0
    } else if MID_VOWEL_SYMBOLS.contains(&symbol) {
        0.5
    } else {
        0.0
    }
}

#[requires(true)]
#[ensures(true)]
fn derive_back_value(symbol: &str) -> f64 {
    if FRONT_VOWEL_SYMBOLS.contains(&symbol) {
        1.0
    } else if CENTRAL_VOWEL_SYMBOLS.contains(&symbol) {
        0.5
    } else {
        0.0
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn all_short_vowel_symbols() -> &'static [&'static str] {
    &[
        "i", "y", "ɨ", "ʉ", "ɯ", "u", "ɪ", "ʊ", "ʏ", "e", "ø", "ɘ", "ɵ", "ɤ", "o", "ə", "ɛ", "œ",
        "ɜ", "ɞ", "ʌ", "ɔ", "ɚ", "ɝ", "æ", "ɐ", "a", "ɶ", "ä", "ɑ", "ɒ",
    ]
}

#[requires(true)]
#[ensures(true)]
fn visit_word_like_ipa<'word>(
    word_like: &'word WordLike,
    leading_pause_context: LeadingPauseContext,
    visit: &mut impl FnMut(IpaSurfaceChunk<'word>) -> Result<(), PhoneticError>,
) -> Result<(), PhoneticError> {
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => visit(IpaSurfaceChunk::Word {
            word,
            leading_pause_context,
        })?,
        data!(WordLike::QuotedWord { zo, word }) => {
            visit(word_ipa_chunk(zo))?;
            visit(word_ipa_chunk(word))?;
        }
        data!(WordLike::SelmahoQuotedWord { mahoi, word }) => {
            visit(word_ipa_chunk(mahoi))?;
            visit(word_ipa_chunk(word))?;
        }
        data!(WordLike::DelimitedNonLojbanQuote {
            zoi,
            opening_delimiter,
            quoted_text,
            closing_delimiter
        }) => {
            visit(word_ipa_chunk(zoi))?;
            visit(word_ipa_chunk(opening_delimiter))?;
            visit(IpaSurfaceChunk::Verbatim(quoted_text))?;
            visit(word_ipa_chunk(closing_delimiter))?;
        }
        data!(WordLike::QuotedWords {
            lohu,
            quoted_words,
            lehu
        }) => {
            visit(word_ipa_chunk(lohu))?;
            for word in quoted_words {
                visit(word_ipa_chunk(word))?;
            }
            visit(word_ipa_chunk(lehu))?;
        }
        data!(WordLike::ReplacementQuote { runs, lehai }) => {
            for run in runs {
                visit(word_ipa_chunk(&run.marker))?;
                for word in &run.words {
                    visit_word_like_ipa(&word.word, LeadingPauseContext::IndependentWord, visit)?;
                }
            }
            visit(word_ipa_chunk(lehai))?;
        }
        data!(WordLike::DelimitedWordQuote {
            marker,
            quoted_text
        }) => {
            visit(word_ipa_chunk(marker))?;
            visit(IpaSurfaceChunk::Verbatim(quoted_text))?;
        }
        data!(WordLike::LerfuWord { base, bu }) => {
            visit_word_like_ipa(base, LeadingPauseContext::BuLetterBase, visit)?;
            visit(word_ipa_chunk(bu))?;
        }
        data!(WordLike::ZeiCompound { left, zei, right }) => {
            visit_word_like_ipa(left, LeadingPauseContext::IndependentWord, visit)?;
            visit(word_ipa_chunk(zei))?;
            visit(word_ipa_chunk(right))?;
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn word_ipa_chunk(word: &Word) -> IpaSurfaceChunk<'_> {
    IpaSurfaceChunk::Word {
        word,
        leading_pause_context: LeadingPauseContext::IndependentWord,
    }
}

#[requires(true)]
#[ensures(ret == left.is_some_and(|left| {
    written_period
        || matches!(left.as_data(), data!(BoundaryFacts::Verbatim) | data!(BoundaryFacts::Word { kind: BoundaryWordKind::Cmevla, .. }))
        || matches!(right.as_data(), data!(BoundaryFacts::Verbatim) | data!(BoundaryFacts::Word { leading_pause: true, .. }))
        || (matches!(left.as_data(), data!(BoundaryFacts::Word { final_stress: true, .. }))
            && matches!(right.as_data(), data!(BoundaryFacts::Word { kind: BoundaryWordKind::Brivla, .. })))
        || (matches!(left.as_data(), data!(BoundaryFacts::Word { kind: BoundaryWordKind::Cy, .. }))
            && !matches!(right.as_data(), data!(BoundaryFacts::Word { kind: BoundaryWordKind::Cy, .. })))
}))]
fn pause_before(left: Option<BoundaryFacts>, right: BoundaryFacts, written_period: bool) -> bool {
    let Some(left) = left else {
        return false;
    };
    let (
        data!(BoundaryFacts::Word {
            kind: left_kind,
            final_stress,
            ..
        }),
        data!(BoundaryFacts::Word {
            kind: right_kind,
            leading_pause,
            ..
        }),
    ) = (left.as_data(), right.as_data())
    else {
        return true;
    };
    written_period
        || *left_kind == BoundaryWordKind::Cmevla
        || *leading_pause
        || (*final_stress && *right_kind == BoundaryWordKind::Brivla)
        || (*left_kind == BoundaryWordKind::Cy && *right_kind != BoundaryWordKind::Cy)
}

/// Visit the audible chunks in spoken order, with a single decision for each gap.
#[requires(true)]
#[ensures(!matches!(ret, Ok(true)) || !words.is_empty())]
fn walk_ipa(
    words: &[WordLike],
    source: &str,
    mut visit: impl FnMut(IpaPronunciation<'_>, bool) -> Result<(), PhoneticError>,
) -> Result<bool, PhoneticError> {
    let mut previous: Option<AttributedBoundary<'_>> = None;
    for word in words {
        visit_word_like_ipa(word, LeadingPauseContext::IndependentWord, &mut |chunk| {
            let phonemes;
            let (chunk, current) = match chunk {
                IpaSurfaceChunk::Word {
                    word,
                    leading_pause_context,
                } => {
                    phonemes = word.phonemes_ref().map_or_else(
                        || std::borrow::Cow::Owned(word.phonemes()),
                        std::borrow::Cow::Borrowed,
                    );
                    let pronunciation = word_pronunciation(word, &phonemes)?;
                    let current = AttributedBoundary {
                        facts: word_boundary_facts(word, leading_pause_context, &pronunciation),
                        span: word.span(),
                    };
                    (new!(IpaPronunciation::Word(pronunciation)), current)
                }
                IpaSurfaceChunk::Verbatim(text) if !text.text.is_empty() => {
                    let current = AttributedBoundary {
                        facts: new!(BoundaryFacts::Verbatim),
                        span: &text.span,
                    };
                    (new!(IpaPronunciation::Verbatim(text)), current)
                }
                IpaSurfaceChunk::Verbatim(_) => return Ok(()),
            };
            let period = previous
                .as_ref()
                .is_some_and(|left| has_period_separator_between(source, left.span, current.span));
            let pause = pause_before(
                previous.as_ref().map(|left| left.facts),
                current.facts,
                period,
            );
            visit(chunk, pause)?;
            previous = Some(current);
            Ok(())
        })?;
    }
    Ok(previous.is_some())
}

#[requires(true)]
#[ensures(matches!(ret.as_data(), data!(BoundaryFacts::Word { .. })))]
fn word_boundary_facts(
    word: &Word,
    context: LeadingPauseContext,
    pronunciation: &WordPronunciation<'_>,
) -> BoundaryFacts {
    let kind = if word.is_cmevla() {
        BoundaryWordKind::Cmevla
    } else if word.is_brivla() {
        BoundaryWordKind::Brivla
    } else if word_is_cy_cmavo(word) {
        BoundaryWordKind::Cy
    } else {
        BoundaryWordKind::Other
    };
    let final_stress = matches!(
        pronunciation.as_data(),
        data!(WordPronunciation::Syllabified { syllables, stress_index })
            if *stress_index == Some(syllables.len() - 1)
    );
    new!(BoundaryFacts::Word {
        kind,
        leading_pause: word_needs_leading_pause_in_context(
            word,
            LeadingPauseVowelMode::FoldedVowels,
            context
        ),
        final_stress,
    })
}

#[requires(!phonemes.as_str().is_empty())]
#[ensures(true)]
fn word_pronunciation<'a>(
    word: &Word,
    phonemes: &'a Phonemes,
) -> Result<WordPronunciation<'a>, PhoneticError> {
    let text = phonemes.as_str();
    let syllables = if word.is_cmevla() && text.contains(',') {
        let syllables = text
            .split(',')
            .filter(|syllable| !syllable.is_empty())
            .collect::<Vec<_>>();
        new!(WordSyllables::CommaDivided(syllables))
    } else if word.is_cmevla() && text.chars().any(is_explicit_stress_char) {
        return Ok(new!(WordPronunciation::UnsyllabifiedCmevla(text)));
    } else {
        match pronunciation_syllables(phonemes) {
            Ok(syllables) => new!(WordSyllables::Parsed(syllables)),
            Err(_) if word.is_cmevla() => {
                return Ok(new!(WordPronunciation::UnsyllabifiedCmevla(text)));
            }
            Err(message) => return Err(PhoneticError::Syllabification { message }),
        }
    };
    let stress_index = syllables
        .iter()
        .position(|syllable| syllable.chars().any(is_explicit_stress_char))
        .or_else(|| {
            syllables
                .iter()
                .rev()
                .enumerate()
                .filter_map(|(offset, syllable)| {
                    syllable_has_full_vowel(syllable).then_some(offset)
                })
                .nth(1)
                .map(|offset| syllables.len() - 1 - offset)
        });
    Ok(new!(WordPronunciation::Syllabified {
        syllables,
        stress_index
    }))
}

#[requires(true)]
#[ensures(ret.is_ok() -> output.len() > old(output.len()))]
fn append_pronunciation_targets(
    output: &mut Vec<PronunciationTargetId>,
    chunk: &IpaPronunciation<'_>,
    pause_before: bool,
) -> Result<(), PhoneticError> {
    if pause_before {
        output.push(concrete_pronunciation_target("ʔ"));
    }
    match chunk.as_data() {
        data!(IpaPronunciation::Word(word)) => match word.as_data() {
            data!(WordPronunciation::Syllabified { syllables, .. }) => {
                for syllable in syllables.iter() {
                    append_phoneme_targets(syllable, output)?;
                }
            }
            data!(WordPronunciation::UnsyllabifiedCmevla(text)) => {
                append_phoneme_targets(text, output)?;
            }
        },
        data!(IpaPronunciation::Verbatim(text)) => {
            let concrete = tokenize_ipa_text(&text.text)?;
            output.extend(
                concrete
                    .segments()
                    .iter()
                    .copied()
                    .map(PronunciationTargetId::concrete),
            );
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
fn append_phoneme_targets(
    text: &str,
    output: &mut Vec<PronunciationTargetId>,
) -> Result<(), PhoneticError> {
    // Tokenize each parsed syllable independently so adjacent phonemes retain
    // the concrete IPA inventory's affricate semantics without crossing a
    // syllable boundary. This consumes morphology phonemes directly; it does
    // not parse the separately rendered canonical display IPA.
    let mut rendered = String::with_capacity(text.len());
    for value in text.chars() {
        if value != ',' {
            push_ipa_phoneme(&mut rendered, value).expect("writing to a String succeeds");
        }
    }

    let mut remaining = rendered.as_str();
    let concrete_r = lojban_gismu_letter_to_ipa_segment('r')
        .expect("Lojban r has a concrete canonical IPA segment");
    while !remaining.is_empty() {
        let Some((segment, segment_length)) = match_longest_segment(remaining) else {
            return Err(PhoneticError::UnsupportedSegment {
                near: remaining.chars().take(12).collect::<String>(),
            });
        };
        output.push(if segment == concrete_r {
            lojban_r_pronunciation_target()
        } else {
            PronunciationTargetId::concrete(segment)
        });
        remaining = &remaining[segment_length..];
    }
    Ok(())
}

#[requires(!symbol.is_empty())]
#[ensures(ret.realization_count() == 1)]
fn concrete_pronunciation_target(symbol: &str) -> PronunciationTargetId {
    let index = IPA_SEGMENT_SYMBOLS
        .iter()
        .position(|candidate| *candidate == symbol)
        .expect("static Lojban pronunciation symbol is in the IPA inventory");
    PronunciationTargetId::concrete(IpaSegmentId::from_static_index(index as u16))
}

#[requires(true)]
#[ensures(ret.is_ok() -> !output.is_empty())]
fn append_ipa(
    output: &mut jbotci_budget::TextBuffer,
    chunk: &IpaPronunciation<'_>,
    pause_before: bool,
) -> fmt::Result {
    if !output.is_empty() {
        output.write_char(' ')?;
    }

    match chunk.as_data() {
        data!(IpaPronunciation::Verbatim(text)) => {
            if pause_before {
                output.write_char('ʔ')?;
            }
            output.write_str(&text.text)?;
        }
        data!(IpaPronunciation::Word(word)) => match word.as_data() {
            data!(WordPronunciation::Syllabified {
                syllables,
                stress_index
            }) => {
                for (index, syllable) in syllables.iter().enumerate() {
                    if index > 0 {
                        output.write_char('.')?;
                    }
                    if *stress_index == Some(index) {
                        output.write_char('ˈ')?;
                    }
                    if index == 0 && pause_before {
                        output.write_char('ʔ')?;
                    }
                    for value in syllable.chars() {
                        push_ipa_phoneme(output, value)?;
                    }
                }
            }
            data!(WordPronunciation::UnsyllabifiedCmevla(text)) => {
                let mut values = text.chars();
                let first = values.next().expect("a name has phonemes");
                if is_explicit_stress_char(first) {
                    output.write_char('ˈ')?;
                }
                if pause_before {
                    output.write_char('ʔ')?;
                }
                push_ipa_phoneme(output, first)?;
                for value in values {
                    if is_explicit_stress_char(value) {
                        output.write_char('ˈ')?;
                    }
                    push_ipa_phoneme(output, value)?;
                }
            }
        },
    }
    Ok(())
}

#[requires(true)]
#[ensures(true)]
fn syllable_has_full_vowel(syllable: &str) -> bool {
    syllable
        .chars()
        .any(|value| matches!(strip_vowel_diacritic(value), 'a' | 'e' | 'i' | 'o' | 'u'))
}

#[requires(true)]
#[ensures(true)]
fn is_explicit_stress_char(value: char) -> bool {
    matches!(
        value,
        'á' | 'é' | 'í' | 'ó' | 'ú' | 'ý' | 'à' | 'è' | 'ì' | 'ò' | 'ù' | 'ỳ'
    )
}

#[requires(true)]
#[ensures(true)]
fn push_ipa_phoneme(output: &mut impl Write, value: char) -> fmt::Result {
    output.write_char(match value {
        'a' | 'á' | 'à' => 'a',
        'e' | 'é' | 'è' => 'e',
        'i' | 'í' | 'ì' => 'i',
        'o' | 'ó' | 'ò' => 'o',
        'u' | 'ú' | 'ù' => 'u',
        'y' | 'ý' | 'ỳ' => 'ə',
        'ĭ' => 'j',
        'ŭ' => 'w',
        '\'' => 'h',
        '.' => 'ʔ',
        'c' => 'ʃ',
        'j' => 'ʒ',
        other => other,
    })
}

#[requires(true)]
#[ensures(true)]
fn strip_vowel_diacritic(value: char) -> char {
    match value {
        'á' | 'à' => 'a',
        'é' | 'è' => 'e',
        'í' | 'ì' | 'ĭ' => 'i',
        'ó' | 'ò' => 'o',
        'ú' | 'ù' | 'ŭ' => 'u',
        'ý' | 'ỳ' => 'y',
        other => other,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bityzba::requires;
    use jbotci_interrupt::{CancellationToken, assert_exit_check};

    #[requires(!candidate.is_empty())]
    #[requires(!source.is_empty())]
    #[ensures(ret.is_finite())]
    fn reference_global_raw_similarity(
        candidate: &[IpaSegmentId],
        source: &[IpaSegmentId],
        parameters: &AlineParameters,
    ) -> f64 {
        let mut table = vec![vec![0.0; source.len() + 1]; candidate.len() + 1];
        for candidate_index in 1..=candidate.len() {
            table[candidate_index][0] = candidate_index as f64 * parameters.c_skip;
        }
        for source_index in 1..=source.len() {
            table[0][source_index] = source_index as f64 * parameters.c_skip;
        }
        for candidate_index in 1..=candidate.len() {
            for source_index in 1..=source.len() {
                let mut best = table[candidate_index - 1][source_index - 1]
                    + parameterized_substitution_score(
                        candidate[candidate_index - 1],
                        source[source_index - 1],
                        parameters,
                    );
                best = best.max(table[candidate_index - 1][source_index] + parameters.c_skip);
                best = best.max(table[candidate_index][source_index - 1] + parameters.c_skip);
                if source_index >= 2 {
                    best = best.max(
                        table[candidate_index - 1][source_index - 2]
                            + parameterized_expansion_score(
                                candidate[candidate_index - 1],
                                source[source_index - 2],
                                source[source_index - 1],
                                parameters,
                            ),
                    );
                }
                if candidate_index >= 2 {
                    best = best.max(
                        table[candidate_index - 2][source_index - 1]
                            + parameterized_expansion_score(
                                source[source_index - 1],
                                candidate[candidate_index - 2],
                                candidate[candidate_index - 1],
                                parameters,
                            ),
                    );
                }
                table[candidate_index][source_index] = best;
            }
        }
        table[candidate.len()][source.len()]
    }

    #[requires(!targets.is_empty())]
    #[ensures(!ret.is_empty())]
    fn enumerate_realizations(targets: &[PronunciationTargetId]) -> Vec<Vec<IpaSegmentId>> {
        let mut output = Vec::new();
        let mut current = targets
            .iter()
            .map(|target| target.realization(0).expect("every target is realizable"))
            .collect::<Vec<_>>();
        enumerate_realizations_at(targets, 0, &mut current, &mut output);
        output
    }

    #[requires(position <= targets.len())]
    #[requires(current.len() == targets.len())]
    #[ensures(true)]
    fn enumerate_realizations_at(
        targets: &[PronunciationTargetId],
        position: usize,
        current: &mut [IpaSegmentId],
        output: &mut Vec<Vec<IpaSegmentId>>,
    ) {
        if position == targets.len() {
            output.push(current.to_vec());
            return;
        }
        for realization_index in 0..targets[position].realization_count() {
            current[position] = targets[position]
                .realization(realization_index)
                .expect("the loop bounds the realization index");
            enumerate_realizations_at(targets, position + 1, current, output);
        }
    }

    #[requires(!candidate.is_empty())]
    #[requires(!source.is_empty())]
    #[ensures(ret.is_finite())]
    fn brute_force_target_similarity(
        scorer: &AlineScorer,
        candidate: &[PronunciationTargetId],
        source: &[PronunciationTargetId],
    ) -> f64 {
        let candidate_realizations = enumerate_realizations(candidate);
        let source_realizations = enumerate_realizations(source);
        let mut scratch = AlineSimilarityScratch::default();
        let mut best = f64::NEG_INFINITY;
        for candidate in &candidate_realizations {
            for source in &source_realizations {
                best =
                    best.max(scorer.raw_similarity_with_scratch(candidate, source, &mut scratch));
            }
        }
        best
    }

    #[requires(!candidate.is_empty())]
    #[requires(!source.is_empty())]
    #[ensures(ret.1.len() == candidate.len() && ret.2.len() == source.len())]
    fn prepare_dense_target_alignment(
        scorer: &AlineScorer,
        candidate: &[PronunciationTargetId],
        source: &[PronunciationTargetId],
    ) -> (PreparedAlineTargetInventory, Vec<usize>, Vec<usize>) {
        let mut inventory = Vec::new();
        for target in candidate.iter().chain(source) {
            if !inventory.contains(target) {
                inventory.push(*target);
            }
        }
        let candidate = candidate
            .iter()
            .map(|target| {
                inventory
                    .iter()
                    .position(|candidate| candidate == target)
                    .expect("candidate target was inserted")
            })
            .collect();
        let source = source
            .iter()
            .map(|target| {
                inventory
                    .iter()
                    .position(|candidate| candidate == target)
                    .expect("source target was inserted")
            })
            .collect();
        (
            scorer.prepare_target_inventory(&inventory),
            candidate,
            source,
        )
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|sequence| sequence.segment_count() > 0))]
    fn property_corpus() -> Vec<IpaTokenSequence> {
        [
            "klama",
            "blanu",
            "ʃoj",
            "qɑt",
            "d͡ʒa",
            "ɡʌvərnmənt",
            "tradisjon",
        ]
        .iter()
        .map(|text| tokenize_ipa_text(text).expect("property corpus tokenizes"))
        .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn replacement_quote_ipa_retains_raw_words_and_y_bu_context() {
        use jbotci_morphology::Cmavo;
        let words =
            jbotci_morphology::segment_words_with_modifiers("lo'ai y bu le'u sa'ai mi le'ai")
                .expect("one replacement quote");
        assert_eq!(words.len(), 1);
        let mut identities = Vec::new();
        visit_word_like_ipa(
            &words[0],
            LeadingPauseContext::IndependentWord,
            &mut |chunk| {
                let IpaSurfaceChunk::Word {
                    word,
                    leading_pause_context,
                } = chunk
                else {
                    panic!("raw Lojban words")
                };
                identities.push(word.cmavo().expect("raw cmavo"));
                assert_eq!(
                    leading_pause_context,
                    if word.is_cmavo(Cmavo::Y) {
                        LeadingPauseContext::BuLetterBase
                    } else {
                        LeadingPauseContext::IndependentWord
                    }
                );
                Ok(())
            },
        )
        .unwrap();
        assert_eq!(
            identities,
            [
                Cmavo::Lohai,
                Cmavo::Y,
                Cmavo::Bu,
                Cmavo::Lehu,
                Cmavo::Sahai,
                Cmavo::Mi,
                Cmavo::Lehai
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn aline_parameter_defaults_guard_current_kondrak_constants() {
        let parameters = AlineParameters::default();
        assert_eq!(parameters.c_sub, ALINE_SUBSTITUTION_CEILING);
        assert_eq!(parameters.c_exp, ALINE_EXPANSION_CEILING);
        assert_eq!(parameters.c_skip, ALINE_SKIP_SCORE);
        assert_eq!(parameters.c_vwl, ALINE_VOWEL_PENALTY);
        assert_eq!(parameters.c_flank, 0.0);
        assert_eq!(parameters.normalizer, AlineNormalizer::SourceSide);
        for feature in AlineFeature::all() {
            assert_eq!(
                parameters.saliences.value(*feature),
                feature_salience(*feature)
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn semiglobal_with_skip_rate_flanks_matches_independent_global_reference() {
        let defaults = AlineParameters::default();
        let global = AlineParameters::try_new(
            defaults.saliences.clone(),
            defaults.c_sub,
            defaults.c_exp,
            defaults.c_skip,
            defaults.c_vwl,
            defaults.c_skip,
            defaults.normalizer,
        )
        .expect("global parameters");
        let corpus = property_corpus();
        for candidate in &corpus {
            for source in &corpus {
                let actual = aline_semiglobal_raw_similarity(
                    candidate.segments(),
                    source.segments(),
                    &global,
                );
                let expected = reference_global_raw_similarity(
                    candidate.segments(),
                    source.segments(),
                    &global,
                );
                assert_eq!(actual, expected);
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn source_normalized_semiglobal_identity_is_one_over_tokenized_corpus() {
        let parameters = AlineParameters::default();
        for sequence in property_corpus() {
            assert_eq!(
                aline_semiglobal_similarity(sequence.segments(), sequence.segments(), &parameters,),
                1.0
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn free_source_flanks_preserve_contiguous_identity_window_score() {
        let parameters = AlineParameters::default();
        let candidate = tokenize_ipa_text("klama").expect("candidate");
        let source = tokenize_ipa_text("xklamah").expect("containing source");
        let raw =
            aline_semiglobal_raw_similarity(candidate.segments(), source.segments(), &parameters);
        let window_self = aline_semiglobal_raw_similarity(
            candidate.segments(),
            candidate.segments(),
            &parameters,
        );
        assert_eq!(raw, window_self);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn raw_alignment_regimes_are_nested_over_pair_corpus() {
        let semiglobal = AlineParameters::default();
        let global = AlineParameters::try_new(
            semiglobal.saliences.clone(),
            semiglobal.c_sub,
            semiglobal.c_exp,
            semiglobal.c_skip,
            semiglobal.c_vwl,
            semiglobal.c_skip,
            semiglobal.normalizer,
        )
        .expect("global parameters");
        let corpus = property_corpus();
        for candidate in &corpus {
            for source in &corpus {
                let local = aline_raw_similarity(candidate.segments(), source.segments());
                let semi = aline_semiglobal_raw_similarity(
                    candidate.segments(),
                    source.segments(),
                    &semiglobal,
                );
                let full = aline_semiglobal_raw_similarity(
                    candidate.segments(),
                    source.segments(),
                    &global,
                );
                assert!(local >= semi, "local {local} < semi-global {semi}");
                assert!(semi >= full, "semi-global {semi} < global {full}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bracketed_ipa_and_lojban_sound_queries_tokenize_to_the_same_word() {
        let bracketed = sound_query_to_token_sequence("[ˈkla.ma]", &CancellationToken::never())
            .expect("bracketed IPA");
        let lojban = sound_query_to_token_sequence("klama", &CancellationToken::never())
            .expect("Lojban query");

        assert_eq!(bracketed.segment_count(), 5);
        assert_eq!(lojban.segment_count(), 5);
        assert_eq!(
            aline_phonetic_similarity(bracketed.view(), lojban.view()),
            1.0
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn aline_tokenizer_prefers_long_affricate_segments() {
        let tied_affricate = tokenize_ipa_text("t͡ʃa").expect("tie-bar affricate");
        let plain_affricate = tokenize_ipa_text("tʃa").expect("plain affricate");
        let separated = tokenize_ipa_text("t.ʃ.a").expect("separated segments");

        assert_eq!(tied_affricate.segment_count(), 2);
        assert_eq!(plain_affricate.segment_count(), 2);
        assert_eq!(separated.segment_count(), 3);
        assert!(
            aline_phonetic_similarity(tied_affricate.view(), plain_affricate.view())
                > aline_phonetic_similarity(tied_affricate.view(), separated.view())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn aspirated_segment_variants_preserve_plain_consonant_features() {
        for (aspirated_symbol, plain_symbol) in [
            ("pʰ", "p"),
            ("bʰ", "b"),
            ("tʰ", "t"),
            ("dʰ", "d"),
            ("ʈʰ", "ʈ"),
            ("ɖʰ", "ɖ"),
            ("cʰ", "c"),
            ("ɟʰ", "ɟ"),
            ("kʰ", "k"),
            ("gʰ", "g"),
            ("qʰ", "q"),
            ("ɢʰ", "ɢ"),
            ("tʃʰ", "tʃ"),
            ("dʒʰ", "dʒ"),
            ("tsʰ", "ts"),
            ("dzʰ", "dz"),
            ("tɕʰ", "tɕ"),
            ("dʑʰ", "dʑ"),
            ("ʈʂʰ", "ʈʂ"),
            ("ɖʐʰ", "ɖʐ"),
        ] {
            let sequence = tokenize_ipa_text(aspirated_symbol).expect("aspirated IPA segment");
            let [segment] = sequence.segments() else {
                panic!("{aspirated_symbol} should tokenize as exactly one IPA segment");
            };
            assert_eq!(ipa_segment_symbol(*segment), Some(aspirated_symbol));

            let aspirated_features = segment_features(*segment);
            let plain_features = derive_aline_features(plain_symbol);
            assert_eq!(aspirated_features.aspirated_value, 1.0);
            assert_eq!(aspirated_features.long_value, 0.0);
            for feature in AlineFeature::all()
                .iter()
                .copied()
                .filter(|feature| *feature != AlineFeature::Aspirated)
            {
                assert_eq!(
                    feature_value(feature, aspirated_features),
                    feature_value(feature, plain_features),
                    "{aspirated_symbol} should preserve the {feature:?} feature of {plain_symbol}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_inventory_additions_have_expected_aline_features() {
        let features = |symbol| {
            let sequence = tokenize_ipa_text(symbol).expect("supported IPA segment");
            let [segment] = sequence.segments() else {
                panic!("{symbol} should tokenize as exactly one IPA segment");
            };
            segment_features(*segment)
        };

        let voiceless_alveolo_palatal = features("ɕ");
        assert_eq!(voiceless_alveolo_palatal.place_value, 0.725);
        assert_eq!(voiceless_alveolo_palatal.manner_value, 0.8);
        assert_eq!(voiceless_alveolo_palatal.voice_value, 0.0);

        let voiced_alveolo_palatal = features("ʑ");
        assert_eq!(voiced_alveolo_palatal.place_value, 0.725);
        assert_eq!(voiced_alveolo_palatal.manner_value, 0.8);
        assert_eq!(voiced_alveolo_palatal.voice_value, 1.0);

        let alveolo_palatal_affricate = features("tɕ");
        assert_eq!(alveolo_palatal_affricate.place_value, 0.725);
        assert_eq!(alveolo_palatal_affricate.manner_value, 0.9);
        assert_eq!(alveolo_palatal_affricate.retroflex_value, 0.0);

        let retroflex_affricate = features("ʈʂ");
        assert_eq!(retroflex_affricate.place_value, 0.8);
        assert_eq!(retroflex_affricate.manner_value, 0.9);
        assert_eq!(retroflex_affricate.retroflex_value, 1.0);

        let labial_affricate = features("pf");
        assert_eq!(labial_affricate.place_value, 0.95);
        assert_eq!(labial_affricate.manner_value, 0.9);
        assert_eq!(labial_affricate.voice_value, 0.0);

        let palatal_glide = features("j");
        assert_eq!(
            features("ɥ"),
            AlineFeatures {
                round_value: 1.0,
                ..palatal_glide
            }
        );
        let labiovelar_glide = features("w");
        assert_eq!(
            features("ʍ"),
            AlineFeatures {
                voice_value: 0.0,
                ..labiovelar_glide
            }
        );

        assert_eq!(features("ɫ"), features("l"));
        let retroflex_lateral = features("ɭ");
        assert_eq!(retroflex_lateral.place_value, 0.8);
        assert_eq!(retroflex_lateral.retroflex_value, 1.0);
        assert_eq!(retroflex_lateral.lateral_value, 1.0);
        let palatal_lateral = features("ʎ");
        assert_eq!(palatal_lateral.place_value, 0.7);
        assert_eq!(palatal_lateral.lateral_value, 1.0);

        assert_eq!(features("ɪ"), features("i"));
        assert_eq!(features("ʊ"), features("u"));
        assert_eq!(features("ʏ"), features("y"));
        for rhotic_vowel in ["ɚ", "ɝ"] {
            let rhotic = features(rhotic_vowel);
            assert!(!rhotic.is_consonant);
            assert_eq!(rhotic.manner_value, 0.2);
            assert_eq!(rhotic.high_value, 0.5);
            assert_eq!(rhotic.back_value, 0.5);
            assert_eq!(rhotic.retroflex_value, 1.0);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_static_ipa_segment_has_an_explicit_place_classification() {
        assert_eq!(CONSONANT_PLACE_SETS.len(), 12);

        let mut saw_rhotic_vowels = 0usize;
        for index in 0..IPA_SEGMENT_SYMBOLS.len() {
            let id = IpaSegmentId::from_static_index(index as u16);
            let symbol = ipa_segment_symbol(id).expect("static IPA symbol");
            let base_symbol = strip_length_mark(strip_aspiration_mark(symbol));
            let features = segment_features(id);
            if features.is_consonant {
                let matching: Vec<_> = CONSONANT_PLACE_SETS
                    .iter()
                    .filter(|(symbols, _)| symbols.contains(&base_symbol))
                    .collect();
                assert_eq!(
                    matching.len(),
                    1,
                    "consonant id {index} (`{symbol}`, base `{base_symbol}`) must belong to exactly one place set, matched {matching:?}"
                );
                let expected_place = matching[0].1;
                assert_eq!(
                    features.place_value, expected_place,
                    "consonant id {index} (`{symbol}`) place mismatch"
                );
                assert!((0.1..=1.0).contains(&features.place_value));
            } else {
                assert_eq!(
                    features.place_value, -1.0,
                    "vowel id {index} (`{symbol}`) must have place -1.0"
                );
                if matches!(base_symbol, "ɚ" | "ɝ") {
                    assert_eq!(features.retroflex_value, 1.0);
                    saw_rhotic_vowels += 1;
                }
            }
        }
        assert_eq!(saw_rhotic_vowels, 2);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn affricate_static_ids_have_release_place_and_expected_aspiration() {
        for (ids, expected_place) in [
            (&[56_u16, 57, 58, 59, 126, 127][..], 0.75),
            (&[60_u16, 61, 128, 129][..], 0.85),
        ] {
            for &raw_id in ids {
                let id = IpaSegmentId::from_static_index(raw_id);
                let features = segment_features(id);
                let expected_aspirated = if (126..=129).contains(&raw_id) {
                    1.0
                } else {
                    0.0
                };
                assert_eq!(
                    features.place_value,
                    expected_place,
                    "id {raw_id} (`{:?}`) place",
                    ipa_segment_symbol(id)
                );
                assert_eq!(
                    features.manner_value,
                    0.9,
                    "id {raw_id} (`{:?}`) manner",
                    ipa_segment_symbol(id)
                );
                assert_eq!(
                    features.aspirated_value,
                    expected_aspirated,
                    "id {raw_id} (`{:?}`) aspiration",
                    ipa_segment_symbol(id)
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn affricate_spellings_preserve_ids_and_features_across_tie_bars_and_aspiration() {
        for (spellings, expected_id, expected_place, expected_aspirated) in [
            (["tʃ", "t\u{0361}ʃ", "t\u{035C}ʃ"], 58_u16, 0.75, 0.0),
            (["dʒ", "d\u{0361}ʒ", "d\u{035C}ʒ"], 59_u16, 0.75, 0.0),
            (["ts", "t\u{0361}s", "t\u{035C}s"], 60_u16, 0.85, 0.0),
            (["dz", "d\u{0361}z", "d\u{035C}z"], 61_u16, 0.85, 0.0),
            (["tʃʰ", "t\u{0361}ʃʰ", "t\u{035C}ʃʰ"], 126_u16, 0.75, 1.0),
            (["dʒʰ", "d\u{0361}ʒʰ", "d\u{035C}ʒʰ"], 127_u16, 0.75, 1.0),
            (["tsʰ", "t\u{0361}sʰ", "t\u{035C}sʰ"], 128_u16, 0.85, 1.0),
            (["dzʰ", "d\u{0361}zʰ", "d\u{035C}zʰ"], 129_u16, 0.85, 1.0),
        ] {
            let expected_features = segment_features(IpaSegmentId::from_static_index(expected_id));
            assert_eq!(expected_features.place_value, expected_place);
            assert_eq!(expected_features.manner_value, 0.9);
            assert_eq!(expected_features.aspirated_value, expected_aspirated);

            let baseline_syllable =
                tokenize_ipa_text(&format!("{}a", spellings[0])).expect("affricate syllable");
            for spelling in spellings {
                let single = tokenize_ipa_text(spelling).expect("affricate token");
                let [segment] = single.segments() else {
                    panic!("{spelling} must tokenize as one segment");
                };
                assert_eq!(segment.get(), expected_id, "{spelling}");
                assert_eq!(segment_features(*segment), expected_features, "{spelling}");

                let syllable =
                    tokenize_ipa_text(&format!("{spelling}a")).expect("affricate syllable");
                assert_eq!(syllable, baseline_syllable, "{spelling}a");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn affricate_syllable_similarities_match_release_place_ratios() {
        let cancel = CancellationToken::never();
        for (query_ipa, lojban_word, expected_ratio) in [
            ("tʃa", "ca", 45.0 / 50.0),
            ("tʃa", "ka", 39.0 / 50.0),
            ("tʃa", "xa", 39.0 / 50.0),
            ("dʒa", "ja", 45.0 / 50.0),
            ("dʒa", "ga", 39.0 / 50.0),
            ("tsa", "ta", 45.0 / 50.0),
            ("tsa", "ca", 41.0 / 50.0),
            ("tsa", "ka", 35.0 / 50.0),
            ("dza", "da", 45.0 / 50.0),
            ("dza", "za", 45.0 / 50.0),
            ("dza", "ja", 41.0 / 50.0),
        ] {
            let query = tokenize_ipa_text(query_ipa).expect("query IPA");
            let rendered = lojban_text_to_tokenized_ipa(lojban_word, &cancel).expect("Lojban IPA");
            let concrete = aline_phonetic_similarity(query.view(), rendered.token_sequence.view());
            assert!(
                (concrete - expected_ratio).abs() < 1e-12,
                "{query_ipa} vs {lojban_word}: concrete {concrete} != {expected_ratio}"
            );

            let query_seq = sound_query_to_sequence(&format!("[{query_ipa}]"), &cancel)
                .expect("bracketed query");
            let prepared = prepare_sound_query(&query_seq, &cancel).expect("prepared query");
            let target_seq =
                lojban_text_to_pronunciation_targets(lojban_word, &cancel).expect("Lojban targets");
            let mut scratch = AlineSimilarityScratch::default();
            let targeted = prepared.similarity_with_scratch(target_seq.view(), &mut scratch);
            assert!(
                (targeted - expected_ratio).abs() < 1e-12,
                "{query_ipa} vs {lojban_word}: targeted {targeted} != {expected_ratio}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn aline_similarity_distinguishes_aspiration_from_identity_and_voicing() {
        let aspirated = tokenize_ipa_text("pʰa").expect("aspirated consonant");
        let plain = tokenize_ipa_text("pa").expect("plain consonant");
        let voiced = tokenize_ipa_text("ba").expect("voiced consonant");

        assert_eq!(aspirated.segment_count(), 2);
        assert_eq!(ipa_segment_symbol(aspirated.segments()[0]), Some("pʰ"));
        assert_ne!(aspirated.segments(), plain.segments());

        let aspiration_similarity = aline_phonetic_similarity(aspirated.view(), plain.view());
        let voicing_similarity = aline_phonetic_similarity(aspirated.view(), voiced.view());
        let identity_similarity = aline_phonetic_similarity(plain.view(), plain.view());
        assert!(aspiration_similarity > voicing_similarity);
        assert!(identity_similarity > aspiration_similarity);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn aline_tokenizer_ignores_aspiration_outside_supported_consonants() {
        assert_eq!(
            tokenize_ipa_text("sʰa").expect("aspirated fricative fallback"),
            tokenize_ipa_text("sa").expect("plain fricative")
        );
        assert_eq!(
            tokenize_ipa_text("aʰ").expect("aspirated vowel fallback"),
            tokenize_ipa_text("a").expect("plain vowel")
        );
        assert_eq!(
            tokenize_ipa_text("ʰpa").expect("preaspiration fallback"),
            tokenize_ipa_text("pa").expect("plain consonant")
        );

        let tied = tokenize_ipa_text("t͡ʃʰa").expect("tie-bar aspirated affricate");
        let untied = tokenize_ipa_text("tʃʰa").expect("untied aspirated affricate");
        assert_eq!(tied, untied);
        assert_eq!(ipa_segment_symbol(tied.segments()[0]), Some("tʃʰ"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn aline_tokenizer_accepts_gimfihi_ipa_normalization_inputs() {
        let normalized = tokenize_ipa_text("ɡátʰ").expect("normalized IPA input");
        let plain = tokenize_ipa_text("gat").expect("plain IPA input");
        let tied = tokenize_ipa_text("d͡ʒa").expect("tie-bar affricate");
        let untied = tokenize_ipa_text("dʒa").expect("untied affricate");

        assert_eq!(normalized.segment_count(), 3);
        assert_eq!(ipa_segment_symbol(normalized.segments()[2]), Some("tʰ"));
        let normalized_similarity = aline_phonetic_similarity(normalized.view(), plain.view());
        assert!(normalized_similarity > 0.9);
        assert!(normalized_similarity < 1.0);
        assert_eq!(aline_phonetic_similarity(tied.view(), untied.view()), 1.0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nfd_unstable_ipa_segments_match_their_table_entries() {
        for symbol in ["ç", "ä", "äː"] {
            let sequence = tokenize_ipa_text(symbol).expect("IPA segment tokenizes");
            let [segment] = sequence.segments() else {
                panic!("{symbol} should tokenize as exactly one IPA segment");
            };

            assert_eq!(ipa_segment_symbol(*segment), Some(symbol));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn aline_similarity_reuses_scratch_without_changing_scores() {
        let long = sound_query_to_token_sequence("klama", &CancellationToken::never())
            .expect("longer query");
        let short = sound_query_to_token_sequence("ka", &CancellationToken::never())
            .expect("shorter query");
        let different = sound_query_to_token_sequence("coi", &CancellationToken::never())
            .expect("different query");
        let mut scratch = AlineSimilarityScratch::default();

        assert_eq!(
            aline_phonetic_similarity_with_scratch(long.view(), short.view(), &mut scratch),
            aline_phonetic_similarity(long.view(), short.view())
        );
        assert_eq!(
            aline_phonetic_similarity_with_scratch(short.view(), long.view(), &mut scratch),
            aline_phonetic_similarity(short.view(), long.view())
        );
        assert_eq!(
            aline_phonetic_similarity_with_scratch(different.view(), long.view(), &mut scratch),
            aline_phonetic_similarity(different.view(), long.view())
        );
        assert_eq!(
            aline_phonetic_similarity_with_scratch(long.view(), long.view(), &mut scratch),
            1.0
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lojban_r_target_has_exactly_the_consensus_consonantal_realizations() {
        let target = lojban_r_pronunciation_target();
        let symbols = (0..target.realization_count())
            .map(|index| {
                ipa_segment_symbol(
                    target
                        .realization(index)
                        .expect("realization index is in range"),
                )
                .expect("concrete realization has a symbol")
            })
            .collect::<Vec<_>>();
        assert_eq!(symbols, ["r", "ɾ", "ɹ", "ʀ", "ɻ", "ʁ", "ɽ"]);
        assert!(!symbols.contains(&"ɚ"));
        assert!(!symbols.contains(&"ɝ"));
        assert_eq!(
            lojban_gismu_letter_to_pronunciation_target('r'),
            Some(target)
        );
        for letter in "bcdfgjklmnpstvxzaeiou".chars() {
            assert_eq!(
                lojban_gismu_letter_to_pronunciation_target(letter)
                    .expect("Lojban target")
                    .realization_count(),
                1,
                "only r may have zero-cost alternatives: {letter}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_consonantal_rhotic_matches_target_r_at_identity() {
        let candidate = make_target_sequence(vec![lojban_r_pronunciation_target()]);
        for symbol in ["r", "ɾ", "ɹ", "ʀ", "ɻ", "ʁ", "ɽ"] {
            let query = new!(SoundQuerySequence::Concrete(
                tokenize_ipa_text(symbol).expect("supported rhotic")
            ));
            let prepared = prepare_sound_query(&query, &CancellationToken::never())
                .expect("a default token stays clear");
            let mut scratch = AlineSimilarityScratch::default();
            assert_eq!(
                prepared.similarity_with_scratch(candidate.view(), &mut scratch),
                1.0,
                "target r should accept [{symbol}] without cost"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn concrete_rhotic_similarity_remains_feature_distinct_and_bit_exact() {
        let trill = tokenize_ipa_text("r").expect("alveolar trill");
        // These are the exact normalized outputs of the pre-target concrete
        // feature arithmetic, including its IEEE-754 rounding. Pinning bits
        // avoids replacing that compatibility oracle with idealized decimal
        // scores that differ by one or two ULPs.
        for (symbol, expected_bits) in [
            ("r", 4_607_182_418_800_017_408),
            ("ɾ", 4_606_539_047_424_678_766),
            ("ɹ", 4_605_895_676_049_340_123),
            ("ʀ", 4_603_579_539_098_121_011),
            ("ɻ", 4_602_807_493_447_714_641),
            ("ʁ", 4_601_906_773_522_240_539),
            ("ɽ", 4_603_450_864_823_053_285),
        ] {
            let concrete = tokenize_ipa_text(symbol).expect("supported rhotic");
            let actual = aline_phonetic_similarity(trill.view(), concrete.view());
            assert_eq!(actual.to_bits(), expected_bits, "concrete r/{symbol}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn prepared_target_dp_equals_brute_force_realization_enumeration() {
        let r = lojban_r_pronunciation_target();
        let a = lojban_gismu_letter_to_pronunciation_target('a').expect("a target");
        let cases = [
            (vec![r], vec![r]),
            (vec![r], vec![r, a]),
            (vec![r, a], vec![r]),
            (vec![r, r], vec![r, r]),
            (vec![a, r], vec![r, a]),
        ];
        let scorer = AlineScorer::new(AlineParameters::default());
        let mut scratch = AlineSimilarityScratch::default();
        for (candidate, source) in cases {
            let expected = brute_force_target_similarity(&scorer, &candidate, &source);
            let (prepared, candidate, source) =
                prepare_dense_target_alignment(&scorer, &candidate, &source);
            let actual = prepared.raw_similarity_with_scratch(&candidate, &source, &mut scratch);
            assert_eq!(actual.to_bits(), expected.to_bits());
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn prepared_target_to_concrete_dp_covers_both_expansions_and_adjacent_r() {
        let r = lojban_r_pronunciation_target();
        let a = lojban_gismu_letter_to_pronunciation_target('a').expect("a target");
        let cases = [
            (vec![r], "aɾ"),
            (vec![a, r], "ɾ"),
            (vec![r], "ʁ"),
            (vec![r, r], "ʁɽ"),
        ];
        let scorer = AlineScorer::new(AlineParameters::default());
        let mut prepared_scratch = AlineSimilarityScratch::default();
        let mut oracle_scratch = AlineSimilarityScratch::default();
        for (candidate, source_text) in cases {
            let source = tokenize_ipa_text(source_text).expect("concrete source");
            let mut inventory = Vec::new();
            for target in &candidate {
                if !inventory.contains(target) {
                    inventory.push(*target);
                }
            }
            let dense = candidate
                .iter()
                .map(|target| {
                    inventory
                        .iter()
                        .position(|candidate| candidate == target)
                        .expect("target is in inventory")
                })
                .collect::<Vec<_>>();
            let targets = scorer.prepare_target_inventory(&inventory);
            let prepared = scorer.prepare_target_source(&targets, source.segments());
            let actual = prepared.raw_similarity_with_scratch(&dense, &mut prepared_scratch);
            let expected = enumerate_realizations(&candidate)
                .iter()
                .map(|realization| {
                    scorer.raw_similarity_with_scratch(
                        realization,
                        source.segments(),
                        &mut oracle_scratch,
                    )
                })
                .fold(f64::NEG_INFINITY, f64::max);
            assert_eq!(actual.to_bits(), expected.to_bits(), "{source_text}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn expansion_selects_a_reused_target_realization_jointly() {
        let scorer = AlineScorer::new(AlineParameters::default());
        let r_target = PronunciationUnit::target(lojban_r_pronunciation_target());
        let alveolar =
            PronunciationUnit::concrete(tokenize_ipa_text("r").expect("r").segments()[0]);
        let uvular =
            PronunciationUnit::concrete(tokenize_ipa_text("ʁ").expect("uvular r").segments()[0]);
        let joint = scorer.maximized_expansion_score(r_target, alveolar, uvular);
        let independently_selected_incorrect_score = scorer.parameters.c_exp;
        assert!(joint < independently_selected_incorrect_score);
        let explicit_joint = (0..r_target.realization_count())
            .map(|index| {
                scorer.expansion_score(
                    r_target.realization(index),
                    alveolar.realization(0),
                    uvular.realization(0),
                )
            })
            .fold(f64::NEG_INFINITY, f64::max);
        assert_eq!(joint.to_bits(), explicit_joint.to_bits());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn target_normalizers_preserve_rhotic_identity_and_bounds() {
        let target_id = lojban_r_pronunciation_target();
        for normalizer in [
            AlineNormalizer::SourceSide,
            AlineNormalizer::CandidateSide,
            AlineNormalizer::Symmetric,
        ] {
            let defaults = AlineParameters::default();
            let parameters = AlineParameters::try_new(
                defaults.saliences.clone(),
                defaults.c_sub,
                defaults.c_exp,
                defaults.c_skip,
                defaults.c_vwl,
                defaults.c_flank,
                normalizer,
            )
            .expect("normalizer parameters");
            let scorer = AlineScorer::new(parameters);
            let targets = scorer.prepare_target_inventory(&[target_id]);
            let target_self =
                targets.self_similarity_with_scratch(&[0], &mut AlineSimilarityScratch::default());
            for symbol in ["r", "ɾ", "ɹ", "ʀ", "ɻ", "ʁ", "ɽ"] {
                let source = tokenize_ipa_text(symbol).expect("supported rhotic");
                let prepared = scorer.prepare_target_source(&targets, source.segments());
                let mut scratch = AlineSimilarityScratch::default();
                let raw = prepared.raw_similarity_with_scratch(&[0], &mut scratch);
                let source_self =
                    scorer.self_similarity_with_scratch(source.segments(), &mut scratch);
                let normalized = scorer.normalize(raw, target_self, source_self);
                assert_eq!(normalized, 1.0, "{normalizer:?} / {symbol}");
                assert!((0.0..=1.0).contains(&normalized));
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn no_r_targets_are_bit_identical_to_concrete_scoring() {
        for text in ["klama", "abata'adj"] {
            let concrete = lojban_text_to_tokenized_ipa(text, &CancellationToken::never())
                .expect("concrete no-r pronunciation")
                .token_sequence;
            let targets = lojban_text_to_pronunciation_targets(text, &CancellationToken::never())
                .expect("no-r pronunciation targets");
            let realized = targets
                .targets()
                .iter()
                .map(|target| {
                    assert_eq!(target.realization_count(), 1, "{text}");
                    target.realization(0).expect("singleton realization")
                })
                .collect::<Vec<_>>();
            assert_eq!(realized, concrete.segments(), "{text}");
            assert_eq!(
                targets.self_similarity().to_bits(),
                concrete.self_similarity().to_bits(),
                "{text}",
            );
        }

        let concrete_candidate = lojban_text_to_tokenized_ipa("klama", &CancellationToken::never())
            .expect("concrete candidate")
            .token_sequence;
        let target_candidate =
            lojban_text_to_pronunciation_targets("klama", &CancellationToken::never())
                .expect("target candidate");
        let source = tokenize_ipa_text("xklamah").expect("concrete source");
        for normalizer in [
            AlineNormalizer::SourceSide,
            AlineNormalizer::CandidateSide,
            AlineNormalizer::Symmetric,
        ] {
            let defaults = AlineParameters::default();
            let parameters = AlineParameters::try_new(
                defaults.saliences.clone(),
                defaults.c_sub,
                defaults.c_exp,
                defaults.c_skip,
                defaults.c_vwl,
                defaults.c_flank,
                normalizer,
            )
            .expect("normalizer parameters");
            let scorer = AlineScorer::new(parameters);
            let mut inventory = Vec::new();
            for target in target_candidate.targets() {
                if !inventory.contains(target) {
                    inventory.push(*target);
                }
            }
            let dense = target_candidate
                .targets()
                .iter()
                .map(|target| {
                    inventory
                        .iter()
                        .position(|candidate| candidate == target)
                        .expect("target is in inventory")
                })
                .collect::<Vec<_>>();
            let targets = scorer.prepare_target_inventory(&inventory);
            let prepared = scorer.prepare_target_source(&targets, source.segments());
            let mut target_scratch = AlineSimilarityScratch::default();
            let target_raw = prepared.raw_similarity_with_scratch(&dense, &mut target_scratch);
            let target_self = targets.self_similarity_with_scratch(&dense, &mut target_scratch);
            let source_self =
                scorer.self_similarity_with_scratch(source.segments(), &mut target_scratch);
            let target_score = scorer.normalize(target_raw, target_self, source_self);

            let mut concrete_scratch = AlineSimilarityScratch::default();
            let concrete_raw = scorer.raw_similarity_with_scratch(
                concrete_candidate.segments(),
                source.segments(),
                &mut concrete_scratch,
            );
            let concrete_self = scorer
                .self_similarity_with_scratch(concrete_candidate.segments(), &mut concrete_scratch);
            let concrete_source_self =
                scorer.self_similarity_with_scratch(source.segments(), &mut concrete_scratch);
            let concrete_score =
                scorer.normalize(concrete_raw, concrete_self, concrete_source_self);
            assert_eq!(target_raw.to_bits(), concrete_raw.to_bits());
            assert_eq!(target_self.to_bits(), concrete_self.to_bits());
            assert_eq!(target_score.to_bits(), concrete_score.to_bits());
        }

        let query = new!(SoundQuerySequence::Concrete(source.clone()));
        let prepared = prepare_sound_query(&query, &CancellationToken::never())
            .expect("a default token stays clear");
        let mut scratch = AlineSimilarityScratch::default();
        let target_local = prepared.similarity_with_scratch(target_candidate.view(), &mut scratch);
        let concrete_local = aline_phonetic_similarity(concrete_candidate.view(), source.view());
        assert_eq!(target_local.to_bits(), concrete_local.to_bits());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syllabic_r_is_accepted_without_blessing_modifier_collapse() {
        // Issue #592 owns preserving syllabicity in concrete IPA tokens. This
        // score-level assertion only records that current [r̩] input remains an
        // acceptable realization of Lojban r.
        let candidate = make_target_sequence(vec![lojban_r_pronunciation_target()]);
        let query = new!(SoundQuerySequence::Concrete(
            tokenize_ipa_text("r̩").expect("syllabic r input")
        ));
        let prepared = prepare_sound_query(&query, &CancellationToken::never())
            .expect("a default token stays clear");
        assert_eq!(
            prepared
                .similarity_with_scratch(candidate.view(), &mut AlineSimilarityScratch::default(),),
            1.0
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rhotic_vowels_are_not_target_r_and_vowel_r_can_receive_expansion_credit() {
        let candidate = make_target_sequence(vec![lojban_r_pronunciation_target()]);
        let similarity = |symbol| {
            let query = new!(SoundQuerySequence::Concrete(
                tokenize_ipa_text(symbol).expect("supported IPA")
            ));
            prepare_sound_query(&query, &CancellationToken::never())
                .expect("a default token stays clear")
                .similarity_with_scratch(candidate.view(), &mut AlineSimilarityScratch::default())
        };
        assert!(similarity("ɚ") < similarity("ɾ"));

        let saliences = AlineSaliences::default()
            .with_feature(AlineFeature::Syllabic, 0.0)
            .expect("valid salience")
            .with_feature(AlineFeature::Place, 0.0)
            .expect("valid salience")
            .with_feature(AlineFeature::Manner, 0.0)
            .expect("valid salience")
            .with_feature(AlineFeature::Retroflex, 0.0)
            .expect("valid salience");
        let defaults = AlineParameters::default();
        let parameters = AlineParameters::try_new(
            saliences,
            defaults.c_sub,
            defaults.c_exp,
            defaults.c_skip,
            defaults.c_vwl,
            defaults.c_flank,
            defaults.normalizer,
        )
        .expect("expansion-demonstration parameters");
        let scorer = AlineScorer::new(parameters);
        let e = lojban_gismu_letter_to_pronunciation_target('e').expect("e target");
        let r = lojban_r_pronunciation_target();
        let targets = scorer.prepare_target_inventory(&[e, r]);
        let source = tokenize_ipa_text("ɚ").expect("rhotic vowel");
        let prepared = scorer.prepare_target_source(&targets, source.segments());
        let raw =
            prepared.raw_similarity_with_scratch(&[0, 1], &mut AlineSimilarityScratch::default());
        let expansion = scorer.maximized_expansion_score(
            PronunciationUnit::concrete(source.segments()[0]),
            PronunciationUnit::target(e),
            PronunciationUnit::target(r),
        );
        assert!(expansion > 0.0);
        assert_eq!(raw.to_bits(), expansion.to_bits());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn prepared_source_tables_are_bit_exact_with_concrete_oracle() {
        let target_segments = "bdfkmnraeiou"
            .chars()
            .map(|letter| lojban_gismu_letter_to_ipa_segment(letter).expect("target segment"))
            .collect::<Vec<_>>();
        let sources = ["a", "fɚmɛnt", "feɾment", "taxamːur", "pɘnapaian"];
        let parameter_sets = [
            AlineParameters::default(),
            AlineParameters::try_new(
                AlineSaliences::default()
                    .with_feature(AlineFeature::Place, 31.25)
                    .expect("valid salience"),
                37.0,
                18.5,
                -7.0,
                4.0,
                -2.5,
                AlineNormalizer::Symmetric,
            )
            .expect("valid nondefault parameters"),
        ];

        for parameters in parameter_sets {
            let scorer = AlineScorer::new(parameters);
            for source_text in sources {
                let source = tokenize_ipa_text(source_text).expect("source");
                let prepared = scorer.prepare_source(&target_segments, source.segments());
                let mut dense_candidate = vec![0; 4];
                let mut concrete_candidate = vec![target_segments[0]; 4];
                let mut oracle_scratch = AlineSimilarityScratch::default();
                let mut prepared_scratch = AlineSimilarityScratch::default();
                for encoded in 0..target_segments.len().pow(4) {
                    let mut remaining = encoded;
                    for index in (0..4).rev() {
                        dense_candidate[index] = remaining % target_segments.len();
                        concrete_candidate[index] = target_segments[dense_candidate[index]];
                        remaining /= target_segments.len();
                    }
                    let oracle = scorer.raw_similarity_with_scratch(
                        &concrete_candidate,
                        source.segments(),
                        &mut oracle_scratch,
                    );
                    let actual = prepared
                        .raw_similarity_with_scratch(&dense_candidate, &mut prepared_scratch);
                    assert_eq!(actual.to_bits(), oracle.to_bits());
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn aline_similarity_sorts_descending_with_dictionary_order_tie_breaks() {
        let mut scored = vec![(2, 0.5), (1, 0.8), (0, 0.8), (3, 0.2)];
        scored.sort_by(|left, right| compare_similarity_then_index(*left, *right));

        assert_eq!(scored, vec![(0, 0.8), (1, 0.8), (2, 0.5), (3, 0.2)]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn renders_standard_lojban_ipa() {
        assert_eq!(
            lojban_text_to_ipa("klama", &CancellationToken::never()).expect("IPA"),
            "ˈkla.ma"
        );
        assert_eq!(
            lojban_text_to_ipa("coi", &CancellationToken::never()).expect("IPA"),
            "ʃoj"
        );
    }

    /// The last load in preparation is the last expansion row.
    ///
    /// A one-phone query still builds that row. The shared exit check proves
    /// that the load before a finished table turns a late flag into an interrupt.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_late_trip_stops_prepare_sound_query() {
        let query = new!(SoundQuerySequence::Concrete(
            tokenize_ipa_text("a").expect("a is one phone")
        ));
        assert_exit_check(
            |token| prepare_sound_query(&query, token),
            |error| matches!(error, jbotci_interrupt::Interrupted),
        );
    }

    /// Cancellation inside the expansion rows of `prepare_sound_query`.
    ///
    /// A 200-phone query builds 200 rows and each row loads the flag first.
    /// Both stage triggers run: at the first row poll, and right after row 0's
    /// clear poll so row 0 finishes and row 1 observes the set flag.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stage_trigger_stops_prepare_sound_query() {
        let query = new!(SoundQuerySequence::Concrete(
            tokenize_ipa_text(&"a".repeat(200)).expect("a run of a is phones")
        ));
        let prepared = prepare_sound_query(&query, &CancellationToken::never())
            .expect("a clear flag prepares a long query");
        assert_eq!(prepared.query_len, 200);
        let stage = jbotci_interrupt::CancellationStage::new("phonetic.prepare");
        for after_first_clear in [false, true] {
            let source = jbotci_interrupt::CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let stopped = prepare_sound_query(&query, &token);
            assert!(observer.trigger_fired(), "the prepare trigger must fire");
            assert!(
                observer.work_saw(stage, &token),
                "prepare work must see the root flag"
            );
            assert!(
                matches!(stopped, Err(jbotci_interrupt::Interrupted)),
                "the stage trip must be an interrupt, not a finished table"
            );
        }
    }
}

#[requires(true)]
#[ensures(ret.get() == usize::MAX)]
fn unlimited_ipa_limit() -> jbotci_budget::ByteLimit {
    jbotci_budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit")
}

#[requires(true)]
#[ensures(true)]
fn no_pronounceable_words_with_limit(
    source: &str,
    limit: jbotci_budget::ByteLimit,
) -> PhoneticError {
    if source
        .len()
        .checked_add(28)
        .is_none_or(|bytes| bytes > limit.get())
    {
        PhoneticError::OutputLimit { limit }
    } else {
        PhoneticError::NoPronounceableWords {
            input: source.to_owned(),
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn ipa_morphology_text_with_limit(
    words: &[WordLike],
    source: &str,
    limit: jbotci_budget::ByteLimit,
) -> Result<String, PhoneticError> {
    let scope = jbotci_budget::TextScope::new(limit);
    let mut rendered = scope.buffer();
    let pronounced = walk_ipa(words, source, |chunk, pause_before| {
        append_ipa(&mut rendered, &chunk, pause_before)
            .map_err(|_| PhoneticError::OutputLimit { limit })
    })?;
    if !pronounced {
        return Err(no_pronounceable_words_with_limit(source, limit));
    }
    scope
        .finish(rendered.into_piece())
        .map_err(|_| PhoneticError::OutputLimit { limit })
}

#[cfg(test)]
mod bounded_ipa_tests {
    use super::*;

    #[requires(!source.is_empty() && !expected.is_empty())]
    #[ensures(true)]
    fn assert_display(source: &str, expected: &str) {
        let words = segment_lojban_text(source, &CancellationToken::never()).unwrap();
        let limit = jbotci_budget::ByteLimit::new(expected.len()).unwrap();
        assert_eq!(
            ipa_morphology_text(&words, source).unwrap(),
            expected,
            "{source}"
        );
        assert_eq!(
            ipa_morphology_text_with_limit(&words, source, limit).unwrap(),
            expected,
            "{source} at {} bytes",
            limit.get(),
        );
    }

    #[requires(!source.is_empty() && bytes > 0)]
    #[ensures(true)]
    fn assert_display_limit_error(source: &str, bytes: usize) {
        let words = segment_lojban_text(source, &CancellationToken::never()).unwrap();
        let limit = jbotci_budget::ByteLimit::new(bytes).unwrap();
        assert_eq!(
            ipa_morphology_text_with_limit(&words, source, limit),
            Err(PhoneticError::OutputLimit { limit }),
            "{source} at {bytes} bytes",
        );
    }

    #[requires(!source.is_empty() && !expected.is_empty())]
    #[ensures(true)]
    fn assert_sound(source: &str, expected: &str, lojban_r: bool) {
        let segments = tokenize_ipa_text(expected).unwrap();
        let expected = segments.segments().iter().map(|&segment| {
            if lojban_r && ipa_segment_symbol(segment) == Some("r") {
                lojban_r_pronunciation_target()
            } else {
                PronunciationTargetId::concrete(segment)
            }
        });
        let actual = lojban_text_to_pronunciation_targets(source, &CancellationToken::never())
            .unwrap_or_else(|error| panic!("{source}: {error}"));
        assert_eq!(actual.targets(), expected.collect::<Vec<_>>(), "{source}");
        let cancellation = CancellationToken::never();
        let combined = lojban_text_to_pronunciation(source, &cancellation).unwrap();
        assert_eq!(combined.targets, actual, "{source}");
        assert_eq!(
            combined.tokenized,
            lojban_text_to_tokenized_ipa(source, &cancellation).unwrap(),
            "{source}",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn last_syllable_stress_pauses_before_a_brivla() {
        for (source, expected) in [
            ("E'u bridi", "ˈe.hu ˈbri.di"),
            ("e'u bridi", "ˈe.hu ˈbri.di"),
            ("nO mi", "ˈno mi"),
            ("e'U.bridi", "e.ˈhu ˈʔbri.di"),
            ("e'U bridi", "e.ˈhu ˈʔbri.di"),
            ("e'ú bridi", "e.ˈhu ˈʔbri.di"),
            ("lo re nO. bliprenu", "lo re ˈno ʔbli.ˈpre.nu"),
            ("lo re nO bliprenu", "lo re ˈno ʔbli.ˈpre.nu"),
            ("nO. spageti", "ˈno ʔspa.ˈge.ti"),
            ("nO spageti", "ˈno ʔspa.ˈge.ti"),
        ] {
            assert_display(source, expected);
            assert_sound(source, expected, true);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cy_pauses_before_other_words_in_each_context() {
        for (source, expected) in [
            ("mi ybu y'y", "mi ʔə bu ʔə.hə"),
            ("mi lo'u y le'u", "mi ˈlo.hu ə ˈle.hu"),
            ("by'y klama", "bə.hə ˈkla.ma"),
            ("by. klama", "bə ˈʔkla.ma"),
            ("by klama", "bə ˈʔkla.ma"),
            ("b,y klama", "bə ˈʔkla.ma"),
            ("by cy. klama", "bə ʃə ˈʔkla.ma"),
            ("by cy klama", "bə ʃə ˈʔkla.ma"),
            ("bycy klama", "bə ʃə ˈʔkla.ma"),
            ("by. cy", "bə ʔʃə"),
            ("by . cy", "bə ʔʃə"),
            ("mi BY. klama", "mi ˈbə ˈʔkla.ma"),
            ("mi BY klama", "mi ˈbə ˈʔkla.ma"),
            ("by. bu", "bə ʔbu"),
            ("by bu", "bə ʔbu"),
            ("lo'u by. klama le'u", "ˈlo.hu bə ˈʔkla.ma ˈle.hu"),
            ("lo'u by klama le'u", "ˈlo.hu bə ˈʔkla.ma ˈle.hu"),
        ] {
            assert_display(source, expected);
            assert_sound(source, expected, true);
        }
        assert_display_limit_error("by klama", 13);
        assert_display_limit_error("b,y klama", 13);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn written_pauses_belong_to_boundaries_between_surviving_words() {
        for (source, expected) in [
            ("mi do. si klama", "mi ˈkla.ma"),
            ("mi zoi gy. hi .gy si klama", "mi ˈkla.ma"),
            ("mi .alis. klama", "mi ˈʔa.lis ˈʔkla.ma"),
            ("mi .ui", "mi ʔwi"),
            (".mei,in.", "ˈmej.in"),
            (".meiin.", "ˈme.jin"),
            ("mi.klama", "mi ˈʔkla.ma"),
            ("mi . klama", "mi ˈʔkla.ma"),
            ("mi .. . klama", "mi ˈʔkla.ma"),
            ("mi ӏ klama", "mi ˈʔkla.ma"),
            ("mi do si . klama", "mi ˈʔkla.ma"),
            ("mi 3.4", "mi ʃi pi vo"),
            ("3.4", "ʃi pi vo"),
            ("lo'ai 3.4 le'ai", "ˈlo.haj ʃi pi vo ˈle.haj"),
            ("zo 3.4", "zo ʃi ʔvo"),
            ("zo y 3.4", "zo ʃi ʔvo"),
            ("zo 3 .4", "zo ʃi ʔvo"),
            ("ma'oi 3.4", "ˈma.hoj ʃi ʔvo"),
            ("mi zei 3.4", "mi zej ʃi ʔvo"),
            ("lo'u 3.4 le'u", "ˈlo.hu ʃi ʔvo ˈle.hu"),
            ("lo'u 3.4", "ˈlo.hu ʃi ʔvo"),
            ("zoi 1.1", "zoj pa ʔpa"),
            ("zoi 1. hello .1.2", "zoj pa ʔhello ʔpa ʔre"),
            ("zo 3.4 si klama", "zo ʃi ˈʔkla.ma"),
            ("zo 3.4.5", "zo ʃi ʔvo pi mu"),
        ] {
            assert_display(source, expected);
            assert_sound(source, expected, true);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn pauses_surround_the_unchanged_bytes_of_foreign_quotes() {
        for (source, expected) in [
            ("zoi gy gy", "zoj gə gə"),
            ("zoi ly.ly", "zoj lə ʔlə"),
            ("zoi gy. ra .gy", "zoj gə ʔra ʔgə"),
            ("zoi gy. ˈra .gy", "zoj gə ʔˈra ʔgə"),
            ("zoi gy. a.b .gy", "zoj gə ʔa.b ʔgə"),
        ] {
            assert_display(source, expected);
            assert_sound(source, expected, false);
        }
        let ids = [16, 73, 32, 39, 74, 55, 17, 83, 55, 39, 74];
        for source in ["zoi gy. ra .gy", "zoi gy. ˈra .gy"] {
            let targets =
                lojban_text_to_pronunciation_targets(source, &CancellationToken::never()).unwrap();
            assert_eq!(
                targets.targets(),
                ids.map(PronunciationTargetId::from_static_index),
                "{source}"
            );
            assert!(
                targets
                    .targets()
                    .iter()
                    .all(|target| target.realization_count() == 1),
                "{source}"
            );
        }
        assert_display_limit_error("zoi gy. ra .gy", 17);
        for (source, expected, unsupported) in [
            (
                "mi zoi gy. Steve .gy klama",
                "mi zoj gə ʔSteve ʔgə ˈʔkla.ma",
                "Steve",
            ),
            ("zoi gy raw_payload gy", "zoj gə ʔraw_payload ʔgə", "_"),
            ("la'oi Steve klama", "ˈla.hoj ʔSteve ˈʔkla.ma", "Steve"),
        ] {
            assert_display(source, expected);
            let cancellation = CancellationToken::never();
            let target_error = lojban_text_to_pronunciation_targets(source, &cancellation)
                .expect_err("unsupported foreign IPA");
            assert!(
                matches!(&target_error, PhoneticError::UnsupportedSegment { near } if near.starts_with(unsupported)),
                "{source}: {target_error}"
            );
            assert_eq!(
                lojban_text_to_pronunciation(source, &cancellation).unwrap_err(),
                target_error,
                "{source}",
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn no_words_error_uses_its_exact_display_boundary() {
        let source = "    ";
        let fits =
            ipa_morphology_text_with_limit(&[], source, jbotci_budget::ByteLimit::new(32).unwrap());
        assert!(matches!(
            fits,
            Err(PhoneticError::NoPronounceableWords { .. })
        ));
        for limit in [8, 31] {
            let result = ipa_morphology_text_with_limit(
                &[],
                source,
                jbotci_budget::ByteLimit::new(limit).unwrap(),
            );
            assert!(matches!(result, Err(PhoneticError::OutputLimit { .. })));
        }
    }
}
