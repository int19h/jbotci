//! Lojban morphology model.

macro_rules! define_string_enum_metadata {
    (
        $(#[$attribute:meta])*
        pub enum $name:ident {
            $($(#[$variant_attribute:meta])* $variant:ident => ($member:literal, $value:literal)),+ $(,)?
        }
    ) => {
        #[bityzba::invariant(true)]
        $(#[$attribute])*
        pub enum $name {
            $($(#[$variant_attribute])* $variant),+
        }

        #[bityzba::contract_trait]
        impl $crate::StringEnumMetadata for $name {
            fn variants() -> &'static [Self] {
                const VALUES: &[$name] = &[$($name::$variant),+];
                VALUES
            }

            fn variant_name(self) -> &'static str {
                match self {
                    $($name::$variant => $member),+
                }
            }

            fn canonical_name(self) -> &'static str {
                match self {
                    $($name::$variant => $value),+
                }
            }
        }
    };
}

pub(crate) use define_string_enum_metadata;

mod cmavo;
mod diacritics;
mod dialect;
mod grammar;
mod lujvo;
mod segment;
pub use lujvo::{SingleWordFailure, SingleWordFailureData};
pub(crate) use segment::rafsi::ordinary_rafsi_form;
#[cfg(test)]
use segment::rafsi::parse_name_rafsi_plans;
pub use segment::rafsi::{
    BondingHyphen, ExtendedRafsiKind, JointBlockReason, JointBlockReasonData, JointContextFailure,
    JointContextFailureData, JointDecision, JointDecisionData, JointEvidence, NameBoundaryProof,
    NameEnding, NameFinalKind, NameHyphenConstraint, NameJoint, NameLink, NameLongShape,
    NameNonFinalKind, NameOrdinaryShape, NamePiecePolicy, OwnedRafsiPlan, RafsiCandidate,
    RafsiContext, RafsiFailure, RafsiFormKind, RafsiOnset, RafsiOrigin, RafsiProof,
    RafsiRecognitionSession, RafsiSelection, RafsiSpellingSession, RafsiStressEvidence, RafsiUse,
    RecognizedRafsi,
};
pub use segment::rafsi::{
    ChoiceRow, JointRefusal, ParsedPart, PlanPartKind, PlanRejection, PlanRejectionData,
    RafsiDomain, RafsiLayout, RafsiPieceParts, RafsiPiecePartsData, RafsiPlan, RafsiProposalError,
    RafsiProposalErrorData, RealizationError, RealizationOutcome, RecognizedRafsiPlan,
    brivla_rafsi_plan_from_word, find_name_rafsi_plan, recognize_rafsi_plan, role_permitted_at,
    visit_rafsi_realizations,
};
pub use segment::{BorrowingShapeFailure, BorrowingShapeRule};
mod surface;
mod syntax_eq;
mod trace;
pub mod tree;

pub use grammar::{WordRegionCache, warm_cache_for_span};
#[cfg(any(test, feature = "cmevla_boundary_counter"))]
#[doc(hidden)]
pub use grammar::{trip_after_the_first_cmevla_boundary_visit, with_cmevla_boundary_budget};
#[cfg(any(test, feature = "morphology_work_test_hook"))]
#[doc(hidden)]
pub use segment::with_recognition_cache_constructions;
#[cfg(any(test, feature = "morphology_work_test_hook"))]
#[doc(hidden)]
pub use segment::{
    LookupConverterWork, NameSearch, RecognitionWorkCount, with_lookup_converter_work,
    with_recognition_work,
};

#[cfg(any(test, feature = "lujvo_search_counter"))]
#[doc(hidden)]
pub use lujvo::{RealizationWork, with_lujvo_search_budget, with_realization_work};

#[cfg(test)]
mod cancellation_tests;

use std::{cell::OnceCell, fmt, num::NonZeroUsize, sync::Arc};

use bityzba::{contract_trait, data, expensive_invariant, invariant, new, requires, try_new};
use jbotci_diagnostics::{
    Diagnostic, DiagnosticLabel, DiagnosticNoteMode, DiagnosticPhase, DiagnosticSeverity,
    DiagnosticSpanError, DiagnosticStyledNote, DiagnosticTextRole, DiagnosticTextSegment,
    TraceOptions, TracePhase, TraceReport,
};
use jbotci_dialect::{DialectDefinition, DialectFeature};
use jbotci_interrupt::CancellationToken;
use jbotci_source::{IndexedSource, ScalarOffset, SourceId, SourceLocationError, SourceSpan};
use serde::{Deserialize, Serialize};
use thiserror::Error;
use unicode_properties::{GeneralCategoryGroup, UnicodeEmoji, UnicodeGeneralCategory};
use vec1::Vec1;

pub use cmavo::{Cmavo, Selmaho};
pub(crate) use diacritics::folded_lojban_diacritics_eq;
pub use diacritics::{fold_lojban_diacritic, fold_lojban_diacritics, strip_lojban_diacritic};
#[cfg(test)]
pub(crate) use diacritics::{
    strip_diacritics, strip_lojban_diacritics, stripped_lojban_diacritics_eq,
};
pub use dialect::{
    CompiledDialectDefinition, CompiledDialectEntry, CompiledDialectEntryData, CompiledDialectWord,
    DialectCompilationError, DialectCompilationErrorData, DialectExpansionFailure,
    DialectExpansionFailureData, DialectExpansionLimit, DialectExpansionLimitData,
    DialectExpansionViolation, DialectExpansionViolationData,
};
pub use lujvo::{
    ConsonantPairClass, GismuShape, LujvoBuildMode, LujvoBuildPart, LujvoCandidate,
    LujvoCandidateData, LujvoCandidateSegment, LujvoCandidateSegmentData, RafsiShape,
    ShortRafsiForm, ShortRafsiFormData, ShortRafsiShape, consonant_pair_class, ends_with_consonant,
    ends_with_vowel, is_consonant, is_vowel, possible_short_rafsi_forms, propose_raw_rafsi,
    score_rafsi_plan, select_better_candidate, single_bare_word,
};
pub use segment::{
    GLIDE_PARTNER_MARK, LookupStep, LookupStepData, MorphologyRecognitionCache, awaits_next_unit,
    transcribe_lookup_run, transcribe_lookup_run_cancellable,
};
pub use surface::{
    LeadingPauseContext, LeadingPauseVowelMode, word_is_cy_cmavo,
    word_needs_leading_pause_in_context,
};
pub use syntax_eq::word_like_syntax_eq;
pub use tree::{
    AtomRef, LujvoPart, NodeRef, ReplacementQuoteRun, ReplacementQuoteRunData,
    ReplacementQuoteWord, ReplacementQuoteWordData, TreeNode, Verbatim, VerbatimData, Word,
    WordData, WordLike, WordLikeData, WordSource,
};

/// Stable string metadata for finite fieldless domain enums.
///
/// Bindings and other projections consume this metadata instead of maintaining
/// an independent variant inventory. Payload enums deliberately do not
/// implement this trait.
#[contract_trait]
pub trait StringEnumMetadata: Copy + 'static {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn variants() -> &'static [Self];

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn variant_name(self) -> &'static str;

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn canonical_name(self) -> &'static str;
}

#[contract_trait]
impl StringEnumMetadata for Cmavo {
    fn variants() -> &'static [Self] {
        Self::ALL
    }

    fn variant_name(self) -> &'static str {
        Cmavo::variant_name(self)
    }

    fn canonical_name(self) -> &'static str {
        self.canonical_text()
    }
}

#[contract_trait]
impl StringEnumMetadata for Selmaho {
    fn variants() -> &'static [Self] {
        Self::ALL
    }

    fn variant_name(self) -> &'static str {
        self.name()
    }

    fn canonical_name(self) -> &'static str {
        self.name()
    }
}

/// Recorded morphology labels and the entry points that emit them.
pub static MORPHOLOGY_TRACE_FILTERS: jbotci_process_table::ProcessTable<
    Vec<jbotci_diagnostics::TraceFilterRegistration>,
> = jbotci_process_table::ProcessTable::new(trace::registry);

/// Latin letters and marks that stand for the Lojban apostrophe.
///
/// `normalize_latin_apostrophe` maps each of these characters to ASCII `'`.
/// U+2018 is absent from this set. It stays a word break.
pub const LATIN_APOSTROPHE_CHARACTERS: &[char] = &[
    '\'', 'h', 'H', '\u{2019}', '\u{02bc}', '\u{a78b}', '\u{a78c}', '\u{02bb}', '\u{02bf}',
    '\u{02b0}', '\u{02d2}',
];

/// Map a Latin Lojban apostrophe spelling to ASCII `'`.
///
/// Any other character stays unchanged.
#[requires(true)]
#[ensures(LATIN_APOSTROPHE_CHARACTERS.contains(&value) == (ret == '\''))]
#[ensures(!LATIN_APOSTROPHE_CHARACTERS.contains(&value) -> ret == value)]
pub fn normalize_latin_apostrophe(value: char) -> char {
    if LATIN_APOSTROPHE_CHARACTERS.contains(&value) {
        '\''
    } else {
        value
    }
}

/// Characters reserved from the permissive ignorable tier even when their
/// Unicode properties classify them as punctuation, symbols, or emoji.
///
/// Period and comma belong to morphology proper. Latin apostrophe spellings
/// are reserved through `LATIN_APOSTROPHE_CHARACTERS`. ASCII digits, dollar,
/// subscript digits/signs, and the pandi brackets are reserved for the
/// substitutive families specified by issue #411. U+2011 NON-BREAKING HYPHEN
/// remains reserved for those families and `zei` compound rendering. ASCII
/// hyphen is deliberately absent: it is already part of the legacy separator
/// set and must retain that behavior in every dialect.
pub const PERMISSIVE_IGNORABLE_RESERVED_CHARACTERS: &[char] = &[
    '.', ',', '$', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '\u{2080}', '\u{2081}',
    '\u{2082}', '\u{2083}', '\u{2084}', '\u{2085}', '\u{2086}', '\u{2087}', '\u{2088}', '\u{2089}',
    '\u{208a}', '\u{208b}', '\u{2e24}', '\u{2e25}', '\u{2011}',
];

/// Reports the Unicode UAX #44 punctuation/symbol or UTS #51 emoji characters
/// admitted by the permissive tier after applying the explicit reservations.
/// Emoji components are included so that joiners, variation selectors, and
/// modifiers do not leave otherwise-ignored emoji sequences malformed.
#[requires(true)]
#[ensures(ret -> !PERMISSIVE_IGNORABLE_RESERVED_CHARACTERS.contains(&value))]
#[ensures(ret -> !LATIN_APOSTROPHE_CHARACTERS.contains(&value))]
pub(crate) fn is_permissive_ignorable_character(value: char) -> bool {
    !LATIN_APOSTROPHE_CHARACTERS.contains(&value)
        && !PERMISSIVE_IGNORABLE_RESERVED_CHARACTERS.contains(&value)
        && (matches!(
            value.general_category_group(),
            GeneralCategoryGroup::Punctuation | GeneralCategoryGroup::Symbol
        ) || value.is_emoji_char_or_emoji_component())
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct MorphologyOptions {
    pub accept_latin: bool,
    pub accept_cyrillic: bool,
    pub accept_zbalermorna: bool,
    #[serde(default)]
    pub compiled_dialect: CompiledDialectDefinition,
    pub cmevla_as_relation_words: bool,
    #[serde(default)]
    pub permissive_lexer: bool,
    pub uppercase_marks_stress: bool,
    pub max_recovery_errors: NonZeroUsize,
    #[serde(default)]
    pub trace: TraceOptions,
    /// Cooperative stop flag. Serde omits it: a saved options value has no
    /// deadline, and the default token is never cancelled.
    #[serde(skip, default)]
    pub cancellation: CancellationToken,
}

impl Default for MorphologyOptions {
    #[requires(true)]
    #[ensures(true)]
    fn default() -> Self {
        MorphologyOptions {
            accept_latin: true,
            accept_cyrillic: true,
            accept_zbalermorna: true,
            compiled_dialect: CompiledDialectDefinition::default(),
            cmevla_as_relation_words: false,
            permissive_lexer: false,
            uppercase_marks_stress: true,
            max_recovery_errors: NonZeroUsize::new(20)
                .expect("the default recovery error cap is non-zero"),
            trace: TraceOptions::disabled(),
            cancellation: CancellationToken::never(),
        }
    }
}

impl MorphologyOptions {
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|options| options.compiled_dialect.entries.len() == definition.cmavo_entries.len()) || ret.is_err())]
    #[ensures(ret.as_ref().is_ok_and(|options| !definition.features.contains(&DialectFeature::Cbm) || options.cmevla_as_relation_words) || ret.is_err())]
    #[ensures(ret.as_ref().is_ok_and(|options| !definition.features.contains(&DialectFeature::CaseInsensitive) || !options.uppercase_marks_stress) || ret.is_err())]
    #[ensures(ret.as_ref().is_ok_and(|options| !definition.features.contains(&DialectFeature::PermissiveLexer) || options.permissive_lexer) || ret.is_err())]
    pub fn try_with_dialect_definition(
        self,
        definition: &DialectDefinition,
    ) -> Result<Self, DialectCompilationError> {
        let cmevla_as_relation_words = self.cmevla_as_relation_words;
        let permissive_lexer = self.permissive_lexer;
        let uppercase_marks_stress = self.uppercase_marks_stress;
        Ok(MorphologyOptions {
            compiled_dialect: CompiledDialectDefinition::compile(definition)?,
            cmevla_as_relation_words: cmevla_as_relation_words
                || definition.features.contains(&DialectFeature::Cbm),
            permissive_lexer: permissive_lexer
                || definition
                    .features
                    .contains(&DialectFeature::PermissiveLexer),
            uppercase_marks_stress: uppercase_marks_stress
                && !definition
                    .features
                    .contains(&DialectFeature::CaseInsensitive),
            ..self
        })
    }

    #[requires(true)]
    #[ensures(definition.features.contains(&DialectFeature::Cbm) -> ret.cmevla_as_relation_words)]
    #[ensures(definition.features.contains(&DialectFeature::CaseInsensitive) -> !ret.uppercase_marks_stress)]
    #[ensures(definition.features.contains(&DialectFeature::PermissiveLexer) -> ret.permissive_lexer)]
    pub fn with_dialect_definition(self, definition: &DialectDefinition) -> Self {
        self.try_with_dialect_definition(definition)
            .expect("dialect definition must compile")
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn with_trace_options(self, trace: TraceOptions) -> Self {
        MorphologyOptions { trace, ..self }
    }

    #[requires(max_recovery_errors > 0)]
    #[ensures(ret.max_recovery_errors.get() == max_recovery_errors)]
    pub fn with_max_recovery_errors(self, max_recovery_errors: usize) -> Self {
        MorphologyOptions {
            max_recovery_errors: NonZeroUsize::new(max_recovery_errors)
                .expect("the recovery error cap precondition excludes zero"),
            ..self
        }
    }

    /// Replace the stop flag. Callers without a deadline pass [`CancellationToken::never`].
    #[requires(true)]
    #[ensures(ret.cancellation == *cancellation)]
    pub fn with_cancellation(self, cancellation: &CancellationToken) -> Self {
        MorphologyOptions {
            cancellation: cancellation.clone(),
            ..self
        }
    }
}

/// The quote that held one failed spelling.
///
/// `None` is an ordinary spelling. `UnfilteredWord` is the word after `zo` or `ma'oi`.
/// `UnfilteredWords` is a word inside `lo'u`. `ForeignWord` is an absent
/// operand of a single-word foreign quote. The scope starts after the marker.
#[invariant(::None => true)]
#[invariant(::UnfilteredWord => true)]
#[invariant(::UnfilteredWords => true)]
#[invariant(::ForeignWord => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LexicalAttemptQuote {
    None,
    UnfilteredWord,
    UnfilteredWords,
    ForeignWord,
}

/// The failed spelling and any words read before it.
///
/// `components` holds the words read before the failure, such as the `zo` marker.
/// A failed spelling has the comma-trimmed candidate span. A missing operand has an empty span.
/// `single_spelling` is false if the reader could not isolate one spelling.
#[invariant(*quote != LexicalAttemptQuote::ForeignWord || span.char_start == span.char_end)]
#[invariant(*quote == LexicalAttemptQuote::None || !components.is_empty())]
#[bityzba::expensive_invariant(words_have_ordered_source_attribution(components)
    && components.last().is_none_or(|word| word.byte_range().is_some_and(|range| range.end <= span.byte_start)))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LexicalAttempt {
    pub components: Vec<WordLike>,
    pub span: SourceSpan,
    pub single_spelling: bool,
    pub quote: LexicalAttemptQuote,
}

/// The words of a display segmentation.
///
/// Display segmentation keeps every word that it reads, also the words that
/// erasure removes. It stops at `fa'o` as morphology does, and
/// `faho_terminator` is then the span of that `fa'o` word. The text after it
/// is not Lojban.
///
/// `noise_words` holds the hesitation words that a quote reader skipped, such
/// as the `y` of `zo y valsi`. The quote does not contain them, and the parse
/// does not have them. A view of the source text still writes them, so each
/// one is here once, in source order. The span of the quote can enclose them,
/// but no part of the quote has their text. A dialect does not change them.
/// Other hesitation words are in `words`.
#[invariant(faho_terminator.as_ref().is_none_or(|terminator| words.last().and_then(WordLike::byte_range).is_none_or(|range| range.end <= terminator.byte_end)), "no word follows the fa'o terminator")]
#[invariant(faho_terminator.as_ref().is_none_or(|terminator| noise_words.last().is_none_or(|word| word.span().byte_end <= terminator.byte_start)), "no skipped hesitation follows the fa'o terminator")]
#[expensive_invariant(words_have_ordered_source_attribution(words))]
#[expensive_invariant(noise_words.iter().all(|word| word.is_hesitation() && word.span().byte_len() > 0), "a skipped word is a hesitation with text")]
#[expensive_invariant(noise_words.windows(2).all(|pair| pair[0].span().byte_end <= pair[1].span().byte_start), "skipped hesitations are in source order")]
#[expensive_invariant({
    let mut attributions: Vec<_> = noise_words.iter().map(|word| (word.span(), None)).collect();
    for word in words {
        word.visit_source_attributions(&mut |span, origin| attributions.push((span, origin)));
    }
    attributions.sort_by_key(|(span, _)| (span.byte_start, span.byte_end));
    let mut order = SourceAttributionOrder::new();
    for (span, origin) in attributions {
        order.observe(span, origin);
    }
    order.conflict().is_none()
}, "no part of a word has the text of a skipped hesitation")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DisplaySegmentation {
    pub words: Vec<WordLike>,
    pub noise_words: Vec<Word>,
    pub faho_terminator: Option<SourceSpan>,
}

#[invariant(trace.as_ref().is_none_or(|trace| trace.phase == TracePhase::Morphology))]
#[expensive_invariant(warnings.iter().all(|warning| warning.char_start < warning.char_end))]
#[derive(Debug, Clone)]
pub struct DisplaySegmentAttempt {
    pub result: Result<DisplaySegmentation, MorphologyError>,
    pub warnings: Vec<MorphologyWarning>,
    pub trace: Option<TraceReport>,
}

#[invariant(warnings.iter().all(|warning| warning.char_start < warning.char_end))]
#[invariant(trace.as_ref().is_none_or(|trace| trace.phase == TracePhase::Morphology))]
#[expensive_invariant(result.as_ref().map_or(true, |words| words_have_ordered_source_attribution(words)))]
#[derive(Debug, Clone)]
pub struct MorphologySegmentAttempt {
    pub result: Result<Vec<WordLike>, MorphologyError>,
    pub warnings: Vec<MorphologyWarning>,
    pub trace: Option<TraceReport>,
}

#[invariant(recovered_morphology_errors_match_regions(&errors, &error_regions))]
#[invariant(warnings.iter().all(|warning| warning.char_start < warning.char_end))]
#[expensive_invariant(words.iter().all(|word| {
    word.source_spans().into_iter().all(|span| {
        error_regions.iter().all(|region| {
            span.char_end <= region.char_start || region.char_end <= span.char_start
        })
    })
}), "recovered morphology words are disjoint from error regions")]
// Every producer of a recovered segmentation must emit words with ordered
// source attribution. This invariant is the contract for those producers.
// Consumers that turn the words into syntax tokens can rely on it. A
// malformed sequence is a contract violation here, not a typed error.
#[expensive_invariant(words_have_ordered_source_attribution(&words))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecoveredMorphologySegmentation {
    pub words: Vec<WordLike>,
    pub errors: Vec<MorphologyError>,
    /// Source regions discarded after reader errors or surviving fault units.
    ///
    /// A reader error covers its failed checkpoint through EOF or the next
    /// recovery boundary. A fault covers its complete constructed unit.
    /// If those regions overlap, recovery partitions their combined coverage
    /// at diagnostic anchors. The regions remain ordered and disjoint.
    pub error_regions: Vec<SourceSpan>,
    pub warnings: Vec<MorphologyWarning>,
    /// Failed spellings kept for an editor.
    ///
    /// The parser reads `words` only. An attempt records the candidate the
    /// reader tried, the marker read before it, and the quote around it.
    /// The words, the errors, and the error regions do not use this field.
    pub lexical_attempts: Vec<LexicalAttempt>,
}

impl RecoveredMorphologySegmentation {
    /// True when this call was stopped and the word list was discarded.
    ///
    /// A cancelled segmentation is not a reader error. Callers match this
    /// before they turn `errors` into diagnostics.
    #[requires(true)]
    #[ensures(ret == self.errors.iter().any(MorphologyError::is_interrupted))]
    pub fn was_interrupted(&self) -> bool {
        self.errors.iter().any(MorphologyError::is_interrupted)
    }
}

/// A morphology result with one selected attempt's trace.
///
/// Strict segmentation splits the input into words. The strict attempt
/// supplies the report if segmentation and dialect application succeed, or
/// if strict segmentation is interrupted. If either step fails for another
/// reason, a fresh segmentation attempt with recovery supplies the report.
/// That attempt also supplies the report if recovery is interrupted.
#[invariant(trace.as_ref().is_none_or(|trace| trace.phase == TracePhase::Morphology))]
#[derive(Debug, Clone)]
pub struct RecoveredMorphologySegmentAttempt {
    pub result: RecoveredMorphologySegmentation,
    pub trace: Option<TraceReport>,
}

#[requires(true)]
#[ensures(ret -> errors.len() == error_regions.len())]
fn recovered_morphology_errors_match_regions(
    errors: &[MorphologyError],
    error_regions: &[SourceSpan],
) -> bool {
    if errors.len() != error_regions.len() {
        return false;
    }
    if !error_regions
        .windows(2)
        .all(|regions| regions[0].char_end <= regions[1].char_start)
    {
        return false;
    }
    if !errors.windows(2).all(|errors| {
        let Some(left) = morphology_error_recovery_start(&errors[0]) else {
            return true;
        };
        let Some(right) = morphology_error_recovery_start(&errors[1]) else {
            return true;
        };
        left <= right
    }) {
        return false;
    }
    errors.iter().zip(error_regions).all(|(error, region)| {
        morphology_error_recovery_start(error)
            .is_none_or(|start| region.char_start <= start && start <= region.char_end)
    })
}

#[requires(true)]
#[ensures(ret.is_none() == matches!(error, MorphologyError::SourceSpan(_) | MorphologyError::Interrupted))]
fn morphology_error_recovery_start(error: &MorphologyError) -> Option<usize> {
    match error {
        MorphologyError::Invalid { char_start, .. } => Some(*char_start),
        MorphologyError::UnterminatedZoiQuote { char_offset, .. } => Some(*char_offset),
        MorphologyError::DialectExpansion(failure) => Some(failure.span.char_start),
        // An interrupt has no source position. Recovery must not resume after it.
        MorphologyError::Interrupted | MorphologyError::SourceSpan(_) => None,
    }
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
    pub enum WordKind {
        #[serde(rename = "cmavo")]
        Cmavo => ("CMAVO", "cmavo"),
        #[serde(rename = "gismu")]
        Gismu => ("GISMU", "gismu"),
        #[serde(rename = "lujvo")]
        Lujvo => ("LUJVO", "lujvo"),
        #[serde(rename = "fu'ivla")]
        Fuhivla => ("FUIVLA", "fu'ivla"),
        #[serde(rename = "cmevla")]
        Cmevla => ("CMEVLA", "cmevla"),
    }
}

#[invariant(result.is_valid() -> warnings.iter().all(|warning| warning.char_start < warning.char_end))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValsiAnalysis {
    pub input: String,
    pub warnings: Vec<MorphologyWarning>,
    pub result: ValsiAnalysisResult,
}

#[invariant(matches!(status, ValsiAnalysisStatus::Valid) == word.is_some())]
#[invariant(word.is_some() == classification.is_some())]
#[invariant(word.as_ref().zip(classification.as_ref()).is_none_or(|(unit, class)| unit.category() == class.category()))]
#[expensive_invariant(word.as_ref().zip(classification.as_ref()).is_none_or(|(unit, class)| unit.classification() == *class))]
#[invariant(matches!(status, ValsiAnalysisStatus::Invalid) == error.as_ref().is_some_and(|error| !error.is_interrupted()))]
#[invariant(matches!(status, ValsiAnalysisStatus::Interrupted) == error.as_ref().is_some_and(|error| error.is_interrupted()))]
#[invariant(matches!(status, ValsiAnalysisStatus::NotSingleWord) == (word.is_none() && classification.is_none() && error.is_none()))]
#[invariant(matches!(status, ValsiAnalysisStatus::NotSingleWord) || words.is_empty())]
#[invariant(matches!(status, ValsiAnalysisStatus::NotSingleWord) -> words.len() != 1)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ValsiAnalysisResult {
    pub status: ValsiAnalysisStatus,
    pub word: Option<ValsiUnit>,
    pub classification: Option<ValsiClassification>,
    pub error: Option<MorphologyError>,
    pub words: Vec<ValsiUnit>,
}

impl ValsiAnalysisResult {
    #[requires(true)]
    #[ensures(ret == matches!(self.status, ValsiAnalysisStatus::Valid))]
    pub fn is_valid(&self) -> bool {
        matches!(self.status, ValsiAnalysisStatus::Valid)
    }
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum ValsiAnalysisStatus {
        Valid => ("VALID", "valid"),
        Invalid => ("INVALID", "invalid"),
        Interrupted => ("INTERRUPTED", "interrupted"),
        NotSingleWord => ("NOT_SINGLE_WORD", "not-single-word"),
    }
}

/// A unit reported by `vlatai` before word operations.
#[invariant(::PlainWord(word) => word.span().byte_len() > 0)]
#[invariant(::Hesitation => span.byte_len() > 0 && span.char_len() > 0)]
#[invariant(::YLetterWord => span.byte_len() > 0 && matches!(word.as_data(), data!(WordLike::LerfuWord { base, bu })
    if base.bare_word().is_some_and(|y| y.span().byte_len() > 0 && y.span().byte_start == span.byte_start
        && y.span().char_start == span.char_start && y.span().source_id == span.source_id
        && y.span().char_end <= bu.span().char_start
        && y.span().byte_end <= bu.span().byte_start)
        && bu.span().byte_len() > 0 && bu.span().source_id == span.source_id
        && bu.span().byte_end == span.byte_end && bu.span().char_end == span.char_end))]
#[expensive_invariant(match self.as_data() {
    data!(ValsiUnit::PlainWord(word)) => !word.is_hesitation(),
    data!(ValsiUnit::Hesitation { phonemes, .. }) => canonical_text_is_all(phonemes.as_str(), 'y'),
    data!(ValsiUnit::YLetterWord { word, .. }) => matches!(word.as_data(), data!(WordLike::LerfuWord { base, .. })
        if base.bare_word().is_some_and(Word::is_hesitation)),
})]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValsiUnit {
    PlainWord(Word),
    Hesitation {
        phonemes: Phonemes,
        span: Arc<SourceSpan>,
    },
    YLetterWord {
        word: WordLike,
        span: Arc<SourceSpan>,
    },
}

impl ValsiUnit {
    #[requires(word.is_hesitation() && word.span().byte_len() > 0)]
    #[ensures(ret.span().byte_start == old(word.span().byte_start) && ret.span().byte_end == old(word.span().byte_end))]
    pub(crate) fn from_hesitation(word: Word) -> Self {
        let data!(Word::Cmavo { phonemes, span }) = word.into_data() else {
            unreachable!("raw hesitation uses the cmavo representation");
        };
        new!(ValsiUnit::Hesitation {
            phonemes,
            span: span.into_span_arc(),
        })
    }

    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self.as_data(), data!(ValsiUnit::PlainWord(_))))]
    pub fn plain_word(&self) -> Option<&Word> {
        match self.as_data() {
            data!(ValsiUnit::PlainWord(word)) => Some(word),
            data!(ValsiUnit::Hesitation { .. }) | data!(ValsiUnit::YLetterWord { .. }) => None,
        }
    }

    #[requires(true)]
    #[ensures(ret.byte_start < ret.byte_end && ret.char_start < ret.char_end)]
    pub fn span(&self) -> &SourceSpan {
        match self.as_data() {
            data!(ValsiUnit::PlainWord(word)) => word.span(),
            data!(ValsiUnit::Hesitation { span, .. }) => span.as_ref(),
            data!(ValsiUnit::YLetterWord { span, .. }) => span.as_ref(),
        }
    }

    /// The class of a unit, before word operations.
    #[requires(true)]
    #[ensures(true)]
    pub fn category(&self) -> ValsiCategory {
        match self.as_data() {
            data!(ValsiUnit::PlainWord(word)) => ValsiCategory::PlainWord(word.kind()),
            data!(ValsiUnit::YLetterWord { .. }) => ValsiCategory::LerfuWord,
            data!(ValsiUnit::Hesitation { .. }) => ValsiCategory::Hesitation,
        }
    }

    #[requires(true)]
    #[ensures(ret.category() == self.category())]
    pub fn classification(&self) -> ValsiClassification {
        match self.as_data() {
            data!(ValsiUnit::PlainWord(word)) => {
                new!(ValsiClassification::PlainWord(plain_word_classification(
                    word
                )))
            }
            data!(ValsiUnit::Hesitation { phonemes, .. }) => {
                new!(ValsiClassification::Hesitation(phonemes.clone()))
            }
            data!(ValsiUnit::YLetterWord { word, .. }) => {
                let data!(WordLike::LerfuWord { base, bu }) = word.as_data() else {
                    unreachable!("a Y letter word carries a lerfu word");
                };
                let y = base.bare_word().expect("a Y letter word has a bare base");
                new!(ValsiClassification::YLetterWord {
                    y: y.phonemes(),
                    bu: bu.phonemes(),
                })
            }
        }
    }
}

#[invariant(::PlainWord(_) => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValsiCategory {
    PlainWord(WordKind),
    LerfuWord,
    Hesitation,
}

impl ValsiCategory {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn name(self) -> &'static str {
        match self {
            Self::PlainWord(kind) => kind.canonical_name(),
            Self::LerfuWord => "lerfu-word",
            Self::Hesitation => "hesitation",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn label(self) -> &'static str {
        match self {
            Self::LerfuWord => "lerfu word",
            _ => self.name(),
        }
    }
}

/// The fields that describe a lexical unit.
#[invariant(::PlainWord(_) => true)]
#[expensive_invariant(::YLetterWord => canonical_text_is_all(y.as_str(), 'y') && canonical_text_eq(bu.as_str(), "bu"))]
#[expensive_invariant(::Hesitation(run) => canonical_text_is_all(run.as_str(), 'y'))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ValsiClassification {
    PlainWord(PlainWordClassification),
    YLetterWord { y: Phonemes, bu: Phonemes },
    Hesitation(Phonemes),
}

impl ValsiClassification {
    #[requires(true)]
    #[ensures(true)]
    pub fn category(&self) -> ValsiCategory {
        match self.as_data() {
            data!(ValsiClassification::PlainWord(word)) => ValsiCategory::PlainWord(word.category),
            data!(ValsiClassification::YLetterWord { .. }) => ValsiCategory::LerfuWord,
            data!(ValsiClassification::Hesitation(_)) => ValsiCategory::Hesitation,
        }
    }

    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self.as_data(), data!(ValsiClassification::PlainWord(_))))]
    pub fn plain_word(&self) -> Option<&PlainWordClassification> {
        match self.as_data() {
            data!(ValsiClassification::PlainWord(word)) => Some(word),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(!matches!(self.as_data(), data!(ValsiClassification::Hesitation(_))) || ret.is_none())]
    pub fn selmaho(&self) -> Option<&'static str> {
        match self.as_data() {
            data!(ValsiClassification::PlainWord(word)) => word.selmaho.map(Selmaho::name),
            data!(ValsiClassification::YLetterWord { .. }) => Some(Selmaho::By.name()),
            data!(ValsiClassification::Hesitation(_)) => None,
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn render_phonemes(&self, options: PhonemeRenderOptions) -> String {
        let mut text = String::new();
        self.write_phonemes(options, &mut text)
            .expect("String accepts phonemes");
        text
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn write_phonemes(
        &self,
        options: PhonemeRenderOptions,
        output: &mut impl fmt::Write,
    ) -> fmt::Result {
        match self.as_data() {
            data!(ValsiClassification::PlainWord(word)) => {
                write_rendered_phonemes(word.phonemes.as_str(), options, output)
            }
            data!(ValsiClassification::YLetterWord { y, bu }) => {
                write_rendered_phonemes(y.as_str(), options, output)?;
                output.write_char(' ')?;
                write_rendered_phonemes(bu.as_str(), options, output)
            }
            data!(ValsiClassification::Hesitation(phonemes)) => {
                write_rendered_phonemes(phonemes.as_str(), options, output)
            }
        }
    }
}

#[invariant(*category == WordKind::Cmavo || selmaho.is_none())]
#[invariant(*category == WordKind::Lujvo || (split.is_none() && parts.is_empty()))]
#[invariant(*category == WordKind::Fuhivla || stage.is_none())]
#[expensive_invariant(stage.as_ref().is_none_or(|form| {
    form.splits.iter().all(|split| {
        split
            .classifier
            .as_str()
            .chars()
            .chain(std::iter::once(split.hyphen.as_char()))
            .chain(split.rest.as_str().chars())
            .eq(phonemes.as_str().chars().filter(|&value| value != ','))
    })
}))]
#[expensive_invariant(
    *category != WordKind::Fuhivla || *stage == segment::fuhivla_stage_3_form(phonemes.as_str())
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PlainWordClassification {
    pub category: WordKind,
    pub phonemes: Phonemes,
    pub selmaho: Option<Selmaho>,
    pub split: Option<String>,
    pub parts: Vec<ValsiLujvoPart>,
    pub stage: Option<ValsiStage3Form>,
}

#[invariant(!text.is_empty())]
#[invariant(matches!(kind, ValsiLujvoPartKind::Hyphen) -> rafsi_kind.is_none())]
#[invariant(matches!(kind, ValsiLujvoPartKind::Rafsi) -> rafsi_kind.is_some())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ValsiLujvoPart {
    pub kind: ValsiLujvoPartKind,
    pub text: String,
    pub rafsi_kind: Option<ValsiLujvoRafsiKind>,
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum ValsiLujvoPartKind {
        Rafsi => ("RAFSI", "rafsi"),
        Hyphen => ("HYPHEN", "hyphen"),
    }
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum ValsiLujvoRafsiKind {
        Cvc => ("CVC", "cvc"),
        Ccv => ("CCV", "ccv"),
        Cvv => ("CVV", "cvv"),
        Long => ("LONG", "long"),
        Gismu => ("GISMU", "gismu"),
        Fuhivla => ("FUIVLA", "fuhivla"),
        FuhivlaRafsi => ("FUIVLARAFSI", "fuhivla-rafsi"),
        Cultural => ("CULTURAL", "cultural"),
        Extended => ("EXTENDED", "extended"),
        Unknown => ("UNKNOWN", "unknown"),
    }
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum ValsiStage3Hyphen {
        R => ("R", "r"),
        N => ("N", "n"),
        L => ("L", "l"),
    }
}

impl ValsiStage3Hyphen {
    #[requires(true)]
    #[ensures(matches!(ret, 'r' | 'n' | 'l'))]
    pub fn as_char(self) -> char {
        match self {
            Self::R => 'r',
            Self::N => 'n',
            Self::L => 'l',
        }
    }

    #[requires(true)]
    #[ensures(matches!(ret, "r" | "n" | "l"))]
    pub fn as_str(self) -> &'static str {
        match self {
            Self::R => "r",
            Self::N => "n",
            Self::L => "l",
        }
    }
}

impl fmt::Display for ValsiStage3Hyphen {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.as_str())
    }
}

#[invariant(!classifier.as_str().contains(',') && !rest.as_str().contains(','), "stage-3 split phonemes must not contain commas")]
#[invariant(segment::is_valid_stage_3_classifier(classifier.as_str()), "stage-3 classifier must have CVC, CCV, CVCC, or CCVC shape with legal pairs")]
#[invariant(rest.as_str().chars().next().is_some_and(is_consonant), "stage-3 rest must start with a consonant")]
#[invariant(segment::expected_stage_3_hyphen(classifier.as_str(), rest.as_str()) == Some(*hyphen), "stage-3 hyphen must match the classifier and rest boundary")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ValsiStage3Split {
    pub classifier: Phonemes,
    pub hyphen: ValsiStage3Hyphen,
    pub rest: Phonemes,
}

impl ValsiStage3Split {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn render(&self, options: PhonemeRenderOptions) -> String {
        let mut text = String::new();
        self.write_rendered(options, &mut text)
            .expect("String accepts stage-3 split");
        text
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn write_rendered(
        &self,
        options: PhonemeRenderOptions,
        output: &mut impl fmt::Write,
    ) -> fmt::Result {
        write_rendered_phonemes(self.classifier.as_str(), options, output)?;
        output.write_char('-')?;
        output.write_str(self.hyphen.as_str())?;
        output.write_char('-')?;
        write_rendered_phonemes(self.rest.as_str(), options, output)
    }
}

#[invariant(splits.len() <= 2, "a stage-3 form has at most two splits")]
#[invariant(
    splits.windows(2).all(|pair| {
        pair[0].classifier.as_str().chars().count() < pair[1].classifier.as_str().chars().count()
    }),
    "stage-3 splits must appear in strictly increasing classifier length order"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ValsiStage3Form {
    #[serde(rename = "stage-3-form")]
    pub splits: Vec1<ValsiStage3Split>,
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum StressMark {
        None => ("NONE", "none"),
        Acute => ("ACUTE", "acute"),
        Caps => ("CAPS", "caps"),
    }
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum GlideMark {
        None => ("NONE", "none"),
        Breve => ("BREVE", "breve"),
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PhonemeRenderOptions {
    pub mark_stress: StressMark,
    pub mark_glides: GlideMark,
}

impl Default for PhonemeRenderOptions {
    #[requires(true)]
    #[ensures(ret.mark_stress == StressMark::Acute)]
    #[ensures(ret.mark_glides == GlideMark::Breve)]
    fn default() -> Self {
        Self {
            mark_stress: StressMark::Acute,
            mark_glides: GlideMark::Breve,
        }
    }
}

#[invariant(text.chars().all(is_valid_phoneme), "phonemes must use canonical Lojban phoneme characters")]
#[invariant(text.chars().any(|value| value != ','), "phoneme text must contain a character other than a comma")]
#[derive(
    Debug,
    jbotci_tree::PrettyDebug,
    Clone,
    PartialEq,
    Eq,
    PartialOrd,
    Ord,
    Hash,
    Serialize,
    Deserialize,
)]
#[serde(transparent)]
pub struct Phonemes {
    text: String,
}

impl Phonemes {
    #[requires(!text.is_empty())]
    #[ensures(true)]
    pub fn from_canonical(text: String) -> Result<Self, String> {
        try_new!(Phonemes { text: text }).map_err(|error| error.to_string())
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|rendered| !rendered.is_empty()) || ret.is_err())]
    pub fn render_canonical(text: &str, options: PhonemeRenderOptions) -> Result<String, String> {
        let mut rendered = String::new();
        Self::render_canonical_to(text, options, &mut rendered)?;
        Ok(rendered)
    }

    /// Write phonemes directly so callers can enforce their own output bound.
    #[requires(true)]
    #[ensures(true)]
    pub fn render_canonical_to(
        text: &str,
        options: PhonemeRenderOptions,
        output: &mut impl std::fmt::Write,
    ) -> Result<(), String> {
        if !text.chars().all(is_valid_phoneme) {
            return Err("phonemes must use canonical Lojban phoneme characters".to_owned());
        }
        if !text.chars().any(|value| value != ',') {
            return Err("phoneme text must contain a character other than a comma".to_owned());
        }
        write_rendered_phonemes(text, options, output)
            .map_err(|_| "phoneme output writer refused the text".to_owned())
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn as_str(&self) -> &str {
        &self.text
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn into_string(self) -> String {
        self.into_data().text
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn render(&self, options: PhonemeRenderOptions) -> String {
        self.text
            .chars()
            .map(|ch| render_phoneme_char(ch, options))
            .collect()
    }
}

#[requires(true)]
#[ensures(true)]
fn write_rendered_phonemes(
    text: &str,
    options: PhonemeRenderOptions,
    output: &mut impl fmt::Write,
) -> fmt::Result {
    for ch in text.chars() {
        output.write_char(render_phoneme_char(ch, options))?;
    }
    Ok(())
}

#[invariant(!phonemes.as_str().is_empty(), "word key phonemes must not be empty")]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct WordKey {
    pub kind: WordKind,
    pub phonemes: Phonemes,
}

#[requires(true)]
#[ensures(true)]
fn render_phoneme_char(ch: char, options: PhonemeRenderOptions) -> char {
    match ch {
        'á' | 'é' | 'í' | 'ó' | 'ú' | 'ý' => render_stressed_vowel(ch, options.mark_stress),
        'ĭ' | 'ŭ' => render_glide(ch, options.mark_glides),
        other => other,
    }
}

#[requires(matches!(ch, 'á' | 'é' | 'í' | 'ó' | 'ú' | 'ý'))]
#[ensures(true)]
fn render_stressed_vowel(ch: char, mark: StressMark) -> char {
    match mark {
        StressMark::Acute => ch,
        StressMark::None => unstressed_vowel(ch),
        StressMark::Caps => unstressed_vowel(ch).to_ascii_uppercase(),
    }
}

#[requires(matches!(ch, 'ĭ' | 'ŭ'))]
#[ensures(true)]
fn render_glide(ch: char, mark: GlideMark) -> char {
    match (ch, mark) {
        ('ĭ', GlideMark::Breve) => 'ĭ',
        ('ŭ', GlideMark::Breve) => 'ŭ',
        ('ĭ', GlideMark::None) => 'i',
        ('ŭ', GlideMark::None) => 'u',
        _ => ch,
    }
}

#[requires(matches!(ch, 'á' | 'é' | 'í' | 'ó' | 'ú' | 'ý'))]
#[ensures(matches!(ret, 'a' | 'e' | 'i' | 'o' | 'u' | 'y'))]
fn unstressed_vowel(ch: char) -> char {
    match ch {
        'á' => 'a',
        'é' => 'e',
        'í' => 'i',
        'ó' => 'o',
        'ú' => 'u',
        'ý' => 'y',
        _ => ch,
    }
}

impl fmt::Display for WordKind {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let text = match self {
            Self::Cmavo => "cmavo",
            Self::Gismu => "gismu",
            Self::Lujvo => "lujvo",
            Self::Fuhivla => "fu'ivla",
            Self::Cmevla => "cmevla",
        };
        f.write_str(text)
    }
}

impl fmt::Display for Word {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}:{}", self.kind(), self.phonemes().as_str())
    }
}

impl Word {
    #[requires(!phonemes.as_str().is_empty())]
    #[ensures(ret.kind() == kind)]
    pub fn from_kind(kind: WordKind, phonemes: Phonemes, span: SourceSpan) -> Self {
        match kind {
            WordKind::Cmavo => new!(Word::Cmavo {
                phonemes: phonemes,
                span: WordSource::original(span),
            }),
            WordKind::Gismu => new!(Word::Gismu {
                phonemes: phonemes,
                span: WordSource::original(span),
            }),
            WordKind::Lujvo => new!(Word::Lujvo {
                parts: Vec1::new(LujvoPart::rafsi(phonemes)),
                span: WordSource::original(span),
            }),
            WordKind::Fuhivla => new!(Word::Fuhivla {
                phonemes: phonemes,
                span: WordSource::original(span),
            }),
            WordKind::Cmevla => new!(Word::Cmevla {
                phonemes: phonemes,
                span: WordSource::original(span),
            }),
        }
    }

    #[requires(!parts.is_empty())]
    #[ensures(ret.kind() == WordKind::Lujvo)]
    pub fn lujvo(parts: Vec1<LujvoPart>, span: SourceSpan) -> Self {
        new!(Word::Lujvo {
            parts: parts,
            span: WordSource::original(span),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn kind(&self) -> WordKind {
        match self.as_data() {
            data!(Word::Cmavo { .. }) => WordKind::Cmavo,
            data!(Word::Gismu { .. }) => WordKind::Gismu,
            data!(Word::Lujvo { .. }) => WordKind::Lujvo,
            data!(Word::Fuhivla { .. }) => WordKind::Fuhivla,
            data!(Word::Cmevla { .. }) => WordKind::Cmevla,
        }
    }

    #[requires(true)]
    #[ensures(!ret.as_str().is_empty())]
    pub fn phonemes(&self) -> Phonemes {
        match self.as_data() {
            data!(Word::Cmavo { phonemes, .. })
            | data!(Word::Gismu { phonemes, .. })
            | data!(Word::Fuhivla { phonemes, .. })
            | data!(Word::Cmevla { phonemes, .. }) => phonemes.clone(),
            data!(Word::Lujvo { parts, .. }) => Phonemes::from_canonical(
                parts
                    .iter()
                    .map(LujvoPart::phonemes)
                    .map(Phonemes::as_str)
                    .collect::<String>(),
            )
            .expect("lujvo parts are valid phoneme text"),
        }
    }

    #[requires(true)]
    #[ensures(ret.kind == self.kind())]
    pub fn key(&self) -> WordKey {
        new!(WordKey {
            kind: self.kind(),
            phonemes: self.phonemes(),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn phonemes_ref(&self) -> Option<&Phonemes> {
        match self.as_data() {
            data!(Word::Cmavo { phonemes, .. })
            | data!(Word::Gismu { phonemes, .. })
            | data!(Word::Fuhivla { phonemes, .. })
            | data!(Word::Cmevla { phonemes, .. }) => Some(phonemes),
            data!(Word::Lujvo { .. }) => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn lujvo_parts(&self) -> Option<&Vec1<LujvoPart>> {
        match self.as_data() {
            data!(Word::Lujvo { parts, .. }) => Some(parts),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(ret.char_start <= ret.char_end)]
    pub fn span(&self) -> &SourceSpan {
        self.source().span()
    }

    /// The source word that a dialect expansion replaced.
    #[requires(true)]
    #[ensures(true)]
    pub fn dialect_origin(&self) -> Option<&SourceSpan> {
        self.source().dialect_origin()
    }

    #[requires(true)]
    #[ensures(ret.span().char_len() > 0)]
    fn source(&self) -> &WordSource {
        match self.as_data() {
            data!(Word::Cmavo { span, .. })
            | data!(Word::Gismu { span, .. })
            | data!(Word::Lujvo { span, .. })
            | data!(Word::Fuhivla { span, .. })
            | data!(Word::Cmevla { span, .. }) => span,
        }
    }

    #[requires(span.span().char_len() > 0)]
    #[ensures(ret.kind() == old(self.kind()))]
    fn with_source(self, span: WordSource) -> Self {
        match self.into_data() {
            data!(Word::Cmavo { phonemes, .. }) => new!(Word::Cmavo { phonemes, span }),
            data!(Word::Gismu { phonemes, .. }) => new!(Word::Gismu { phonemes, span }),
            data!(Word::Lujvo { parts, .. }) => new!(Word::Lujvo { parts, span }),
            data!(Word::Fuhivla { phonemes, .. }) => new!(Word::Fuhivla { phonemes, span }),
            data!(Word::Cmevla { phonemes, .. }) => new!(Word::Cmevla { phonemes, span }),
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn canonical_phonemes(&self) -> String {
        canonicalize_text(self.phonemes().as_str())
    }

    #[requires(true)]
    #[ensures(ret == (self.kind() == WordKind::Cmavo))]
    pub fn is_cmavo_word(&self) -> bool {
        self.kind() == WordKind::Cmavo
    }

    #[requires(true)]
    #[ensures(ret == matches!(self.kind(), WordKind::Gismu | WordKind::Lujvo | WordKind::Fuhivla))]
    pub fn is_brivla(&self) -> bool {
        matches!(
            self.kind(),
            WordKind::Gismu | WordKind::Lujvo | WordKind::Fuhivla
        )
    }

    #[requires(true)]
    #[ensures(ret == (self.kind() == WordKind::Cmevla))]
    pub fn is_cmevla(&self) -> bool {
        self.kind() == WordKind::Cmevla
    }

    #[requires(true)]
    #[ensures(ret.is_some() -> self.kind() == WordKind::Cmavo)]
    pub fn cmavo(&self) -> Option<Cmavo> {
        if self.is_cmavo_word() {
            // Lujvo can never be cmavo; once the kind check passes, the
            // phoneme storage is borrowed directly instead of rebuilding text.
            Cmavo::from_text(
                self.phonemes_ref()
                    .expect("cmavo words have direct phoneme storage")
                    .as_str(),
            )
        } else {
            None
        }
    }

    /// Recognize a raw hesitation run without copying its phonemes.
    #[requires(true)]
    #[ensures(!ret || self.kind() == WordKind::Cmavo)]
    #[bityzba::expensive_ensures(ret == (self.kind() == WordKind::Cmavo && self.phonemes_ref().is_some_and(|phonemes| canonical_text_is_all(phonemes.as_str(), 'y'))))]
    pub(crate) fn is_hesitation(&self) -> bool {
        self.kind() == WordKind::Cmavo
            && self
                .phonemes_ref()
                .is_some_and(|phonemes| canonical_text_is_all(phonemes.as_str(), 'y'))
    }

    #[requires(true)]
    #[ensures(ret == (self.cmavo() == Some(cmavo)))]
    pub fn is_cmavo(&self, cmavo: Cmavo) -> bool {
        self.cmavo() == Some(cmavo)
    }

    #[requires(!cmavo.is_empty())]
    #[ensures(ret == self.cmavo().is_some_and(|actual| cmavo.contains(&actual)))]
    pub fn is_one_of_cmavo(&self, cmavo: &[Cmavo]) -> bool {
        self.cmavo().is_some_and(|actual| cmavo.contains(&actual))
    }

    #[requires(true)]
    #[ensures(ret == self.cmavo().is_some_and(|cmavo| selmaho.contains(cmavo)))]
    pub fn is_selmaho(&self, selmaho: Selmaho) -> bool {
        self.cmavo().is_some_and(|cmavo| selmaho.contains(cmavo))
    }

    #[requires(!selmaho.is_empty())]
    #[ensures(ret == self.cmavo().is_some_and(|cmavo| selmaho.iter().any(|selmaho| selmaho.contains(cmavo))))]
    pub fn is_one_of_selmaho(&self, selmaho: &[Selmaho]) -> bool {
        self.cmavo()
            .is_some_and(|cmavo| selmaho.iter().any(|selmaho| selmaho.contains(cmavo)))
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn selmaho_kind(&self) -> Option<Selmaho> {
        self.cmavo().and_then(Cmavo::primary_selmaho)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn selmaho(&self) -> Option<&'static str> {
        self.selmaho_kind().map(Selmaho::name)
    }
}

impl LujvoPart {
    /// Return whether this part is a fu'ivla rafsi followed by its hyphen.
    ///
    /// A consonant-final stem takes `y` (`ierx-y`). A vowel-final part takes
    /// `'y`: the full fu'ivla (`spageti'y`), or the short form of a fu'ivla
    /// whose final vowel follows an apostrophe (`actce'y` from `actce'o`) or
    /// a glide (`barbekei'y` from `barbekeiu`, read `barbekéĭu`).
    #[requires(true)]
    #[ensures(ret -> matches!(self, Self::Rafsi(_)))]
    pub fn is_fuhivla_rafsi_before(&self, next: Option<&Self>) -> bool {
        let Self::Rafsi(stem) = self else {
            return false;
        };
        let Some(Self::Hyphen(hyphen)) = next else {
            return false;
        };
        let stem = canonicalize_text(stem.as_str());
        match hyphen.as_str() {
            "y" | "y'" => is_fuhivla_rafsi_stem(&stem),
            "'y" | "'y'" => segment::is_fuhivla_rafsi_head_before_apostrophe_y(&stem),
            _ => false,
        }
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|part| matches!(part, LujvoPart::Rafsi(_))) || ret.is_err())]
    pub fn parse_bare_rafsi(text: &str) -> Result<Self, LujvoFragmentError> {
        // A comma marks a syllable. Filter it once, before the rafsi check.
        // The recognizer reads letters only, and the phoneme text keeps no comma.
        let folded: String = fold_lojban_diacritics(text)
            .chars()
            .filter(|value| *value != ',')
            .collect();
        if !segment::is_lujvo_rafsi_fragment(&folded) {
            return Err(LujvoFragmentError::InvalidRafsi);
        }
        let phonemes = Phonemes::from_canonical(segment::canonicalize_word_phonemes(&folded))
            .map_err(|_| LujvoFragmentError::InvalidRafsi)?;
        Ok(Self::rafsi(phonemes))
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|part| matches!(part, LujvoPart::Hyphen(_))) || ret.is_err())]
    pub fn parse_bonding_hyphen(text: &str) -> Result<Self, LujvoFragmentError> {
        // A comma marks a syllable. Filter it once, before the hyphen check.
        // The match reads letters only, and the phoneme text keeps no comma.
        let folded: String = fold_lojban_diacritics(text)
            .chars()
            .filter(|value| *value != ',')
            .collect();
        if !BondingHyphen::from_text(&folded).is_some_and(|hyphen| hyphen != BondingHyphen::None) {
            return Err(LujvoFragmentError::InvalidBondingHyphen);
        }
        let phonemes = Phonemes::from_canonical(segment::canonicalize_word_phonemes(&folded))
            .map_err(|_| LujvoFragmentError::InvalidBondingHyphen)?;
        Ok(Self::hyphen(phonemes))
    }

    #[requires(!phonemes.as_str().is_empty())]
    #[ensures(true)]
    pub fn rafsi(phonemes: Phonemes) -> Self {
        LujvoPart::Rafsi(phonemes)
    }

    #[requires(!phonemes.as_str().is_empty())]
    #[ensures(true)]
    pub fn hyphen(phonemes: Phonemes) -> Self {
        LujvoPart::Hyphen(phonemes)
    }

    #[requires(true)]
    #[ensures(!ret.as_str().is_empty())]
    pub fn phonemes(&self) -> &Phonemes {
        match self {
            LujvoPart::Rafsi(phonemes) | LujvoPart::Hyphen(phonemes) => phonemes,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum LujvoFragmentError {
    #[error("invalid rafsi")]
    InvalidRafsi,
    #[error("invalid bonding hyphen")]
    InvalidBondingHyphen,
}

impl Verbatim {
    #[requires(span.char_len() == text.chars().count())]
    #[ensures(true)]
    pub fn new(span: SourceSpan, text: String) -> Self {
        new!(Verbatim {
            span: Arc::new(span),
            text: text,
        })
    }
}

impl WordLike {
    #[requires(true)]
    #[ensures(true)]
    pub fn bare(word: Word) -> Self {
        new!(WordLike::PlainWord(word))
    }

    #[requires(zo.is_cmavo(Cmavo::Zo))]
    #[ensures(true)]
    pub fn zo_quote(zo: Word, word: Word) -> Self {
        new!(WordLike::QuotedWord {
            zo: Box::new(zo),
            word: Box::new(word),
        })
    }

    #[requires(mahoi.is_cmavo(Cmavo::Mahoi))]
    #[ensures(ret.is_quote_marker_cmavo(Cmavo::Mahoi))]
    pub fn mahoi_quote(mahoi: Word, word: Word) -> Self {
        new!(WordLike::SelmahoQuotedWord {
            mahoi: Box::new(mahoi),
            word: Box::new(word),
        })
    }

    #[requires(zoi.is_selmaho(Selmaho::Zoi))]
    #[requires(canonical_text_eq(
        opening_delimiter.phonemes().as_str(),
        closing_delimiter.phonemes().as_str(),
    ))]
    #[requires(opening_delimiter.span().byte_end <= quoted_text.span.byte_start)]
    #[requires(quoted_text.span.byte_end <= closing_delimiter.span().byte_start)]
    #[ensures(true)]
    pub fn zoi_quote(
        zoi: Word,
        opening_delimiter: Word,
        quoted_text: Verbatim,
        closing_delimiter: Word,
    ) -> Self {
        new!(WordLike::DelimitedNonLojbanQuote {
            zoi: Box::new(zoi),
            opening_delimiter: Box::new(opening_delimiter),
            quoted_text: Box::new(quoted_text),
            closing_delimiter: Box::new(closing_delimiter),
        })
    }

    #[requires(lohu.is_cmavo(Cmavo::Lohu))]
    #[requires(lehu.is_cmavo(Cmavo::Lehu))]
    #[ensures(true)]
    pub fn lohu_quote(lohu: Word, quoted_words: Vec<Word>, lehu: Word) -> Self {
        new!(WordLike::QuotedWords {
            lohu: Box::new(lohu),
            quoted_words: quoted_words,
            lehu: Box::new(lehu),
        })
    }

    #[requires(runs.len() <= 2 && lehai.is_cmavo(Cmavo::Lehai))]
    #[requires(runs.first().is_none_or(|run| {
        run.marker.span().byte_end <= lehai.span().byte_start
            && run.marker.span().char_end <= lehai.span().char_start
    }))]
    #[bityzba::expensive_requires(replacement_quote_spans_in_source_order(&runs, &lehai))]
    #[ensures(ret.quote_marker_cmavo().is_some_and(|marker| marker.is_selmaho(Selmaho::Lohai) || marker == Cmavo::Lehai))]
    pub fn replacement_quote(runs: Vec<ReplacementQuoteRun>, lehai: Word) -> Self {
        new!(WordLike::ReplacementQuote {
            runs,
            lehai: Box::new(lehai)
        })
    }

    #[requires(is_single_word_quote_marker(&marker))]
    #[ensures(true)]
    pub fn single_word_quote(marker: Word, quoted_text: Verbatim) -> Self {
        new!(WordLike::DelimitedWordQuote {
            marker: Box::new(marker),
            quoted_text: Box::new(quoted_text),
        })
    }

    #[requires(bu.is_cmavo(Cmavo::Bu))]
    #[ensures(true)]
    pub fn letter(base: WordLike, bu: Word) -> Self {
        new!(WordLike::LerfuWord {
            base: Box::new(base),
            bu: Box::new(bu),
        })
    }

    #[requires(zei.is_cmavo(Cmavo::Zei))]
    #[ensures(true)]
    pub fn zei_lujvo(left: WordLike, zei: Word, right: Word) -> Self {
        new!(WordLike::ZeiCompound {
            left: Box::new(left),
            zei: Box::new(zei),
            right: Box::new(right),
        })
    }

    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self.as_data(), data!(WordLike::PlainWord(_))))]
    pub fn bare_word(&self) -> Option<&Word> {
        match self.as_data() {
            data!(WordLike::PlainWord(word)) => Some(word),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self.as_data(), data!(WordLike::QuotedWord { .. }) | data!(WordLike::SelmahoQuotedWord { .. }) | data!(WordLike::DelimitedNonLojbanQuote { .. }) | data!(WordLike::QuotedWords { .. }) | data!(WordLike::DelimitedWordQuote { .. }) | data!(WordLike::ReplacementQuote { .. })))]
    pub fn quote_marker_cmavo(&self) -> Option<Cmavo> {
        match self.as_data() {
            data!(WordLike::QuotedWord { zo, .. }) => zo.cmavo(),
            data!(WordLike::SelmahoQuotedWord { mahoi, .. }) => mahoi.cmavo(),
            data!(WordLike::DelimitedNonLojbanQuote { zoi, .. }) => zoi.cmavo(),
            data!(WordLike::QuotedWords { lohu, .. }) => lohu.cmavo(),
            data!(WordLike::ReplacementQuote { runs, lehai }) => runs
                .first()
                .map_or_else(|| lehai.cmavo(), |run| run.marker.cmavo()),
            data!(WordLike::DelimitedWordQuote { marker, .. }) => marker.cmavo(),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(ret == (self.quote_marker_cmavo() == Some(cmavo)))]
    pub fn is_quote_marker_cmavo(&self, cmavo: Cmavo) -> bool {
        self.quote_marker_cmavo() == Some(cmavo)
    }

    #[requires(true)]
    #[ensures(ret.is_some() == self.bare_word().is_some_and(|word| word.cmavo().is_some()))]
    pub fn cmavo(&self) -> Option<Cmavo> {
        self.bare_word().and_then(Word::cmavo)
    }

    #[requires(true)]
    #[ensures(ret == (self.cmavo() == Some(cmavo)))]
    pub fn is_cmavo(&self, cmavo: Cmavo) -> bool {
        self.cmavo() == Some(cmavo)
    }

    #[requires(!cmavo.is_empty())]
    #[ensures(ret == self.cmavo().is_some_and(|actual| cmavo.contains(&actual)))]
    pub fn is_one_of_cmavo(&self, cmavo: &[Cmavo]) -> bool {
        self.cmavo().is_some_and(|actual| cmavo.contains(&actual))
    }

    #[requires(true)]
    #[ensures(ret == self.cmavo().is_some_and(|cmavo| selmaho.contains(cmavo)))]
    pub fn is_selmaho(&self, selmaho: Selmaho) -> bool {
        self.cmavo().is_some_and(|cmavo| selmaho.contains(cmavo))
    }

    #[requires(!selmaho.is_empty())]
    #[ensures(ret == self.cmavo().is_some_and(|cmavo| selmaho.iter().any(|selmaho| selmaho.contains(cmavo))))]
    pub fn is_one_of_selmaho(&self, selmaho: &[Selmaho]) -> bool {
        self.cmavo()
            .is_some_and(|cmavo| selmaho.iter().any(|selmaho| selmaho.contains(cmavo)))
    }

    #[requires(true)]
    #[ensures(ret == matches!(self.as_data(), data!(WordLike::PlainWord(word)) if word.is_brivla()))]
    pub fn is_brivla(&self) -> bool {
        matches!(self.as_data(), data!(WordLike::PlainWord(word)) if word.is_brivla())
    }

    #[requires(true)]
    #[ensures(ret == matches!(self.as_data(), data!(WordLike::PlainWord(word)) if word.is_cmevla()))]
    pub fn is_cmevla(&self) -> bool {
        matches!(self.as_data(), data!(WordLike::PlainWord(word)) if word.is_cmevla())
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|range| range.start <= range.end))]
    pub fn byte_range(&self) -> Option<std::ops::Range<usize>> {
        word_like_byte_range(self)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn source_spans(&self) -> Vec<&SourceSpan> {
        let mut spans = Vec::new();
        self.source_spans_into(&mut spans);
        spans
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn source_spans_into<'a>(&'a self, out: &mut Vec<&'a SourceSpan>) {
        self.visit_source_attributions(&mut |span, _| out.push(span));
    }

    /// Visit attributed spans in source order, with their dialect origins.
    #[requires(true)]
    #[ensures(true)]
    pub fn visit_source_attributions<'a>(
        &'a self,
        visitor: &mut impl FnMut(&'a SourceSpan, Option<&'a SourceSpan>),
    ) {
        match self.as_data() {
            data!(WordLike::PlainWord(word)) => visitor(word.span(), word.dialect_origin()),
            data!(WordLike::QuotedWord { zo, word }) => {
                visitor(zo.span(), zo.dialect_origin());
                visitor(word.span(), word.dialect_origin());
            }
            data!(WordLike::SelmahoQuotedWord { mahoi, word }) => {
                visitor(mahoi.span(), mahoi.dialect_origin());
                visitor(word.span(), word.dialect_origin());
            }
            data!(WordLike::DelimitedNonLojbanQuote {
                zoi,
                opening_delimiter,
                quoted_text,
                closing_delimiter,
            }) => {
                visitor(zoi.span(), zoi.dialect_origin());
                visitor(opening_delimiter.span(), opening_delimiter.dialect_origin());
                visitor(quoted_text.span.as_ref(), None);
                visitor(closing_delimiter.span(), closing_delimiter.dialect_origin());
            }
            data!(WordLike::QuotedWords {
                lohu,
                quoted_words,
                lehu,
            }) => {
                visitor(lohu.span(), lohu.dialect_origin());
                for word in quoted_words {
                    visitor(word.span(), word.dialect_origin());
                }
                visitor(lehu.span(), lehu.dialect_origin());
            }
            data!(WordLike::DelimitedWordQuote {
                marker,
                quoted_text,
            }) => {
                visitor(marker.span(), marker.dialect_origin());
                visitor(quoted_text.span.as_ref(), None);
            }
            data!(WordLike::ReplacementQuote { runs, lehai }) => {
                for run in runs {
                    visitor(run.marker.span(), run.marker.dialect_origin());
                    for word in &run.words {
                        word.word.visit_source_attributions(visitor);
                    }
                }
                visitor(lehai.span(), lehai.dialect_origin());
            }
            data!(WordLike::LerfuWord { base, bu }) => {
                base.visit_source_attributions(visitor);
                visitor(bu.span(), bu.dialect_origin());
            }
            data!(WordLike::ZeiCompound { left, zei, right }) => {
                left.visit_source_attributions(visitor);
                visitor(zei.span(), zei.dialect_origin());
                visitor(right.span(), right.dialect_origin());
            }
        }
    }
}

impl<'de> Deserialize<'de> for WordLike {
    #[requires(true)]
    #[ensures(true)]
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        word_like_from_json(serde_json::Value::deserialize(deserializer)?)
            .map_err(serde::de::Error::custom)
    }
}

impl fmt::Display for WordLike {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.as_data() {
            data!(WordLike::PlainWord(word)) => write!(f, "{word}"),
            data!(WordLike::QuotedWord { zo, word }) => write!(f, "{zo}-<<{word}>>"),
            data!(WordLike::SelmahoQuotedWord { mahoi, word }) => {
                write!(f, "{mahoi}-<<{word}>>")
            }
            data!(WordLike::DelimitedNonLojbanQuote {
                zoi,
                opening_delimiter,
                quoted_text,
                closing_delimiter,
            }) => write!(
                f,
                "{zoi}-{opening_delimiter}-{:?}-{closing_delimiter}",
                quoted_text.text
            ),
            data!(WordLike::QuotedWords {
                lohu,
                quoted_words,
                lehu,
            }) => {
                write!(f, "{lohu}-<<")?;
                for (index, word) in quoted_words.iter().enumerate() {
                    if index > 0 {
                        f.write_str(" ")?;
                    }
                    write!(f, "{word}")?;
                }
                write!(f, ">>-{lehu}")
            }
            data!(WordLike::DelimitedWordQuote {
                marker,
                quoted_text,
            }) => write!(f, "{marker}-{text:?}", text = quoted_text.text),
            data!(WordLike::ReplacementQuote { runs, lehai }) => {
                for run in runs {
                    write!(f, "{}-<<", run.marker)?;
                    for (index, word) in run.words.iter().enumerate() {
                        if index > 0 {
                            f.write_str(" ")?;
                        }
                        write!(f, "{}", word.word)?;
                    }
                    f.write_str(">>-")?;
                }
                write!(f, "{lehai}")
            }
            data!(WordLike::LerfuWord { base, bu }) => write!(f, "{base}-{bu}"),
            data!(WordLike::ZeiCompound { left, zei, right }) => {
                write!(f, "{left}-{zei}-{right}")
            }
        }
    }
}

/// Construction and the type invariant use the same source order.
#[requires(true)]
#[ensures(!ret || runs.first().is_none_or(|run| {
    run.marker.span().byte_end <= lehai.span().byte_start
        && run.marker.span().char_end <= lehai.span().char_start
}))]
pub(crate) fn replacement_quote_spans_in_source_order(
    runs: &[ReplacementQuoteRun],
    lehai: &Word,
) -> bool {
    let mut byte_end = 0;
    let mut char_end = 0;
    for run in runs {
        if byte_end > run.marker.span().byte_start || char_end > run.marker.span().char_start {
            return false;
        }
        byte_end = run.marker.span().byte_end;
        char_end = run.marker.span().char_end;
        for word in &run.words {
            for span in word.word.source_spans() {
                if byte_end > span.byte_start || char_end > span.char_start {
                    return false;
                }
                byte_end = span.byte_end;
                char_end = span.char_end;
            }
        }
    }
    byte_end <= lehai.span().byte_start && char_end <= lehai.span().char_start
}

/// Map every span in a word through a fallible span mapper.
///
/// The mapper is an opaque closure, so no precondition can state that it
/// keeps spans ordered. This function checks the mapped word instead: a
/// mapper that breaks the order, or that makes a part impossible to build,
/// gets a typed `Err`, never a panic. That check is what makes the
/// postcondition below true in every build. The check runs once on the
/// mapped word; the recursion below does not repeat it.
///
/// An error of the mapper returns unchanged, even if its text is empty.
#[requires(true)]
#[ensures(true)]
#[bityzba::expensive_ensures(ret.as_ref().map_or(true, word_like_has_ordered_source_attribution))]
pub fn map_word_like_spans<F>(word_like: WordLike, map_span: &F) -> Result<WordLike, String>
where
    F: Fn(SourceSpan) -> Result<SourceSpan, String>,
{
    let mapped = map_word_like_spans_inner(word_like, map_span)?;
    if !word_like_has_ordered_source_attribution(&mapped) {
        return Err("Source spans in the mapped word are out of order.".to_owned());
    }
    Ok(mapped)
}

/// Map every span in a word without the order check.
///
/// The public [`map_word_like_spans`] runs the check once on the mapped word.
#[requires(true)]
#[ensures(true)]
fn map_word_like_spans_inner<F>(word_like: WordLike, map_span: &F) -> Result<WordLike, String>
where
    F: Fn(SourceSpan) -> Result<SourceSpan, String>,
{
    let mapped = match word_like.into_data() {
        data!(WordLike::PlainWord(word)) => WordLike::bare(map_word_spans(word, map_span)?),
        data!(WordLike::QuotedWord { zo, word }) => WordLike::zo_quote(
            map_word_spans(*zo, map_span)?,
            map_word_spans(*word, map_span)?,
        ),
        data!(WordLike::SelmahoQuotedWord { mahoi, word }) => WordLike::mahoi_quote(
            map_word_spans(*mahoi, map_span)?,
            map_word_spans(*word, map_span)?,
        ),
        data!(WordLike::DelimitedNonLojbanQuote {
            zoi,
            opening_delimiter,
            quoted_text,
            closing_delimiter,
        }) => {
            let zoi = map_word_spans(*zoi, map_span)?;
            let opening_delimiter = map_word_spans(*opening_delimiter, map_span)?;
            let quoted_text = map_verbatim_span(*quoted_text, map_span)?;
            let closing_delimiter = map_word_spans(*closing_delimiter, map_span)?;
            try_new!(WordLike::DelimitedNonLojbanQuote {
                zoi: Box::new(zoi),
                opening_delimiter: Box::new(opening_delimiter),
                quoted_text: Box::new(quoted_text),
                closing_delimiter: Box::new(closing_delimiter),
            })
            .map_err(|_| "Source spans in the zoi quote are out of order.".to_owned())?
        }
        data!(WordLike::QuotedWords {
            lohu,
            quoted_words,
            lehu,
        }) => WordLike::lohu_quote(
            map_word_spans(*lohu, map_span)?,
            quoted_words
                .into_iter()
                .map(|word| map_word_spans(word, map_span))
                .collect::<Result<Vec<_>, _>>()?,
            map_word_spans(*lehu, map_span)?,
        ),
        data!(WordLike::DelimitedWordQuote {
            marker,
            quoted_text,
        }) => WordLike::single_word_quote(
            map_word_spans(*marker, map_span)?,
            map_verbatim_span(*quoted_text, map_span)?,
        ),
        data!(WordLike::ReplacementQuote { runs, lehai }) => {
            let runs = runs
                .into_iter()
                .map(|run| {
                    let run = run.into_data();
                    let marker = map_word_spans(run.marker, map_span)?;
                    let words = run
                        .words
                        .into_iter()
                        .map(|word| {
                            let word = map_word_like_spans_inner(word.into_data().word, map_span)?;
                            Ok(new!(ReplacementQuoteWord { word }))
                        })
                        .collect::<Result<Vec<_>, String>>()?;
                    Ok(new!(ReplacementQuoteRun { marker, words }))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let lehai = map_word_spans(*lehai, map_span)?;
            // A mapper can reorder separate spans. The combined quote must still have ordered spans.
            try_new!(WordLike::ReplacementQuote {
                runs,
                lehai: Box::new(lehai)
            })
            .map_err(|_| "Source spans in the replacement quote are out of order.".to_owned())?
        }
        data!(WordLike::LerfuWord { base, bu }) => WordLike::letter(
            map_word_like_spans_inner(*base, map_span)?,
            map_word_spans(*bu, map_span)?,
        ),
        data!(WordLike::ZeiCompound { left, zei, right }) => WordLike::zei_lujvo(
            map_word_like_spans_inner(*left, map_span)?,
            map_word_spans(*zei, map_span)?,
            map_word_spans(*right, map_span)?,
        ),
    };
    Ok(mapped)
}

/// Map the span of one word through a fallible span mapper.
///
/// A mapper that returns an empty span gets a typed `Err`, never a panic. An
/// error of the mapper returns unchanged, even if its text is empty.
#[requires(true)]
#[ensures(ret.as_ref().map_or(true, |word| word.span().char_len() > 0))]
pub fn map_word_spans<F>(word: Word, map_span: &F) -> Result<Word, String>
where
    F: Fn(SourceSpan) -> Result<SourceSpan, String>,
{
    let span = map_span(word.span().clone())?;
    if span.char_len() == 0 {
        return Err("The mapped word span is empty.".to_owned());
    }
    let source = word.source().clone().with_span(span);
    Ok(word.with_source(source))
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn map_verbatim_span<F>(verbatim: Verbatim, map_span: &F) -> Result<Verbatim, String>
where
    F: Fn(SourceSpan) -> Result<SourceSpan, String>,
{
    let data = verbatim.into_data();
    let span = map_span((*data.span).clone())?;
    try_new!(Verbatim {
        span: Arc::new(span),
        text: data.text,
    })
    .map_err(|_| "The mapped verbatim span does not match the quoted text length.".to_owned())
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum MorphologyErrorKind {
        InvalidCharacter => ("INVALID_CHARACTER", "invalid-character"),
        ExpectedWord => ("EXPECTED_WORD", "expected-word"),
        UnrecognizedWord => ("UNRECOGNIZED_WORD", "unrecognized-word"),
        InvalidApostrophe => ("INVALID_APOSTROPHE", "invalid-apostrophe"),
        GeminatedConsonant => ("GEMINATED_CONSONANT", "geminated-consonant"),
        VoicingMismatch => ("VOICING_MISMATCH", "voicing-mismatch"),
        ForbiddenConsonantPair => ("FORBIDDEN_CONSONANT_PAIR", "forbidden-consonant-pair"),
        ForbiddenConsonantTriple => ("FORBIDDEN_CONSONANT_TRIPLE", "forbidden-consonant-triple"),
        VowelHiatus => ("VOWEL_HIATUS", "vowel-hiatus"),
        YHiatus => ("Y_HIATUS", "y-hiatus"),
        BreveNotGlide => ("BREVE_NOT_GLIDE", "breve-not-glide"),
        DigitApostrophe => ("DIGIT_APOSTROPHE", "digit-apostrophe"),
        DigitVowel => ("DIGIT_VOWEL", "digit-vowel"),
        Slinkuhi => ("SLINKUHI", "slinkuhi"),
        InvalidLujvo => ("INVALID_LUJVO", "invalid-lujvo"),
        IncompleteLujvo => ("INCOMPLETE_LUJVO", "incomplete-lujvo"),
        InvalidQuoteMarker => ("INVALID_QUOTE_MARKER", "invalid-quote-marker"),
        UnopenedQuote => ("UNOPENED_QUOTE", "unopened-quote"),
        InvalidZoiDelimiter => ("INVALID_ZOI_DELIMITER", "invalid-zoi-delimiter"),
    }
}

impl MorphologyErrorKind {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn code(self) -> &'static str {
        match self {
            Self::InvalidCharacter => "morphology.invalid-character",
            Self::ExpectedWord => "morphology.expected-word",
            Self::UnrecognizedWord => "morphology.unrecognized-word",
            Self::InvalidApostrophe => "morphology.invalid-apostrophe",
            Self::GeminatedConsonant => "morphology.geminated-consonant",
            Self::VoicingMismatch => "morphology.voicing-mismatch",
            Self::ForbiddenConsonantPair => "morphology.forbidden-consonant-pair",
            Self::ForbiddenConsonantTriple => "morphology.forbidden-consonant-triple",
            Self::VowelHiatus => "morphology.vowel-hiatus",
            Self::YHiatus => "morphology.y-hiatus",
            Self::BreveNotGlide => "morphology.breve-not-glide",
            Self::DigitApostrophe => "morphology.digit-apostrophe",
            Self::DigitVowel => "morphology.digit-vowel",
            Self::Slinkuhi => "morphology.slinkuhi",
            Self::InvalidLujvo => "morphology.invalid-lujvo",
            Self::IncompleteLujvo => "morphology.incomplete-lujvo",
            Self::InvalidQuoteMarker => "morphology.invalid-quote-marker",
            Self::UnopenedQuote => "morphology.unopened-quote",
            Self::InvalidZoiDelimiter => "morphology.invalid-zoi-delimiter",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn message(self) -> &'static str {
        match self {
            Self::InvalidCharacter => "invalid character in Lojban word",
            Self::ExpectedWord => "expected Lojban word",
            Self::UnrecognizedWord => "word is not a valid Lojban word",
            Self::InvalidApostrophe => "apostrophe is only allowed between vowels",
            Self::GeminatedConsonant => "geminated consonants are not allowed",
            Self::VoicingMismatch => "adjacent consonants must agree in voicing",
            Self::ForbiddenConsonantPair => "forbidden consonant pair",
            Self::ForbiddenConsonantTriple => "forbidden consonant triple",
            Self::VowelHiatus => "vowels in hiatus are not allowed",
            Self::YHiatus => "y cannot be followed by a non-y vowel nucleus",
            Self::BreveNotGlide => "breve-marked vowel is not in a glide position",
            Self::DigitApostrophe => "digit cannot be followed by apostrophe",
            Self::DigitVowel => "digit cannot be followed by a vowel",
            Self::Slinkuhi => "slinku'i form is not a valid word",
            Self::InvalidLujvo => "invalid lujvo decomposition",
            // The visible sentence depends on the missing continuation.
            // `IncompleteLujvo` renders that sentence from its expectation.
            Self::IncompleteLujvo => "incomplete lujvo",
            Self::InvalidQuoteMarker => "quote marker must be a single word",
            Self::UnopenedQuote => "unexpected cmavo",
            Self::InvalidZoiDelimiter => "ZOI delimiter must be a single non-y word",
        }
    }
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum MorphologyWarningKind {
        ExperimentalCgv => ("EXPERIMENTAL_CGV", "experimental-cgv"),
        ExperimentalMz => ("EXPERIMENTAL_MZ", "experimental-mz"),
        BreveNotGlide => ("BREVE_NOT_GLIDE", "breve-not-glide"),
        IgnoredCharacters => ("IGNORED_CHARACTERS", "ignored-characters"),
    }
}

impl MorphologyWarningKind {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn code(self) -> &'static str {
        match self {
            Self::ExperimentalCgv => "morphology.warning.experimental-cgv",
            Self::ExperimentalMz => "morphology.warning.experimental-mz",
            Self::BreveNotGlide => "morphology.warning.breve-not-glide",
            Self::IgnoredCharacters => "morphology.advice.ignored-characters",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn message(self) -> &'static str {
        match self {
            Self::ExperimentalCgv => "experimental morphology: consonant-glide-vowel sequence",
            Self::ExperimentalMz => "experimental morphology: MZ consonant pair",
            Self::BreveNotGlide => "breve-marked vowel is not in a glide position",
            Self::IgnoredCharacters => "non-Lojban characters ignored",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn label(self) -> &'static str {
        match self {
            Self::ExperimentalCgv => {
                "consonant-glide-vowel sequence accepted as experimental morphology"
            }
            Self::ExperimentalMz => "MZ consonant pair accepted as experimental morphology",
            Self::BreveNotGlide => "breve-marked vowel parsed as a vowel",
            Self::IgnoredCharacters => "first ignored character",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn detail_reason(self) -> &'static str {
        match self {
            Self::ExperimentalCgv => {
                "accepted by the experimental consonant-glide-vowel relaxation"
            }
            Self::ExperimentalMz => "accepted by the experimental MZ consonant-pair relaxation",
            Self::BreveNotGlide => {
                "Latin breve marks are optional glide hints and do not determine morphology"
            }
            Self::IgnoredCharacters => "accepted by the permissive lexer as word-boundary noise",
        }
    }
}

#[invariant(self.char_start < self.char_end, "morphology warnings must cover a non-empty span")]
#[invariant(!self.text.is_empty(), "morphology warnings must preserve offending source text")]
#[invariant(matches!(*kind, MorphologyWarningKind::IgnoredCharacters) == ignored_character_count.is_some())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MorphologyWarning {
    pub kind: MorphologyWarningKind,
    pub char_start: usize,
    pub char_end: usize,
    pub text: String,
    pub context: Option<MorphologyContext>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ignored_character_count: Option<NonZeroUsize>,
}

impl MorphologyWarning {
    #[requires(kind != MorphologyWarningKind::IgnoredCharacters)]
    #[requires(char_start < char_end)]
    #[requires(!text.is_empty())]
    #[ensures(ret.kind == kind)]
    #[ensures(ret.char_start == char_start)]
    #[ensures(ret.char_end == char_end)]
    pub fn new(
        kind: MorphologyWarningKind,
        char_start: usize,
        char_end: usize,
        text: String,
        context: Option<MorphologyContext>,
    ) -> Self {
        new!(MorphologyWarning {
            kind: kind,
            char_start: char_start,
            char_end: char_end,
            text: text,
            context: context,
            ignored_character_count: None,
        })
    }

    #[requires(char_start < char_end)]
    #[requires(!text.is_empty())]
    #[requires(ignored_character_count > 0)]
    #[ensures(ret.kind == MorphologyWarningKind::IgnoredCharacters)]
    #[ensures(ret.ignored_character_count.is_some_and(|count| count.get() == ignored_character_count))]
    pub fn ignored_characters(
        char_start: usize,
        char_end: usize,
        text: String,
        ignored_character_count: usize,
    ) -> Self {
        new!(MorphologyWarning {
            kind: MorphologyWarningKind::IgnoredCharacters,
            char_start: char_start,
            char_end: char_end,
            text: text,
            context: None,
            ignored_character_count: Some(
                NonZeroUsize::new(ignored_character_count)
                    .expect("ignored character count precondition excludes zero")
            ),
        })
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|diagnostic| !diagnostic.code.is_empty()) || ret.is_err())]
    pub fn to_indexed_diagnostic(
        &self,
        source_id: Option<SourceId>,
        source: &IndexedSource<'_>,
    ) -> Result<Diagnostic, DiagnosticSpanError> {
        let (severity, message) = match self.kind {
            MorphologyWarningKind::IgnoredCharacters => {
                let count = self
                    .ignored_character_count
                    .expect("the warning invariant gives ignored-character Advice a count");
                let noun = if count.get() == 1 {
                    "character"
                } else {
                    "characters"
                };
                (
                    DiagnosticSeverity::Advice,
                    format!("{} non-Lojban {noun} ignored", count.get()),
                )
            }
            _ => (DiagnosticSeverity::Warning, self.kind.message().to_owned()),
        };
        let diagnostic = morphology_diagnostic(
            source_id,
            source,
            new!(MorphologyDiagnosticDetails {
                severity: severity,
                code: self.kind.code(),
                message: message,
            }),
            self.char_start,
            self.char_end,
            self.kind.label(),
            self.context.as_ref(),
        )?;
        if self.kind == MorphologyWarningKind::IgnoredCharacters {
            return Ok(diagnostic);
        }
        Ok(diagnostic.with_styled_notes(vec![morphology_detail_note(
            self.kind.message(),
            &self.text,
            self.kind.detail_reason(),
        )]))
    }
}

impl fmt::Display for MorphologyErrorKind {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
    #[serde(rename_all = "kebab-case")]
    pub enum MorphologyContextKind {
        Cmavo => ("CMAVO", "cmavo"),
        Gismu => ("GISMU", "gismu"),
        Lujvo => ("LUJVO", "lujvo"),
        Fuhivla => ("FUIVLA", "fuhivla"),
        Cmevla => ("CMEVLA", "cmevla"),
        QuotedWord => ("QUOTED_WORD", "quoted-word"),
        DelimitedNonLojbanQuote => ("DELIMITED_NON_LOJBAN_QUOTE", "delimited-non-lojban-quote"),
        QuotedWords => ("QUOTED_WORDS", "quoted-words"),
        DelimitedWordQuote => ("DELIMITED_WORD_QUOTE", "delimited-word-quote"),
        ReplacementQuote => ("REPLACEMENT_QUOTE", "replacement-quote"),
        Bu => ("BU", "bu"),
        Zei => ("ZEI", "zei"),
    }
}

impl MorphologyContextKind {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn label(self) -> &'static str {
        match self {
            Self::Cmavo => "while parsing cmavo",
            Self::Gismu => "while parsing gismu",
            Self::Lujvo => "while parsing lujvo",
            Self::Fuhivla => "while parsing fu'ivla",
            Self::Cmevla => "while parsing cmevla",
            Self::QuotedWord => "while parsing ZO quote",
            Self::DelimitedNonLojbanQuote => "while parsing ZOI quote",
            Self::QuotedWords => "while parsing LOhU quote",
            Self::DelimitedWordQuote => "while parsing single-word quote",
            Self::ReplacementQuote => "while parsing replacement quote",
            Self::Bu => "while applying BU",
            Self::Zei => "while applying ZEI",
        }
    }
}

#[invariant(self.char_start < self.char_end, "morphology context labels must cover a non-empty span")]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct MorphologyContext {
    pub kind: MorphologyContextKind,
    pub char_start: usize,
    pub char_end: usize,
}

impl MorphologyContext {
    #[requires(char_start < char_end)]
    #[ensures(ret.char_start == char_start)]
    #[ensures(ret.char_end == char_end)]
    pub fn new(kind: MorphologyContextKind, char_start: usize, char_end: usize) -> Self {
        new!(MorphologyContext {
            kind: kind,
            char_start: char_start,
            char_end: char_end,
        })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn label(&self) -> &'static str {
        self.kind.label()
    }
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum LujvoParseExpectation {
        InitialOrStandaloneFinalRafsi => ("INITIAL_OR_STANDALONE_FINAL_RAFSI", "initial-or-standalone-final-rafsi"),
        FinalOrInitialRafsi => ("FINAL_OR_INITIAL_RAFSI", "final-or-initial-rafsi"),
        ShortFinalRafsi => ("SHORT_FINAL_RAFSI", "short-final-rafsi"),
    }
}

impl LujvoParseExpectation {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn description(self) -> &'static str {
        match self {
            Self::InitialOrStandaloneFinalRafsi => "an initial rafsi or a standalone final rafsi",
            Self::FinalOrInitialRafsi => "a final rafsi or another initial rafsi",
            Self::ShortFinalRafsi => "a short final rafsi after the `y`",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub(crate) fn incomplete_headline(self) -> &'static str {
        match self {
            Self::ShortFinalRafsi => {
                "incomplete lujvo: a short final rafsi is needed after the `y`"
            }
            Self::FinalOrInitialRafsi | Self::InitialOrStandaloneFinalRafsi => {
                "incomplete lujvo: a final rafsi or another initial rafsi is needed after the `y`"
            }
        }
    }

    #[requires(rafsi_start <= prefix.chars().count())]
    #[ensures(!ret.is_empty())]
    fn incomplete_headline_for(self, prefix: &str, rafsi_start: usize, ends_on_y: bool) -> String {
        // `ends_on_y` comes from the matched rafsi production.
        // A y-ending production keeps the fixed sentence.
        // A y-less production names that rafsi.
        if ends_on_y {
            return self.incomplete_headline().to_owned();
        }
        let anchor = lujvo_continuation_anchor(prefix, rafsi_start, false);
        match self {
            Self::ShortFinalRafsi => {
                format!("incomplete lujvo: a short final rafsi is needed after {anchor}")
            }
            Self::FinalOrInitialRafsi | Self::InitialOrStandaloneFinalRafsi => {
                format!(
                    "incomplete lujvo: a final rafsi or another initial rafsi is needed after {anchor}"
                )
            }
        }
    }
}

#[requires(rafsi_start <= prefix.chars().count())]
#[ensures(!ret.is_empty())]
fn lujvo_continuation_anchor(prefix: &str, rafsi_start: usize, ends_on_y: bool) -> String {
    // The flag is the production. The letters of the span are not a test.
    if ends_on_y {
        return "the `y`".to_owned();
    }
    let span = lujvo_rafsi_span(prefix, rafsi_start);
    format!("`{span}`")
}

#[requires(rafsi_start <= prefix.chars().count())]
#[ensures(ret.chars().count() == prefix.chars().count() - rafsi_start)]
fn lujvo_rafsi_span(prefix: &str, rafsi_start: usize) -> String {
    prefix.chars().skip(rafsi_start).collect()
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ExpectedWordDetailKind {
        PlainWord => ("PLAIN_WORD", "plain-word"),
        QuoteTarget => ("QUOTE_TARGET", "quote-target"),
        ReplacementClose => ("REPLACEMENT_CLOSE", "replacement-close"),
        BuOperand => ("BU_OPERAND", "bu-operand"),
        ZeiOperand => ("ZEI_OPERAND", "zei-operand"),
        ZoiDelimiter => ("ZOI_DELIMITER", "zoi-delimiter"),
    }
}

impl ExpectedWordDetailKind {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn description(self) -> &'static str {
        match self {
            Self::PlainWord => "the parser reached a point where a Lojban word is required",
            Self::QuoteTarget => "ZO requires one following non-y word to quote",
            Self::ReplacementClose => "LOhAI requires a closing LEhAI",
            Self::BuOperand => "BU must attach to a preceding word",
            Self::ZeiOperand => "ZEI must have a word on both sides",
            Self::ZoiDelimiter => "ZOI requires an opening delimiter word after the quote marker",
        }
    }
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum ZoiDelimiterDetailKind {
        Missing => ("MISSING", "missing"),
        YWord => ("Y_WORD", "y-word"),
        NotSingleWord => ("NOT_SINGLE_WORD", "not-single-word"),
    }
}

impl ZoiDelimiterDetailKind {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn description(self) -> &'static str {
        match self {
            Self::Missing => "ZOI requires an opening delimiter word after the quote marker",
            Self::YWord => "y is grammar noise, so it cannot delimit a ZOI quote",
            Self::NotSingleWord => "a ZOI delimiter must be exactly one bare word",
        }
    }
}

define_string_enum_metadata! {
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub enum PhonotacticDetailKind {
        InvalidCharacter => ("INVALID_CHARACTER", "invalid-character"),
        InvalidApostrophe => ("INVALID_APOSTROPHE", "invalid-apostrophe"),
        GeminatedConsonant => ("GEMINATED_CONSONANT", "geminated-consonant"),
        VoicingMismatch => ("VOICING_MISMATCH", "voicing-mismatch"),
        ForbiddenConsonantPair => ("FORBIDDEN_CONSONANT_PAIR", "forbidden-consonant-pair"),
        ForbiddenConsonantTriple => ("FORBIDDEN_CONSONANT_TRIPLE", "forbidden-consonant-triple"),
        VowelHiatus => ("VOWEL_HIATUS", "vowel-hiatus"),
        YHiatus => ("Y_HIATUS", "y-hiatus"),
        BreveNotGlide => ("BREVE_NOT_GLIDE", "breve-not-glide"),
        DigitApostrophe => ("DIGIT_APOSTROPHE", "digit-apostrophe"),
        DigitVowel => ("DIGIT_VOWEL", "digit-vowel"),
    }
}

impl PhonotacticDetailKind {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn description(self) -> &'static str {
        match self {
            Self::InvalidCharacter => "this character is not part of Lojban morphology",
            Self::InvalidApostrophe => "apostrophe can only separate two vowel nuclei",
            Self::GeminatedConsonant => "the same consonant appears twice in a row",
            Self::VoicingMismatch => "this consonant pair mixes voiced and unvoiced consonants",
            Self::ForbiddenConsonantPair => "this consonant pair is not a permissible Lojban pair",
            Self::ForbiddenConsonantTriple => {
                "this consonant triple does not contain a permissible adjacent pair"
            }
            Self::VowelHiatus => "these adjacent vowel nuclei need a separating apostrophe",
            Self::YHiatus => "y cannot be immediately followed by another vowel nucleus",
            Self::BreveNotGlide => "a breve-marked vowel must be part of a glide",
            Self::DigitApostrophe => "digit lerfu cannot be followed directly by apostrophe",
            Self::DigitVowel => "digit lerfu cannot be followed directly by a vowel nucleus",
        }
    }
}

#[invariant(::InvalidLujvo => parsed_prefix.as_ref().is_none_or(|prefix| !prefix.is_empty() && *rafsi_start <= prefix.chars().count() && (*expected != LujvoParseExpectation::ShortFinalRafsi || *rafsi_start < prefix.chars().count())))]
#[invariant(::IncompleteLujvo => !parsed_prefix.is_empty() && *rafsi_start < parsed_prefix.chars().count() && matches!(*expected, LujvoParseExpectation::ShortFinalRafsi | LujvoParseExpectation::FinalOrInitialRafsi))]
#[invariant(::ExpectedWord => matches!(expected,
    ExpectedWordDetailKind::PlainWord
        | ExpectedWordDetailKind::ReplacementClose
        | ExpectedWordDetailKind::QuoteTarget
        | ExpectedWordDetailKind::BuOperand
        | ExpectedWordDetailKind::ZeiOperand
        | ExpectedWordDetailKind::ZoiDelimiter))]
#[invariant(::InvalidZoiDelimiter => matches!(reason,
    ZoiDelimiterDetailKind::Missing
        | ZoiDelimiterDetailKind::YWord
        | ZoiDelimiterDetailKind::NotSingleWord))]
#[invariant(::Phonotactic => matches!(reason,
    PhonotacticDetailKind::InvalidCharacter
        | PhonotacticDetailKind::InvalidApostrophe
        | PhonotacticDetailKind::GeminatedConsonant
        | PhonotacticDetailKind::VoicingMismatch
        | PhonotacticDetailKind::ForbiddenConsonantPair
        | PhonotacticDetailKind::ForbiddenConsonantTriple
        | PhonotacticDetailKind::VowelHiatus
        | PhonotacticDetailKind::YHiatus
        | PhonotacticDetailKind::BreveNotGlide
        | PhonotacticDetailKind::DigitApostrophe
        | PhonotacticDetailKind::DigitVowel))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum MorphologyErrorDetail {
    InvalidLujvo {
        parsed_prefix: Option<String>,
        /// Char index of the recognized trailing rafsi in `parsed_prefix`.
        /// The span is the suffix of the prefix that starts at this index.
        rafsi_start: usize,
        expected: LujvoParseExpectation,
        /// True when the matched rafsi production ends on y.
        ends_on_y: bool,
    },
    IncompleteLujvo {
        parsed_prefix: String,
        /// Char index of the recognized trailing rafsi in `parsed_prefix`.
        /// The span is the suffix of the prefix that starts at this index.
        rafsi_start: usize,
        expected: LujvoParseExpectation,
        /// True when the matched rafsi production ends on y.
        ends_on_y: bool,
    },
    FuhivlaContainsY,
    Slinkuhi,
    ExpectedWord {
        expected: ExpectedWordDetailKind,
    },
    InvalidZoiDelimiter {
        reason: ZoiDelimiterDetailKind,
    },
    Phonotactic {
        reason: PhonotacticDetailKind,
    },
}

impl MorphologyErrorDetail {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn construct(&self) -> &'static str {
        match self.as_data() {
            data!(MorphologyErrorDetail::InvalidLujvo { .. }) => "invalid lujvo",
            data!(MorphologyErrorDetail::IncompleteLujvo { .. }) => "incomplete lujvo",
            data!(MorphologyErrorDetail::FuhivlaContainsY) => "fu'ivla",
            data!(MorphologyErrorDetail::Slinkuhi) => "slinku'i",
            data!(MorphologyErrorDetail::ExpectedWord { .. }) => "expected word",
            data!(MorphologyErrorDetail::InvalidZoiDelimiter { .. }) => "ZOI delimiter",
            data!(MorphologyErrorDetail::Phonotactic { .. }) => "phonotactics",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn reason(&self) -> String {
        match self.as_data() {
            data!(MorphologyErrorDetail::InvalidLujvo {
                parsed_prefix,
                rafsi_start,
                expected,
                ends_on_y,
            }) => {
                if matches!(expected, LujvoParseExpectation::ShortFinalRafsi)
                    && let Some(prefix) = parsed_prefix.as_ref()
                {
                    let anchor = lujvo_continuation_anchor(prefix, *rafsi_start, *ends_on_y);
                    format!(
                        "after parsing `{prefix}`, the lujvo parser expected a short final rafsi after {anchor}"
                    )
                } else {
                    parsed_prefix.as_ref().map_or_else(
                        || {
                            format!(
                                "the lujvo parser expected {} at the start",
                                expected.description()
                            )
                        },
                        |prefix| {
                            format!(
                                "after parsing `{prefix}`, the lujvo parser expected {} at the next source position",
                                expected.description()
                            )
                        },
                    )
                }
            }
            data!(MorphologyErrorDetail::IncompleteLujvo {
                parsed_prefix,
                rafsi_start,
                expected,
                ends_on_y,
            }) => {
                let anchor = lujvo_continuation_anchor(parsed_prefix, *rafsi_start, *ends_on_y);
                match expected {
                    LujvoParseExpectation::ShortFinalRafsi => format!(
                        "as a Lojban compound, `{parsed_prefix}` needs a short final rafsi after {anchor}"
                    ),
                    LujvoParseExpectation::FinalOrInitialRafsi
                    | LujvoParseExpectation::InitialOrStandaloneFinalRafsi => format!(
                        "as a Lojban compound, `{parsed_prefix}` needs a final rafsi or another initial rafsi after {anchor}"
                    ),
                }
            }
            data!(MorphologyErrorDetail::FuhivlaContainsY) => {
                "fu'ivla syllables cannot use y as a vowel nucleus".to_owned()
            }
            data!(MorphologyErrorDetail::Slinkuhi) => {
                "adding a leading consonant before a lujvo-shaped form would break word resolution"
                    .to_owned()
            }
            data!(MorphologyErrorDetail::ExpectedWord { expected }) => {
                expected.description().to_owned()
            }
            data!(MorphologyErrorDetail::InvalidZoiDelimiter { reason }) => {
                reason.description().to_owned()
            }
            data!(MorphologyErrorDetail::Phonotactic { reason }) => reason.description().to_owned(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn is_incomplete_lujvo(&self) -> bool {
        matches!(
            self.as_data(),
            data!(MorphologyErrorDetail::IncompleteLujvo { .. })
        )
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn incomplete_headline(&self) -> Option<String> {
        match self.as_data() {
            data!(MorphologyErrorDetail::IncompleteLujvo {
                parsed_prefix,
                rafsi_start,
                expected,
                ends_on_y,
            }) => Some(expected.incomplete_headline_for(parsed_prefix, *rafsi_start, *ends_on_y)),
            _ => None,
        }
    }
}

#[invariant(::Invalid => true)]
#[invariant(::Interrupted => true)]
#[invariant(::UnterminatedZoiQuote => true)]
#[invariant(::SourceSpan(_) => true)]
#[invariant(::DialectExpansion(_) => true)]
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum MorphologyError {
    #[error(transparent)]
    DialectExpansion(#[from] DialectExpansionFailure),
    #[error("{kind} at character {char_start}: `{text}`")]
    Invalid {
        kind: MorphologyErrorKind,
        char_start: usize,
        char_end: usize,
        text: String,
        context: Option<MorphologyContext>,
        detail: Option<MorphologyErrorDetail>,
    },
    /// The cancellation flag was set. This is not an invalid word.
    #[error("computation interrupted")]
    Interrupted,
    #[error("unterminated ZOI quote, expected closing delimiter `{delimiter}`")]
    UnterminatedZoiQuote {
        char_offset: usize,
        delimiter: String,
        context: Option<MorphologyContext>,
    },
    #[error("invalid source span: {0}")]
    SourceSpan(#[from] SourceLocationError),
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn invalid_word_diagnostic_message(
    kind: MorphologyErrorKind,
    detail: Option<&MorphologyErrorDetail>,
) -> String {
    detail
        .and_then(MorphologyErrorDetail::incomplete_headline)
        .unwrap_or_else(|| kind.message().to_owned())
}

impl MorphologyError {
    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Interrupted))]
    pub fn is_interrupted(&self) -> bool {
        matches!(self, Self::Interrupted)
    }

    /// The sentence shown for this error.
    /// An incomplete lujvo uses the continuation stored on its detail.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn diagnostic_message(&self) -> String {
        match self {
            Self::Invalid { kind, detail, .. } => {
                invalid_word_diagnostic_message(*kind, detail.as_ref())
            }
            Self::UnterminatedZoiQuote { .. } => "unterminated ZOI quote".to_owned(),
            Self::DialectExpansion(failure) => failure.to_string(),
            Self::SourceSpan(error) => error.to_string(),
            Self::Interrupted => "computation interrupted".to_owned(),
        }
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|diagnostic| !diagnostic.code.is_empty()) || ret.is_err())]
    pub fn to_diagnostic(
        &self,
        source_id: Option<SourceId>,
        source: &str,
    ) -> Result<Diagnostic, DiagnosticSpanError> {
        self.to_indexed_diagnostic(source_id, &IndexedSource::borrowed(source))
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|diagnostic| !diagnostic.code.is_empty()) || ret.is_err())]
    pub fn to_indexed_diagnostic(
        &self,
        source_id: Option<SourceId>,
        source: &IndexedSource<'_>,
    ) -> Result<Diagnostic, DiagnosticSpanError> {
        match self {
            Self::Invalid {
                kind,
                char_start,
                char_end,
                text,
                context,
                detail,
            } => {
                let message = invalid_word_diagnostic_message(*kind, detail.as_ref());
                let diagnostic = morphology_diagnostic(
                    source_id.clone(),
                    source,
                    new!(MorphologyDiagnosticDetails {
                        severity: DiagnosticSeverity::Error,
                        code: kind.code(),
                        message: message.to_owned(),
                    }),
                    *char_start,
                    *char_end,
                    &message,
                    context.as_ref(),
                )?;
                Ok(diagnostic_with_optional_detail(
                    diagnostic,
                    text,
                    detail.as_ref(),
                ))
            }
            Self::UnterminatedZoiQuote {
                char_offset,
                delimiter,
                context,
            } => {
                let source_end = source.scalar_count();
                Ok(morphology_diagnostic(
                    source_id.clone(),
                    source,
                    new!(MorphologyDiagnosticDetails {
                        severity: DiagnosticSeverity::Error,
                        code: "morphology.unterminated-zoi-quote",
                        message: "unterminated ZOI quote".to_owned(),
                    }),
                    *char_offset,
                    source_end,
                    &format!("expected closing delimiter `{delimiter}`"),
                    context.as_ref(),
                )?
                .with_styled_notes(vec![morphology_detail_note(
                    "unterminated ZOI quote",
                    delimiter,
                    "expected closing delimiter",
                )]))
            }
            Self::DialectExpansion(failure) => morphology_diagnostic(
                source_id,
                source,
                new!(MorphologyDiagnosticDetails {
                    severity: DiagnosticSeverity::Error,
                    code: "morphology.dialect-expansion-limit",
                    message: failure.to_string(),
                }),
                failure.span.char_start,
                failure.span.char_end,
                "source word exceeds the dialect expansion limit",
                None,
            ),
            Self::SourceSpan(error) => {
                let span = source.span_from_scalars(source_id, ScalarOffset(0), ScalarOffset(0))?;
                Ok(Diagnostic::new(
                    DiagnosticSeverity::Error,
                    DiagnosticPhase::Morphology,
                    "morphology.source-span".to_owned(),
                    "invalid source span".to_owned(),
                    vec![DiagnosticLabel::new(span, error.to_string(), true)],
                    Vec::new(),
                    None,
                ))
            }
            // Last resort if a caller forgot to match `is_interrupted` first.
            // The code is not an invalid-word code.
            Self::Interrupted => {
                let span = source.span_from_scalars(source_id, ScalarOffset(0), ScalarOffset(0))?;
                Ok(Diagnostic::new(
                    DiagnosticSeverity::Error,
                    DiagnosticPhase::Morphology,
                    "morphology.interrupted".to_owned(),
                    "computation interrupted".to_owned(),
                    vec![DiagnosticLabel::new(
                        span,
                        "computation interrupted".to_owned(),
                        true,
                    )],
                    Vec::new(),
                    None,
                ))
            }
        }
    }
}

#[requires(true)]
#[ensures(!ret.code.is_empty())]
fn diagnostic_with_optional_detail(
    diagnostic: Diagnostic,
    text: &str,
    detail: Option<&MorphologyErrorDetail>,
) -> Diagnostic {
    let Some(detail) = detail else {
        return diagnostic;
    };
    let reason = detail.reason();
    diagnostic.with_styled_notes(vec![morphology_detail_note(
        detail.construct(),
        text,
        &reason,
    )])
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn phonotactic_error_detail(kind: MorphologyErrorKind) -> Option<MorphologyErrorDetail> {
    let reason = match kind {
        MorphologyErrorKind::InvalidCharacter => PhonotacticDetailKind::InvalidCharacter,
        MorphologyErrorKind::InvalidApostrophe => PhonotacticDetailKind::InvalidApostrophe,
        MorphologyErrorKind::GeminatedConsonant => PhonotacticDetailKind::GeminatedConsonant,
        MorphologyErrorKind::VoicingMismatch => PhonotacticDetailKind::VoicingMismatch,
        MorphologyErrorKind::ForbiddenConsonantPair => {
            PhonotacticDetailKind::ForbiddenConsonantPair
        }
        MorphologyErrorKind::ForbiddenConsonantTriple => {
            PhonotacticDetailKind::ForbiddenConsonantTriple
        }
        MorphologyErrorKind::VowelHiatus => PhonotacticDetailKind::VowelHiatus,
        MorphologyErrorKind::YHiatus => PhonotacticDetailKind::YHiatus,
        MorphologyErrorKind::BreveNotGlide => PhonotacticDetailKind::BreveNotGlide,
        MorphologyErrorKind::DigitApostrophe => PhonotacticDetailKind::DigitApostrophe,
        MorphologyErrorKind::DigitVowel => PhonotacticDetailKind::DigitVowel,
        _ => return None,
    };
    Some(new!(MorphologyErrorDetail::Phonotactic { reason }))
}

#[requires(!message.is_empty())]
#[requires(!reason.is_empty())]
#[ensures(!ret.segments.is_empty())]
fn morphology_detail_note(message: &str, text: &str, reason: &str) -> DiagnosticStyledNote {
    let display_text = if text.is_empty() { "input" } else { text };
    DiagnosticStyledNote::new(
        DiagnosticNoteMode::Detailed,
        vec![
            DiagnosticTextSegment::new(DiagnosticTextRole::Keyword, "morphology detail".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ": ".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Construct, message.to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, " (".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::SpecificWord, display_text.to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ")\n".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Keyword, "reason".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Punctuation, ": ".to_owned()),
            DiagnosticTextSegment::new(DiagnosticTextRole::Plain, reason.to_owned()),
        ],
    )
}

#[invariant(!self.code.is_empty())]
#[invariant(!self.message.is_empty())]
struct MorphologyDiagnosticDetails {
    severity: DiagnosticSeverity,
    code: &'static str,
    message: String,
}

#[requires(!label.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|diagnostic| !diagnostic.code.is_empty()) || ret.is_err())]
fn morphology_diagnostic(
    source_id: Option<SourceId>,
    source: &IndexedSource<'_>,
    details: MorphologyDiagnosticDetails,
    char_start: usize,
    char_end: usize,
    label: &str,
    context: Option<&MorphologyContext>,
) -> Result<Diagnostic, DiagnosticSpanError> {
    let details = details.into_data();
    let span = source.span_from_scalars(
        source_id.clone(),
        ScalarOffset(char_start),
        ScalarOffset(char_end),
    )?;
    let mut labels = vec![DiagnosticLabel::new(span, label.to_owned(), true)];
    if let Some(context) = context {
        let context_span = source.span_from_scalars(
            source_id,
            ScalarOffset(context.char_start),
            ScalarOffset(context.char_end),
        )?;
        labels.push(DiagnosticLabel::new(
            context_span,
            context.label().to_owned(),
            false,
        ));
    }
    Ok(Diagnostic::new(
        details.severity,
        DiagnosticPhase::Morphology,
        details.code.to_owned(),
        details.message,
        labels,
        Vec::new(),
        None,
    ))
}

/// Read one word shape for dictionary lookup or import.
/// This reader accepts a bare Y run as its raw cmavo shape. It leaves Y and
/// BU as separate shapes, so the Y letter word returns `Ok(None)`.
#[requires(true)]
#[ensures(ret.as_ref().is_ok() || ret.as_ref().err().is_some_and(MorphologyError::is_interrupted))]
pub fn lex_single_word_shape(
    input: &str,
    options: &MorphologyOptions,
) -> Result<Option<Word>, MorphologyError> {
    grammar::lex_single_word_shape(input, options)
}

/// Read one word shape for dictionary lookup or import, and keep every
/// recognition cache the read filled.
///
/// A later pass adopts a matching region's cache instead of parsing the same
/// text again. An empty vector means no word region opened, so there is no
/// cache to keep.
#[requires(true)]
#[ensures(
    ret.0.as_ref().is_ok()
        || ret
            .0
            .as_ref()
            .err()
            .is_some_and(MorphologyError::is_interrupted)
)]
#[expensive_ensures(ret.1.iter().all(|region| region.cache.polls(&options.cancellation)))]
pub fn lex_single_word_shape_with_cache(
    input: &str,
    options: &MorphologyOptions,
) -> (Result<Option<Word>, MorphologyError>, Vec<WordRegionCache>) {
    grammar::lex_single_word_shape_with_cache(input, options)
}

/// The lexical words and warnings from one pass over the input.
#[expensive_invariant(result.as_ref().is_ok_and(|words|
    words.iter().all(|word| word.span().byte_len() > 0)
        && words.windows(2).all(|pair| pair[0].span().byte_end <= pair[1].span().byte_start
            && pair[0].span().char_end <= pair[1].span().char_start)) || result.is_err())]
#[derive(Debug)]
pub(crate) struct LexicalSegmentationAttempt {
    pub result: Result<Vec<ValsiUnit>, MorphologyError>,
    pub warnings: Vec<MorphologyWarning>,
}

/// Split the input in source order before word operations and dialect expansion.
/// Retains hesitation and reads the Y letter word from Y followed by BU.
#[requires(true)]
#[bityzba::expensive_ensures(ret.result.as_ref().is_ok_and(|words| {
    let chars = input.chars().count();
    words.iter().all(|word| {
        let span = word.span();
        span.source_id == old(source_id.clone())
            && span.char_end <= chars
            && input.is_char_boundary(span.byte_start)
            && input.is_char_boundary(span.byte_end)
    })
}) || ret.result.is_err())]
pub(crate) fn lex_words(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
) -> LexicalSegmentationAttempt {
    grammar::lex_words_attempt(input, options, source_id)
}

#[requires(true)]
#[ensures(true)]
#[bityzba::expensive_ensures(ret.as_ref().map_or(true, |words| words_have_ordered_source_attribution(words)))]
pub fn segment_words_with_modifiers(input: &str) -> Result<Vec<WordLike>, MorphologyError> {
    segment_words_with_modifiers_with_options_and_source_id(
        input,
        &MorphologyOptions::default(),
        None,
    )
}

/// Segment words with recovery and return the segmentation result.
#[requires(true)]
#[ensures(true)]
pub fn segment_words_with_modifiers_recovered(input: &str) -> RecoveredMorphologySegmentation {
    segment_words_with_modifiers_recovered_with_options_and_source_id(
        input,
        &MorphologyOptions::default(),
        None,
    )
}

/// Analyze one written word before the parser applies word operations.
#[requires(true)]
#[ensures(ret.input == input)]
pub fn analyze_valsi_with_options_and_source_id(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
) -> ValsiAnalysis {
    let lexical = lex_words(input, options, source_id).into_data();
    let result = match lexical.result {
        Ok(mut words) if words.len() == 1 => {
            let word = words.pop().expect("one lexical unit");
            let classification = word.classification();
            new!(ValsiAnalysisResult {
                status: ValsiAnalysisStatus::Valid,
                word: Some(word),
                classification: Some(classification),
                error: None,
                words: Vec::new(),
            })
        }
        Ok(words) => new!(ValsiAnalysisResult {
            status: ValsiAnalysisStatus::NotSingleWord,
            word: None,
            classification: None,
            error: None,
            words,
        }),
        Err(error) => failed_valsi_analysis(error),
    };
    new!(ValsiAnalysis {
        input: input.to_owned(),
        warnings: lexical.warnings,
        result,
    })
}

#[requires(true)]
#[ensures(!ret.is_valid())]
fn failed_valsi_analysis(error: MorphologyError) -> ValsiAnalysisResult {
    let status = if error.is_interrupted() {
        ValsiAnalysisStatus::Interrupted
    } else {
        ValsiAnalysisStatus::Invalid
    };
    new!(ValsiAnalysisResult {
        status,
        word: None,
        classification: None,
        error: Some(error),
        words: Vec::new(),
    })
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn analyze_valsi_with_options(
    input: &str,
    options: &MorphologyOptions,
) -> ValsiAnalysis {
    analyze_valsi_with_options_and_source_id(input, options, None)
}

#[requires(true)]
#[ensures(true)]
pub fn analyze_valsi(input: &str) -> ValsiAnalysis {
    analyze_valsi_with_options(input, &MorphologyOptions::default())
}

#[requires(true)]
#[ensures(true)]
fn plain_word_classification(word: &Word) -> PlainWordClassification {
    let phonemes = word.phonemes();
    match word.kind() {
        WordKind::Cmavo => new!(PlainWordClassification {
            category: WordKind::Cmavo,
            phonemes: phonemes,
            selmaho: word.selmaho_kind(),
            split: None,
            parts: Vec::new(),
            stage: None,
        }),
        WordKind::Gismu => new!(PlainWordClassification {
            category: WordKind::Gismu,
            phonemes: phonemes,
            selmaho: None,
            split: None,
            parts: Vec::new(),
            stage: None,
        }),
        WordKind::Lujvo => {
            let parsed = word
                .lujvo_parts()
                .expect("lujvo words carry parsed lujvo parts");
            let mut remaining = parsed.iter().peekable();
            let parts = std::iter::from_fn(|| {
                let part = remaining.next()?;
                Some(valsi_lujvo_part(part, remaining.peek().copied()))
            })
            .collect::<Vec<_>>();
            let split = parts
                .iter()
                .map(|part| part.text.as_str())
                .collect::<Vec<_>>()
                .join("-");
            new!(PlainWordClassification {
                category: WordKind::Lujvo,
                phonemes: phonemes,
                selmaho: None,
                split: Some(split),
                parts: parts,
                stage: None,
            })
        }
        WordKind::Fuhivla => new!(PlainWordClassification {
            category: WordKind::Fuhivla,
            stage: segment::fuhivla_stage_3_form(phonemes.as_str()),
            phonemes: phonemes,
            selmaho: None,
            split: None,
            parts: Vec::new(),
        }),
        WordKind::Cmevla => new!(PlainWordClassification {
            category: WordKind::Cmevla,
            phonemes: phonemes,
            selmaho: None,
            split: None,
            parts: Vec::new(),
            stage: None,
        }),
    }
}

#[requires(true)]
#[ensures(!ret.text.is_empty())]
fn valsi_lujvo_part(part: &LujvoPart, next: Option<&LujvoPart>) -> ValsiLujvoPart {
    match part {
        LujvoPart::Rafsi(phonemes) => {
            let text = phonemes.as_str().to_owned();
            new!(ValsiLujvoPart {
                kind: ValsiLujvoPartKind::Rafsi,
                rafsi_kind: Some(if part.is_fuhivla_rafsi_before(next) {
                    ValsiLujvoRafsiKind::FuhivlaRafsi
                } else {
                    // The class rules read unmarked text, as the stem test
                    // does. `splurtakní` before `'y` is still a full fu'ivla.
                    segment::classify_lujvo_rafsi(&canonicalize_text(&text))
                }),
                text: text,
            })
        }
        LujvoPart::Hyphen(phonemes) => new!(ValsiLujvoPart {
            kind: ValsiLujvoPartKind::Hyphen,
            rafsi_kind: None,
            text: phonemes.as_str().to_owned(),
        }),
    }
}

#[requires(true)]
#[ensures(true)]
#[bityzba::expensive_ensures(ret.as_ref().map_or(true, |words| words_have_ordered_source_attribution(words)))]
pub fn segment_words_with_modifiers_with_options_and_source_id(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
) -> Result<Vec<WordLike>, MorphologyError> {
    segment_words_with_modifiers_with_options_and_source_id_attempt(input, options, source_id)
        .into_data()
        .result
}

#[expensive_invariant(faho_terminator.as_ref().is_none_or(|span| source_spans.contains(span)))]
#[expensive_invariant(source_spans.windows(2).all(|pair| pair[0].byte_start < pair[1].byte_start), "source spans are sorted and unique")]
#[expensive_invariant(words_have_ordered_source_attribution(&words))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModifierSegmentation {
    pub words: Vec<WordLike>,
    pub source_spans: Vec<SourceSpan>,
    pub faho_terminator: Option<SourceSpan>,
}

/// Segment with coverage, reusing the caches a previous read filled wherever
/// a region's spelling matches.
#[requires(true)]
#[expensive_ensures(
    ret.as_ref().is_ok_and(|ok| {
        ok.1
            .iter()
            .all(|region| region.cache.polls(&options.cancellation))
    }) || ret.is_err()
)]
pub fn segment_words_with_modifiers_and_coverage_with_cache(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
    warm: &[WordRegionCache],
) -> Result<(ModifierSegmentation, Vec<WordRegionCache>), MorphologyError> {
    let (segmentation, regions) = grammar::segment_words_with_modifiers_and_coverage_with_cache(
        input, options, source_id, warm,
    )?;
    let data = segmentation.into_data();
    let words = apply_compiled_dialect_entries(data.words, &options.compiled_dialect, input)?;
    Ok((
        new!(ModifierSegmentation {
            words,
            source_spans: data.source_spans,
            faho_terminator: data.faho_terminator,
        }),
        regions,
    ))
}

#[requires(true)]
#[ensures(true)]
pub fn segment_words_with_modifiers_with_options_and_source_id_attempt(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
) -> MorphologySegmentAttempt {
    segment_words_attempt_with_cache(input, options, source_id, None)
}

#[requires(true)]
#[ensures(true)]
fn segment_words_attempt_with_cache(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
    cache: Option<segment::MorphologyRecognitionCache>,
) -> MorphologySegmentAttempt {
    let attempt = grammar::segment_words_with_modifiers_attempt(input, options, source_id, cache);
    let data = attempt.into_data();
    let result = data
        .result
        .and_then(|words| apply_compiled_dialect_entries(words, &options.compiled_dialect, input));
    new!(MorphologySegmentAttempt {
        result,
        warnings: data.warnings,
        trace: data.trace,
    })
}

/// Segment words with recovery and return the segmentation result.
/// See [`segment_words_with_modifiers_recovered_with_options_and_source_id_attempt`]
/// to get the selected attempt report with the result.
#[requires(true)]
#[ensures(true)]
pub fn segment_words_with_modifiers_recovered_with_options_and_source_id(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
) -> RecoveredMorphologySegmentation {
    segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
        input, options, source_id,
    )
    .into_data()
    .result
}

/// Segment words strictly, then start a fresh attempt with recovery if needed.
/// The returned trace follows the rules on [`RecoveredMorphologySegmentAttempt`].
#[requires(true)]
#[ensures(true)]
pub fn segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
) -> RecoveredMorphologySegmentAttempt {
    grammar::segment_words_with_modifiers_recovered_attempt(input, options, source_id)
}

/// The words read before a cursor, including the word or quote at that cursor.
#[bityzba::expensive_invariant(words_have_ordered_source_attribution(words))]
#[derive(Debug)]
pub struct DisplaySource {
    pub words: Vec<WordLike>,
    /// False if the cursor lies in text skipped after an error or after `fa'o`.
    pub reached_cursor: bool,
    /// The failed spellings on the way to the cursor.
    ///
    /// They include the ones in text that recovery skips, as in `klma.klma`.
    pub lexical_attempts: Vec<LexicalAttempt>,
}

/// Read display words through a cursor, before word erasure.
/// If a read fails at the cursor, keep the words read before that error.
#[requires(cursor_char <= input.len())]
#[bityzba::expensive_requires(cursor_char <= input.chars().count())]
#[ensures(true)]
pub fn display_source_at(
    input: &str,
    cursor_char: usize,
) -> Result<DisplaySource, MorphologyError> {
    grammar::display_source_at(input, cursor_char, &MorphologyOptions::default())
}

#[requires(true)]
#[ensures(true)]
pub fn segment_words_for_display_with_options_and_source_id(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
) -> Result<DisplaySegmentation, MorphologyError> {
    segment_words_for_display_with_options_and_source_id_attempt(input, options, source_id)
        .into_data()
        .result
}

/// Run display-oriented segmentation while retaining warnings and trace data.
#[requires(true)]
#[ensures(ret.trace.is_some() == options.trace.includes(TracePhase::Morphology))]
#[ensures(ret.trace.as_ref().is_none_or(|trace| trace.phase == TracePhase::Morphology))]
#[bityzba::expensive_ensures(ret.result.as_ref().map_or(true, |segmentation| segmentation.noise_words.iter().all(|word| input.get(word.span().byte_start..word.span().byte_end).is_some())), "a skipped hesitation is a slice of the input")]
pub fn segment_words_for_display_with_options_and_source_id_attempt(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
) -> DisplaySegmentAttempt {
    let attempt = grammar::segment_words_for_display_attempt(input, options, source_id);
    let data = attempt.into_data();
    let result = data.result.and_then(|segmentation| {
        let segmentation = segmentation.into_data();
        let words =
            apply_compiled_dialect_entries(segmentation.words, &options.compiled_dialect, input)?;
        Ok(new!(DisplaySegmentation {
            words,
            noise_words: segmentation.noise_words,
            faho_terminator: segmentation.faho_terminator,
        }))
    });
    new!(DisplaySegmentAttempt {
        result,
        warnings: data.warnings,
        trace: data.trace,
    })
}

#[requires(!phonemes.as_str().is_empty())]
#[ensures(ret.as_ref().is_ok_and(|syllables| !syllables.is_empty() && syllables.iter().all(|syllable| !syllable.is_empty())) || ret.as_ref().err().is_some_and(|message| !message.is_empty()))]
pub fn pronunciation_syllables(phonemes: &Phonemes) -> Result<Vec<String>, String> {
    segment::pronunciation_syllable_texts(phonemes.as_str())
        .ok_or_else(|| format!("could not syllabify `{}`", phonemes.as_str()))
}

#[requires(true)]
#[bityzba::expensive_requires(words_have_ordered_source_attribution(&words))]
#[ensures(true)]
#[bityzba::expensive_ensures(ret.as_ref().map_or(true, |words| words_have_ordered_source_attribution(words)))]
fn apply_compiled_dialect_entries(
    words: Vec<WordLike>,
    dialect: &CompiledDialectDefinition,
    source: &str,
) -> Result<Vec<WordLike>, MorphologyError> {
    if dialect.entries.is_empty() {
        return Ok(words);
    }
    let application = DialectApplication::new(dialect, source);
    let mut expanded = Vec::with_capacity(words.len());
    for word in words {
        application.append_word(word, &mut expanded)?;
    }
    Ok(expanded)
}

/// Source spans must be disjoint and ordered. Words from the same dialect
/// expansion can repeat the exact same span.
#[invariant(conflict.is_none_or(|(previous_end, start)| previous.is_some() && start < previous_end))]
#[derive(Debug)]
pub struct SourceAttributionOrder<'a> {
    previous: Option<(&'a SourceSpan, Option<&'a SourceSpan>)>,
    conflict: Option<(usize, usize)>,
}

impl<'a> SourceAttributionOrder<'a> {
    #[requires(true)]
    #[ensures(ret.previous.is_none() && ret.conflict().is_none())]
    pub fn new() -> Self {
        new!(SourceAttributionOrder {
            previous: None,
            conflict: None,
        })
    }

    #[requires(true)]
    #[ensures(old(self.conflict()).is_some() -> self.conflict() == old(self.conflict()))]
    pub fn observe(&mut self, span: &'a SourceSpan, origin: Option<&'a SourceSpan>) {
        if self.conflict.is_some() {
            return;
        }
        let conflict = self.previous.and_then(|(previous_span, previous_origin)| {
            (previous_span.byte_end > span.byte_start
                && !(span == previous_span && origin.is_some() && origin == previous_origin))
                .then_some((previous_span.byte_end, span.byte_start))
        });
        *self = new!(SourceAttributionOrder {
            previous: Some((span, origin)),
            conflict,
        });
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn observe_word(&mut self, word: &'a WordLike) {
        word.visit_source_attributions(&mut |span, origin| self.observe(span, origin));
    }

    /// The preceding span's end and the conflicting span's start.
    #[requires(true)]
    #[ensures(ret.is_none_or(|(previous_end, start)| start < previous_end))]
    pub fn conflict(&self) -> Option<(usize, usize)> {
        self.conflict
    }
}

/// True when the spans inside one word have ordered source attribution.
///
/// Words from the same dialect expansion can repeat the exact same span.
/// Other overlapping spans conflict.
#[requires(true)]
#[ensures(true)]
pub(crate) fn word_like_has_ordered_source_attribution(word_like: &WordLike) -> bool {
    let mut order = SourceAttributionOrder::new();
    word_like.visit_source_attributions(&mut |span, origin| order.observe(span, origin));
    order.conflict().is_none()
}

#[requires(true)]
#[ensures(true)]
fn words_have_ordered_source_attribution(words: &[WordLike]) -> bool {
    let mut order = SourceAttributionOrder::new();
    for word in words {
        order.observe_word(word);
    }
    order.conflict().is_none()
}

// Errors own a shared formula so that recovery does not copy it for each word.
#[invariant(formula.get().is_none_or(|formula| !formula.is_empty()))]
struct DialectApplication<'a> {
    dialect: &'a CompiledDialectDefinition,
    source: &'a str,
    formula: OnceCell<Arc<str>>,
}

impl<'a> DialectApplication<'a> {
    #[requires(true)]
    #[ensures(ret.formula.get().is_none())]
    fn new(dialect: &'a CompiledDialectDefinition, source: &'a str) -> Self {
        new!(DialectApplication {
            dialect,
            source,
            formula: OnceCell::new()
        })
    }

    #[requires(self.dialect.entries.is_empty() || match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => word.span().char_start < word.span().char_end && self.source.get(word.span().byte_start..word.span().byte_end).is_some_and(|text| !text.is_empty()) && word.dialect_origin().is_none(),
        _ => true,
    })]
    // The recovered segmenter appends every surviving word here, in stream
    // order. The strict paths reach this function only for a dialect with
    // entries: with no entries, `apply_compiled_dialect_entries` returns the
    // words unchanged. Both checks look only at the tail boundary: the last
    // word of `output` against the newly appended words. That keeps each call
    // constant contract work. The full-stream guarantee holds by induction,
    // and the finished stream still passes one linear test downstream.
    #[bityzba::expensive_requires({
        let mut order = SourceAttributionOrder::new();
        if let Some(previous) = output.last() {
            order.observe_word(previous);
        }
        order.observe_word(&word_like);
        order.conflict().is_none()
    })]
    #[ensures(ret.is_err() || (output.len() > old(output.len()) && output.len() - old(output.len()) <= DialectExpansionLimit::default().words))]
    #[ensures(ret.is_ok() || output.len() == old(output.len()))]
    #[bityzba::expensive_ensures(ret.is_err() || words_have_ordered_source_attribution(&output[old(output.len()).saturating_sub(1)..]))]
    fn append_word(
        &self,
        word_like: WordLike,
        output: &mut Vec<WordLike>,
    ) -> Result<(), DialectExpansionFailure> {
        if self.dialect.entries.is_empty() {
            output.push(word_like);
            return Ok(());
        }
        let data!(WordLike::PlainWord(word)) = word_like.as_data() else {
            output.push(word_like);
            return Ok(());
        };
        let plan = self
            .dialect
            .plan_word(&word.key())
            .map_err(|attempted_words| {
                new!(DialectExpansionFailure {
                    span: word.span().clone(),
                    violation: new!(DialectExpansionViolation {
                        source_word: self.source[word.span().byte_start..word.span().byte_end]
                            .to_owned(),
                        formula: Arc::clone(
                            self.formula.get_or_init(|| self.dialect.formula().into())
                        ),
                        limit: DialectExpansionLimit::default(),
                        attempted_words,
                    }),
                })
            })?;
        match plan {
            None => output.push(word_like),
            Some(words) => output.extend(
                words
                    .into_iter()
                    .map(|replacement| replacement.to_word_like_replacing(word)),
            ),
        }
        Ok(())
    }
}

#[requires(true)]
#[ensures(true)]
fn is_single_word_quote_marker(word: &Word) -> bool {
    word.cmavo()
        .and_then(Cmavo::quote_opener_kind)
        .is_some_and(|kind| kind == cmavo::QuoteOpenerKind::SingleWord)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn word_like_from_json(value: serde_json::Value) -> Result<WordLike, String> {
    let mut object = json_object(value)?;
    if let Some(kind) = object.remove("kind") {
        let kind = json_string(kind)?;
        return match kind.as_str() {
            "bare" => Ok(WordLike::bare(word_field(&mut object, "word")?)),
            "zo-quote" => Ok(WordLike::zo_quote(
                word_field(&mut object, "zo")?,
                word_field(&mut object, "word")?,
            )),
            "zoi-quote" => Ok(WordLike::zoi_quote(
                word_field(&mut object, "zoi")?,
                word_field(&mut object, "opening_delimiter")?,
                verbatim_field(&mut object, "quoted_text")?,
                word_field(&mut object, "closing_delimiter")?,
            )),
            "lohu-quote" => Ok(WordLike::lohu_quote(
                word_field(&mut object, "lohu")?,
                words_field(&mut object, "quoted_words")?,
                word_field(&mut object, "lehu")?,
            )),
            "single-word-quote" => Ok(WordLike::single_word_quote(
                word_field(&mut object, "marker")?,
                verbatim_field(&mut object, "quoted_text")?,
            )),
            "letter" => Ok(WordLike::letter(
                word_like_field(&mut object, "base")?,
                word_field(&mut object, "bu")?,
            )),
            "zei-lujvo" => Ok(WordLike::zei_lujvo(
                word_like_field(&mut object, "left")?,
                word_field(&mut object, "zei")?,
                word_field(&mut object, "right")?,
            )),
            other => Err(format!("unknown word-like kind `{other}`")),
        };
    }
    let (constructor, payload) = single_constructor(object)?;
    let mut payload = json_object(payload)?;
    match constructor.as_str() {
        "Bare" | "PlainWord" => Ok(WordLike::bare(word_payload(payload)?)),
        "ZoQuote" | "QuotedWord" => Ok(WordLike::zo_quote(
            word_field(&mut payload, "zo")?,
            word_field(&mut payload, "word")?,
        )),
        "SelmahoQuotedWord" => Ok(WordLike::mahoi_quote(
            word_field(&mut payload, "mahoi")?,
            word_field(&mut payload, "word")?,
        )),
        "ZoiQuote" | "DelimitedNonLojbanQuote" => Ok(WordLike::zoi_quote(
            word_field(&mut payload, "zoi")?,
            word_field(&mut payload, "opening_delimiter")?,
            verbatim_field(&mut payload, "quoted_text")?,
            word_field(&mut payload, "closing_delimiter")?,
        )),
        "LohuQuote" | "QuotedWords" => Ok(WordLike::lohu_quote(
            word_field(&mut payload, "lohu")?,
            words_field(&mut payload, "quoted_words")?,
            word_field(&mut payload, "lehu")?,
        )),
        "ReplacementQuote" => {
            let runs = serde_json::from_value(payload.remove("runs").ok_or("missing runs")?)
                .map_err(|error| format!("invalid replacement runs: {error}"))?;
            let lehai = word_field(&mut payload, "lehai")?;
            try_new!(WordLike::ReplacementQuote {
                runs,
                lehai: Box::new(lehai)
            })
            .map_err(|error| format!("invalid replacement quote: {error}"))
        }
        "SingleWordQuote" | "DelimitedWordQuote" => Ok(WordLike::single_word_quote(
            word_field(&mut payload, "marker")?,
            verbatim_field(&mut payload, "quoted_text")?,
        )),
        "Letter" | "LerfuWord" => Ok(WordLike::letter(
            word_like_field(&mut payload, "base")?,
            word_field(&mut payload, "bu")?,
        )),
        "ZeiLujvo" | "ZeiCompound" => Ok(WordLike::zei_lujvo(
            word_like_field(&mut payload, "left")?,
            word_field(&mut payload, "zei")?,
            word_field(&mut payload, "right")?,
        )),
        other => Err(format!("unknown word-like constructor `{other}`")),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn word_field(
    object: &mut serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<Word, String> {
    serde_json::from_value(required_field(object, name)?)
        .map_err(|error| format!("invalid word field `{name}`: {error}"))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn word_payload(mut object: serde_json::Map<String, serde_json::Value>) -> Result<Word, String> {
    if object.contains_key("word") {
        return word_field(&mut object, "word");
    }
    serde_json::from_value(serde_json::Value::Object(object))
        .map_err(|error| format!("invalid word payload: {error}"))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn words_field(
    object: &mut serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<Vec<Word>, String> {
    let Some(value) = object.remove(name) else {
        return Ok(Vec::new());
    };
    serde_json::from_value(value)
        .map_err(|error| format!("invalid word list field `{name}`: {error}"))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn verbatim_field(
    object: &mut serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<Verbatim, String> {
    serde_json::from_value(required_field(object, name)?)
        .map_err(|error| format!("invalid verbatim field `{name}`: {error}"))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn word_like_field(
    object: &mut serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<WordLike, String> {
    word_like_from_json(required_field(object, name)?)
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn required_field(
    object: &mut serde_json::Map<String, serde_json::Value>,
    name: &str,
) -> Result<serde_json::Value, String> {
    object
        .remove(name)
        .ok_or_else(|| format!("missing field `{name}`"))
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn json_object(
    value: serde_json::Value,
) -> Result<serde_json::Map<String, serde_json::Value>, String> {
    match value {
        serde_json::Value::Object(object) => Ok(object),
        other => Err(format!("expected object, got {other}")),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn json_string(value: serde_json::Value) -> Result<String, String> {
    match value {
        serde_json::Value::String(text) => Ok(text),
        other => Err(format!("expected string, got {other}")),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|message| !message.is_empty()))]
fn single_constructor(
    object: serde_json::Map<String, serde_json::Value>,
) -> Result<(String, serde_json::Value), String> {
    if object.len() != 1 {
        return Err(format!(
            "expected single constructor key, got {}",
            object.len()
        ));
    }
    Ok(object.into_iter().next().expect("object has one item"))
}

/// Return whether `value` is a canonical Lojban phoneme character: a letter
/// with its stress and glide marks, an apostrophe, a comma, or a digit.
#[requires(true)]
#[ensures(true)]
pub(crate) fn is_valid_phoneme(value: char) -> bool {
    matches!(
        value,
        'a' | 'á'
            | 'e'
            | 'é'
            | 'i'
            | 'í'
            | 'ĭ'
            | 'o'
            | 'ó'
            | 'u'
            | 'ú'
            | 'ŭ'
            | 'y'
            | 'ý'
            | '\''
            | ','
            | '0'..='9'
    ) || matches!(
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

/// Return whether `value` can participate in a morphology word spelling.
///
/// The converter answers, under the active scripts. A character can need a
/// partner and still take part in a word: a combining breve marks a glide on
/// the vowel before it, and the Zbalermorna shorthand mark U+ED8B takes the
/// vowel after it. Digits are excluded because they form PA words but are not
/// identifier-style word characters for editor queries.
#[requires(true)]
#[ensures(!ret || !value.is_ascii_digit())]
pub(crate) fn is_word_forming_character_with_options(
    value: char,
    options: &MorphologyOptions,
) -> bool {
    !value.is_ascii_digit() && segment::converter_can_spell_with(value, options)
}

/// Return whether `value` can participate in a default-dialect word spelling.
#[requires(true)]
#[ensures(!ret || !value.is_ascii_digit())]
pub fn is_word_forming_character(value: char) -> bool {
    is_word_forming_character_with_options(value, &MorphologyOptions::default())
}

/// Return the canonical spelling of Lojban text.
///
/// The function writes letters in lowercase. It removes each comma. A stress
/// mark or a glide mark becomes the plain vowel. Each Latin apostrophe
/// spelling becomes `'`. A combining acute, grave, or breve disappears. When
/// every character disappears, the result is empty. A non-empty input can
/// return an empty string.
#[requires(true)]
#[ensures(!ret.is_empty() || canonical_text_chars(text).next().is_none())]
#[bityzba::expensive_ensures(
    !ret.contains(',')
        && !ret.chars().any(|value| matches!(value, '\u{0301}' | '\u{0300}' | '\u{0306}'))
        && ret.chars().all(|value| value == '\'' || !LATIN_APOSTROPHE_CHARACTERS.contains(&value))
)]
pub fn canonicalize_text(text: &str) -> String {
    canonical_text_chars(text).collect()
}

#[requires(true)]
#[ensures(true)]
fn canonical_text_chars(text: &str) -> impl Iterator<Item = char> + '_ {
    text.chars()
        .filter(|value| *value != ',')
        .filter_map(fold_lojban_diacritic)
        .flat_map(char::to_lowercase)
        .map(normalize_latin_apostrophe)
}

/// Return whether a stem satisfies the fu'ivla rafsi rule before `y`.
///
/// The text may carry stress and glide marks or another apostrophe
/// spelling. The rule reads its canonical letters.
#[requires(true)]
#[ensures(ret -> !stem.is_empty())]
pub(crate) fn is_fuhivla_rafsi_stem(stem: &str) -> bool {
    segment::is_fuhivla_rafsi_stem(stem)
}

/// Return whether a part is a fu'ivla rafsi with the hyphen that its last
/// letter takes: `y` after a consonant, `'y` after a vowel (CLL 4.16).
///
/// The part is not a fu'ivla rafsi when the morphology reads it as an
/// ordinary rafsi, a string of rafsi, or a gismu. The rule reads the
/// canonical letters of `part`.
#[requires(true)]
#[ensures(ret -> !part.is_empty())]
pub fn is_fuhivla_rafsi_form(part: &str) -> bool {
    let canonical = canonicalize_text(part);
    if canonical.chars().last().is_some_and(segment::is_vowel) {
        segment::is_fuhivla_rafsi_head_before_apostrophe_y(&canonical)
    } else {
        segment::is_fuhivla_rafsi_stem(&canonical)
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|parts| !parts.is_empty()))]
pub(crate) fn parse_lujvo_word_parts(word: &str) -> Option<Vec<LujvoPart>> {
    segment::parse_canonical_lujvo_parts(&canonicalize_text(word)).map(Vec1::into_vec)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| !text.is_empty() || input.is_empty()))]
pub fn normalize_lojban_input_text(input: &str) -> Option<String> {
    normalize_lojban_input_text_with_options(input, &MorphologyOptions::default())
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| !text.is_empty() || input.is_empty()))]
pub(crate) fn normalize_lojban_input_text_with_options(
    input: &str,
    options: &MorphologyOptions,
) -> Option<String> {
    let mut output = String::new();
    let mut chunk = String::new();
    for value in input.chars() {
        if segment::is_separator(value) {
            append_normalized_lojban_input_chunk(&mut output, &chunk, options)?;
            chunk.clear();
            output.push(normalized_lojban_input_separator(value));
        } else {
            chunk.push(value);
        }
    }
    append_normalized_lojban_input_chunk(&mut output, &chunk, options)?;
    // Commas survive morphology normalization and then disappear here.
    // A non-empty input with an empty result is not a successful normalization.
    (!output.is_empty() || input.is_empty()).then_some(output)
}

#[requires(true)]
#[ensures(true)]
fn append_normalized_lojban_input_chunk(
    output: &mut String,
    chunk: &str,
    options: &MorphologyOptions,
) -> Option<()> {
    if chunk.is_empty() {
        return Some(());
    }
    let normalized = segment::normalize_word_checked_with_options(chunk, options)?;
    if normalized.is_empty() {
        return None;
    }
    output.push_str(&canonicalize_text(&normalized));
    Some(())
}

#[requires(true)]
#[ensures(true)]
fn normalized_lojban_input_separator(value: char) -> char {
    if is_period_character(value) {
        '.'
    } else {
        value
    }
}

#[requires(true)]
#[ensures(true)]
pub fn is_separator_character(value: char) -> bool {
    segment::is_separator(value)
}

/// Whether a period in the gap touches either surviving span through separators.
///
/// If erasure removes a decimal `pi`, its period stays in the gap and counts as a separator.
#[requires(true)]
#[ensures(!ret || (left.byte_end < right.byte_start && left.source_id == right.source_id))]
pub fn has_period_separator_between(source: &str, left: &SourceSpan, right: &SourceSpan) -> bool {
    if left.source_id != right.source_id {
        return false;
    }
    let Some(gap) = source.get(left.byte_end..right.byte_start) else {
        return false;
    };
    let is_separator = |&value: &char| value == ',' || is_separator_character(value);

    // Speech erased between the spans can contain its own separators.
    gap.chars()
        .take_while(is_separator)
        .any(is_period_character)
        || gap
            .chars()
            .rev()
            .take_while(is_separator)
            .any(is_period_character)
}

/// Can this character be read as `pi` inside a digit sequence?
///
/// The digit reader takes a period only between two digits. In `mi.5`, the
/// period is a pause, and `5` starts a new sequence.
#[requires(true)]
#[ensures(!ret || value == '.')]
pub fn is_digit_sequence_point(previous: Option<char>, value: char, next: Option<char>) -> bool {
    let is_digit = |value: Option<char>| value.is_some_and(|value| value.is_ascii_digit());
    value == '.' && is_digit(previous) && is_digit(next)
}

/// Whether a character can follow a `fa'o` end marker as orthographic noise.
#[requires(true)]
#[ensures(ret == (is_separator_character(value) || value == ','))]
pub fn is_faho_tail_orthography_character(value: char) -> bool {
    is_separator_character(value) || value == ','
}

/// Whether a character can sit between morphology spans in a stored headword.
#[requires(true)]
#[ensures(ret == (value.is_whitespace() || value == ',' || is_period_character(value)))]
pub fn is_headword_gap_orthography_character(value: char) -> bool {
    value.is_whitespace() || value == ',' || is_period_character(value)
}

#[requires(true)]
#[ensures(ret == matches!(value, '.' | 'ӏ' | 'Ӏ' | '\u{ed89}'))]
pub fn is_period_character(value: char) -> bool {
    value == '.' || segment::is_cyrillic_period(value) || segment::is_zbalermorna_period(value)
}

#[requires(true)]
#[ensures(true)]
#[bityzba::expensive_ensures(ret == (canonicalize_text(left) == canonicalize_text(right)))]
pub fn canonical_text_eq(left: &str, right: &str) -> bool {
    canonical_text_chars(left).eq(canonical_text_chars(right))
}

#[requires(true)]
#[ensures(ret -> !text.is_empty())]
pub(crate) fn canonical_text_is_all(text: &str, expected: char) -> bool {
    let mut saw_char = false;
    for value in canonical_text_chars(text) {
        if value != expected {
            return false;
        }
        saw_char = true;
    }
    saw_char
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| !text.is_empty()))]
pub fn normalize_cmavo_form(text: &str) -> Option<String> {
    normalize_normalized_cmavo_form(text)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| !text.is_empty()))]
fn normalize_normalized_cmavo_form(text: &str) -> Option<String> {
    let normalized = segment::parse_cmavo_form(text)?;
    Some(
        normalized
            .chars()
            .map(|value| if value == 'ý' { 'y' } else { value })
            .collect(),
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start <= range.end))]
fn word_like_byte_range(word_like: &WordLike) -> Option<std::ops::Range<usize>> {
    let mut current = word_like;
    let mut end = 0;
    loop {
        match current.as_data() {
            data!(WordLike::LerfuWord { base, bu }) => {
                end = end.max(bu.span().byte_end);
                current = base;
            }
            data!(WordLike::ZeiCompound { left, right, .. }) => {
                end = end.max(right.span().byte_end);
                current = left;
            }
            data!(WordLike::PlainWord(word)) => {
                return Some(word.span().byte_start..end.max(word.span().byte_end));
            }
            data!(WordLike::QuotedWord { zo, word }) => {
                return Some(zo.span().byte_start..end.max(word.span().byte_end));
            }
            data!(WordLike::SelmahoQuotedWord { mahoi, word }) => {
                return Some(mahoi.span().byte_start..end.max(word.span().byte_end));
            }
            data!(WordLike::DelimitedNonLojbanQuote {
                zoi,
                closing_delimiter,
                ..
            }) => {
                return Some(zoi.span().byte_start..end.max(closing_delimiter.span().byte_end));
            }
            data!(WordLike::QuotedWords { lohu, lehu, .. }) => {
                return Some(lohu.span().byte_start..end.max(lehu.span().byte_end));
            }
            data!(WordLike::DelimitedWordQuote {
                marker,
                quoted_text
            }) => {
                return Some(marker.span().byte_start..end.max(quoted_text.span.byte_end));
            }
            data!(WordLike::ReplacementQuote { runs, lehai }) => {
                return Some(
                    runs.first()
                        .map_or(lehai.span().byte_start, |run| run.marker.span().byte_start)
                        ..end.max(lehai.span().byte_end),
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use bityzba::requires;
    use jbotci_dialect::{
        CmavoDialectEntry, CmavoDialectEntryData, DialectDefinition, DialectFeature,
    };

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn span_mapping_returns_the_error_of_the_mapper() {
        let words = segment_words_with_modifiers("mi zoi gy. text .gy.").unwrap();
        let verbatim = SourceSpan::new(None, 11, 15, 11, 15).unwrap();
        for message in ["", "no source"] {
            let word = map_word_like_spans(words[0].clone(), &|_| Err(message.to_owned()));
            assert_eq!(word.unwrap_err(), message);

            // Only the quoted text fails, after the spans of the marker and the
            // first delimiter.
            let quote = map_word_like_spans(words[1].clone(), &|span| {
                if span.byte_start == verbatim.byte_start {
                    Err(message.to_owned())
                } else {
                    Ok(span)
                }
            });
            assert_eq!(quote.unwrap_err(), message);
        }
        for word in words {
            assert_eq!(
                map_word_like_spans(word.clone(), &|span| Ok(span)),
                Ok(word)
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn y_letter_word_requires_nonempty_byte_spans() {
        for (middle, end, valid) in [(0, 0, false), (0, 3, false), (1, 1, false), (1, 3, true)] {
            let y = Word::from_kind(
                WordKind::Cmavo,
                Phonemes::from_canonical("y".to_owned()).expect("Y phonemes"),
                SourceSpan::new(None, 0, middle, 0, 1).expect("Y span"),
            );
            let bu = Word::from_kind(
                WordKind::Cmavo,
                Phonemes::from_canonical("bu".to_owned()).expect("BU phonemes"),
                SourceSpan::new(None, middle, end, 1, 3).expect("BU span"),
            );
            let word = WordLike::letter(WordLike::bare(y), bu);
            let span = Arc::new(SourceSpan::new(None, 0, end, 0, 3).expect("letter span"));
            assert_eq!(
                try_new!(ValsiUnit::YLetterWord { word, span }).is_ok(),
                valid,
                "byte spans 0..{middle} and {middle}..{end}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lexical_list_recognizes_single_units() {
        let options = MorphologyOptions::default();
        for (input, expect_single) in [
            ("me'oi", true),
            ("ma'oi", true),
            ("zo'oi", true),
            ("zo", true),
            ("zoi", true),
            ("lo'u", true),
            ("la'o", true),
            ("si", true),
            ("sa", true),
            ("su", true),
            ("zei", true),
            ("bu", true),
            ("fa'o", true),
            ("lojbangirzu", true),
            ("3,", true),
            ("3.5", false),
            ("ybu", true),
            ("y bu", true),
            ("y,bu", true),
            ("yyybu", true),
            ("y", true),
            (".y.", true),
            ("y y", false),
            ("y.y", false),
            ("y'y", true),
            (" .la'u. ", true),
            ("", false),
            (" . ", false),
            ("aa", false),
            ("mi klama", false),
            ("miklama", false),
            ("latfrOtrikusi", false),
            ("zo si", false),
            ("klama si", false),
            ("fa'o klama", false),
            ("klama bu", false),
            ("broda zei brode", false),
            ("klama su", false),
            ("klama sa", false),
        ] {
            let lexical = lex_words(input, &options, None).into_data();
            assert_eq!(
                lexical.result.is_ok_and(|words| words.len() == 1),
                expect_single,
                "{input}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lexical_words_match_full_segmentation_before_word_operations() {
        let options = MorphologyOptions::default();
        let source_id = Some(SourceId("lexical parity".to_owned()));
        for input in [
            "",
            " . ",
            " .djan.klama ",
            "miklama",
            "sa,kli",
            ".latfrótri. klama",
            "3",
            "3.5",
            "pa 3.5",
            "3.5.7",
            "1,5",
            "3 .5",
            "3. 5",
            "3klama",
            "mi y klama",
            ".yyy. 3.5",
            "y,y",
            "ybu",
            "y bu",
            "y,bu",
            "yyybu",
            ".y.bu",
            "mi ybu klama",
        ] {
            let lexical = lex_words(input, &options, source_id.clone())
                .into_data()
                .result
                .expect("lexical words");
            let full = segment_words_with_modifiers_with_options_and_source_id(
                input,
                &options,
                source_id.clone(),
            )
            .expect("modifier-aware segmentation");
            // Full segmentation drops bare hesitation. Both readers form the
            // same Y letter word. There are no other word operations here.
            let lexical = lexical
                .iter()
                .filter(|unit| !matches!(unit.as_data(), data!(ValsiUnit::Hesitation { .. })))
                .collect::<Vec<_>>();
            assert_eq!(lexical.len(), full.len(), "{input}");
            for (unit, word) in lexical.into_iter().zip(full.iter()) {
                match unit.as_data() {
                    data!(ValsiUnit::PlainWord(plain)) => {
                        assert_eq!(Some(plain), word.bare_word(), "{input}");
                    }
                    data!(ValsiUnit::YLetterWord { word: joined, .. }) => {
                        assert_eq!(joined, word, "{input}");
                    }
                    data!(ValsiUnit::Hesitation { .. }) => unreachable!("filtered hesitation"),
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valsi_reads_decimal_points_as_pi() {
        for (input, expected) in [
            ("3.5", &["ci", "pi", "mu"][..]),
            ("pa 3.5", &["pa", "ci", "pi", "mu"]),
            ("3.5.7", &["ci", "pi", "mu", "pi", "ze"]),
        ] {
            let analysis = analyze_valsi(input);
            assert_eq!(analysis.result.status, ValsiAnalysisStatus::NotSingleWord);
            let actual = analysis
                .result
                .words
                .iter()
                .map(|unit| {
                    unit.plain_word()
                        .expect("digit or separator cmavo")
                        .phonemes()
                        .into_string()
                })
                .collect::<Vec<_>>();
            assert_eq!(actual, expected, "{input}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valsi_analyzes_standalone_magic_words() {
        for cmavo in Cmavo::ALL.iter().copied().filter(|cmavo| {
            cmavo.is_quote_opener()
                || matches!(
                    cmavo,
                    Cmavo::Si
                        | Cmavo::Sa
                        | Cmavo::Su
                        | Cmavo::Bu
                        | Cmavo::Zei
                        | Cmavo::Faho
                        | Cmavo::Lehu
                        | Cmavo::Lu
                        | Cmavo::Lihu
                )
        }) {
            let input = cmavo.canonical_text();
            let analysis = analyze_valsi(input);
            assert!(analysis.result.is_valid(), "{input}");
            let word = analysis
                .result
                .word
                .as_ref()
                .and_then(ValsiUnit::plain_word);
            assert_eq!(word.and_then(Word::cmavo), Some(cmavo), "{input}");
            let options = MorphologyOptions::default();
            let single = lex_single_word_shape(input, &options).expect("lexical word shape");
            let words = lex_words(input, &options, None)
                .into_data()
                .result
                .expect("lexical list");
            assert_eq!(words.len(), 1, "{input}");
            assert_eq!(words[0].plain_word(), single.as_ref(), "{input}");
            assert_eq!(word, single.as_ref(), "{input}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valsi_lists_written_words_before_magic_operations() {
        for (input, expected) in [
            ("latfrOtrikusi", &["latfrOtri", "ku", "si"][..]),
            ("latfrótrikusi", &["latfrótri", "ku", "si"]),
            ("abu", &["a", "bu"]),
            (".abu", &["a", "bu"]),
            ("blabi zei ckafi", &["blabi", "zei", "ckafi"]),
            ("broda ku si", &["broda", "ku", "si"]),
            ("broda sa brode", &["broda", "sa", "brode"]),
            ("broda su brode", &["broda", "su", "brode"]),
            ("broda fa'o mi", &["broda", "fa'o", "mi"]),
            ("zo si", &["zo", "si"]),
            ("lo'u mi bu le'u", &["lo'u", "mi", "bu", "le'u"]),
            ("lo'ai y bu le'ai", &["lo'ai", "y bu", "le'ai"]),
            ("lo'ai a bu le'ai", &["lo'ai", "a", "bu", "le'ai"]),
            ("sa'ai y bu le'ai", &["sa'ai", "y bu", "le'ai"]),
            (
                "lo'ai y bu sa'ai a bu le'ai",
                &["lo'ai", "y bu", "sa'ai", "a", "bu", "le'ai"],
            ),
        ] {
            let analysis = analyze_valsi(input);
            assert_eq!(
                analysis.result.status,
                ValsiAnalysisStatus::NotSingleWord,
                "{input}"
            );
            let actual = analysis
                .result
                .words
                .iter()
                .map(|word| {
                    let span = word.span();
                    &input[span.byte_start..span.byte_end]
                })
                .collect::<Vec<_>>();
            assert_eq!(actual, expected, "{input}");
        }
        let unmarked = analyze_valsi("latfrotrikusi");
        assert_eq!(
            unmarked
                .result
                .word
                .as_ref()
                .and_then(ValsiUnit::plain_word)
                .map(Word::kind),
            Some(WordKind::Fuhivla)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valsi_reports_an_interrupted_lexical_read() {
        let cancellation = jbotci_interrupt::CancellationSource::new();
        cancellation.cancel();
        let options = MorphologyOptions::default().with_cancellation(&cancellation.token());
        let analysis = analyze_valsi_with_options("klama", &options);
        assert_eq!(analysis.result.status, ValsiAnalysisStatus::Interrupted);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valsi_keeps_lexical_identity_and_source_before_dialect_expansion() {
        let dialect = DialectDefinition {
            cmavo_entries: vec![new!(CmavoDialectEntry::Expansion {
                source: "la'u".to_owned(),
                replacement: vec!["la'e".to_owned(), "di'u".to_owned()],
            })],
            features: std::collections::BTreeSet::new(),
        };
        let options = MorphologyOptions::default().with_dialect_definition(&dialect);
        let source_id = SourceId("test".to_owned());
        let single =
            analyze_valsi_with_options_and_source_id(" .la'u. ", &options, Some(source_id.clone()));
        assert!(single.result.is_valid());
        let word = single
            .result
            .word
            .as_ref()
            .and_then(ValsiUnit::plain_word)
            .expect("one word");
        assert_eq!(word.phonemes().as_str(), "la'u");
        assert_eq!(word.span().source_id.as_ref(), Some(&source_id));
        assert_eq!((word.span().byte_start, word.span().byte_end), (2, 6));

        let multiple = analyze_valsi_with_options("la'u do", &options);
        assert_eq!(multiple.result.status, ValsiAnalysisStatus::NotSingleWord);
        assert_eq!(
            multiple
                .result
                .words
                .iter()
                .map(|unit| unit
                    .plain_word()
                    .expect("written word")
                    .phonemes()
                    .into_string())
                .collect::<Vec<_>>(),
            ["la'u", "do"]
        );

        let warned = analyze_valsi(".siatl.");
        assert!(warned.result.is_valid());
        assert_eq!(warned.warnings.len(), 1);
        assert_eq!(
            warned.warnings[0].kind,
            MorphologyWarningKind::ExperimentalCgv
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cgv_relaxation_is_enabled_by_default_with_warning() {
        let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
            "la siatl.",
            &MorphologyOptions::default(),
            None,
        );
        let data = attempt.into_data();
        let words = data.result.expect("CgV relaxation should permit cmevla");

        assert_eq!(base_phonemes(&words[1]).as_deref(), Some("sĭatl"));
        assert_eq!(data.warnings.len(), 1);
        assert_eq!(
            data.warnings[0].kind,
            MorphologyWarningKind::ExperimentalCgv
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mz_relaxation_is_enabled_by_default_with_warning() {
        let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
            "la djeimz.",
            &MorphologyOptions::default(),
            None,
        );
        let data = attempt.into_data();
        let words = data.result.expect("MZ relaxation should permit cmevla");

        assert_eq!(base_phonemes(&words[1]).as_deref(), Some("djeĭmz"));
        assert_eq!(data.warnings.len(), 1);
        assert_eq!(data.warnings[0].kind, MorphologyWarningKind::ExperimentalMz);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn latin_breve_cmevla_surfaces_parse_as_single_words() {
        let cases = [
            ("la .djeĭmz.", "djeĭmz"),
            ("la .saĭmn.", "saĭmn"),
            ("la .eĭvn.", "eĭvn"),
            ("la .paŭlas.", "paŭlas"),
            ("la .nu,ĭórk.", "nu,ĭórk"),
        ];

        for (source, expected) in cases {
            let words = segment_words_with_modifiers(source).expect("valid morphology");
            assert_eq!(
                base_phonemes(&words[1]).as_deref(),
                Some(expected),
                "{source}"
            );
            assert_eq!(
                base_word(&words[1]).map(Word::kind),
                Some(WordKind::Cmevla),
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn latin_breve_is_warning_not_error_outside_glide_position() {
        let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
            "mĭ pŭ",
            &MorphologyOptions::default(),
            None,
        );
        let data = attempt.into_data();
        let words = data.result.expect("Latin breve marks should be optional");

        assert_eq!(base_phoneme_texts(&words), vec!["mi", "pu"]);
        assert_eq!(data.warnings.len(), 2);
        assert_eq!(data.warnings[0].kind, MorphologyWarningKind::BreveNotGlide);
        assert_eq!(data.warnings[0].char_start, 1);
        assert_eq!(data.warnings[0].char_end, 2);
        assert_eq!(data.warnings[0].text, "ĭ");
        assert_eq!(data.warnings[1].kind, MorphologyWarningKind::BreveNotGlide);
        assert_eq!(data.warnings[1].text, "ŭ");
    }

    mod breve {
        use super::*;
        use MorphologyWarningKind::{BreveNotGlide as Hint, ExperimentalCgv, ExperimentalMz};
        use WordKind::*;
        use std::ops::Range;

        #[requires(!source.is_empty())]
        #[ensures(true)]
        fn read(source: &str) -> MorphologySegmentAttempt {
            let opts = MorphologyOptions::default();
            let strict = segment_words_with_modifiers_with_options_and_source_id_attempt(
                source, &opts, None,
            );
            let recovered = segment_words_with_modifiers_recovered(source);
            let display =
                segment_words_for_display_with_options_and_source_id_attempt(source, &opts, None);
            assert_eq!(strict.warnings, recovered.warnings);
            assert_eq!(strict.warnings, display.warnings);
            match &strict.result {
                Ok(words) => {
                    assert_eq!(words, &recovered.words);
                    assert!(recovered.errors.is_empty());
                    assert_eq!(words, &display.result.as_ref().unwrap().words);
                }
                Err(error) => {
                    assert_eq!(recovered.errors.as_slice(), std::slice::from_ref(error));
                    assert_eq!(Some(error), display.result.as_ref().err());
                }
            }
            strict
        }

        #[requires(!source.is_empty())]
        #[ensures(true)]
        fn accepted(
            source: &str,
            expected: &[(WordKind, &str, Range<usize>)],
            warnings: &[(MorphologyWarningKind, Range<usize>)],
        ) {
            let attempt = read(source);
            let words = attempt.result.as_ref().unwrap();
            assert_eq!(words.len(), expected.len());
            for (word, (kind, text, span)) in words.iter().zip(expected) {
                let word = base_word(word).unwrap();
                assert_eq!(word.kind(), *kind);
                assert_eq!(word.span().char_start..word.span().char_end, *span);
                assert_eq!(word.phonemes().as_str(), text.replace('-', ""));
                if *kind == Lujvo {
                    assert!(
                        word.lujvo_parts()
                            .unwrap()
                            .iter()
                            .map(|p| p.phonemes().as_str())
                            .eq(text.split('-'))
                    );
                }
                if *kind == Gismu {
                    assert_eq!(
                        possible_short_rafsi_forms(&fold_lojban_diacritics(
                            word.phonemes().as_str()
                        )),
                        possible_short_rafsi_forms(if text == &"símlu" {
                            "simlu"
                        } else {
                            "namzi"
                        })
                    );
                }
            }
            assert_eq!(attempt.warnings.len(), warnings.len());
            for (warning, (kind, range)) in attempt.warnings.iter().zip(warnings) {
                assert_eq!(warning.kind, *kind);
                assert_eq!(warning.char_start..warning.char_end, *range);
                assert_eq!(
                    warning.text,
                    source
                        .chars()
                        .skip(range.start)
                        .take(range.len())
                        .collect::<String>()
                );
                let context = warning.context.as_ref().unwrap();
                let (word, _, span) = expected
                    .iter()
                    .find(|(_, _, span)| span.contains(&range.start))
                    .unwrap();
                assert_eq!(context.char_start..context.char_end, *span);
                assert_eq!(
                    context.kind,
                    match word {
                        Gismu => MorphologyContextKind::Gismu,
                        Lujvo => MorphologyContextKind::Lujvo,
                        Cmavo => MorphologyContextKind::Cmavo,
                        Cmevla => MorphologyContextKind::Cmevla,
                        Fuhivla => MorphologyContextKind::Fuhivla,
                    }
                );
            }
        }
        #[requires(!source.is_empty())]
        #[ensures(true)]
        fn rejected(
            source: &str,
            kind: MorphologyErrorKind,
            range: Range<usize>,
            context_kind: MorphologyContextKind,
            span: Range<usize>,
        ) {
            let attempt = read(source);
            assert!(attempt.warnings.is_empty());
            let error = attempt.result.as_ref().unwrap_err();
            assert_invalid_error(error, kind, range.start, range.end, Some(context_kind));
            let MorphologyError::Invalid {
                text,
                context: Some(ctx),
                ..
            } = error
            else {
                panic!()
            };
            assert_eq!(ctx.char_start..ctx.char_end, span);
            assert_eq!(
                *text,
                source
                    .chars()
                    .skip(range.start)
                    .take(range.len())
                    .collect::<String>()
            );
        }
        macro_rules! case {
            ($name:ident,$call:expr) => {
                #[test]
                #[requires(true)]
                #[ensures(true)]
                fn $name() {
                    $call
                }
            };
        }
        case!(plain, accepted("simlu", &[(Gismu, "símlu", 0..5)], &[]));
        case!(
            lower,
            accepted("sĭmlu", &[(Gismu, "símlu", 0..5)], &[(Hint, 1..2)])
        );
        case!(
            upper,
            accepted("sĬmlu", &[(Gismu, "símlu", 0..5)], &[(Hint, 1..2)])
        );
        case!(
            both,
            accepted("sĭmlŭ", &[(Gismu, "símlu", 0..5)], &[(Hint, 1..2)])
        );
        case!(
            decomposed,
            accepted("si\u{0306}mlu", &[(Gismu, "símlu", 0..6)], &[(Hint, 1..3)])
        );
        case!(
            acute,
            accepted("sĭ\u{0301}mlu", &[(Gismu, "símlu", 0..6)], &[(Hint, 1..3)])
        );
        case!(
            comma,
            accepted("s,ĭmlu", &[(Gismu, "símlu", 0..6)], &[(Hint, 2..3)])
        );
        case!(
            compound,
            accepted("brĭvla", &[(Lujvo, "brí-vla", 0..6)], &[(Hint, 2..3)])
        );
        case!(
            suffix,
            accepted(
                "mĭbrĭvla",
                &[(Cmavo, "mi", 0..2), (Lujvo, "brí-vla", 2..8)],
                &[(Hint, 1..2), (Hint, 4..5)]
            )
        );
        case!(
            borrowing,
            accepted("spagetĭ", &[(Fuhivla, "spagéti", 0..7)], &[(Hint, 6..7)])
        );
        case!(
            name,
            accepted(".mĭln.", &[(Cmevla, "miln", 1..5)], &[(Hint, 2..3)])
        );
        case!(
            particle,
            accepted("pŭ", &[(Cmavo, "pu", 0..2)], &[(Hint, 1..2)])
        );
        case!(
            required_i,
            rejected(
                ".mĭlйn.",
                MorphologyErrorKind::BreveNotGlide,
                4..5,
                MorphologyContextKind::Cmevla,
                1..6
            )
        );
        case!(
            required_j,
            rejected(
                ".mĭlјn.",
                MorphologyErrorKind::BreveNotGlide,
                4..5,
                MorphologyContextKind::Cmevla,
                1..6
            )
        );
        case!(
            glyph_i,
            rejected(
                ".mĭl\u{edaa}n.",
                MorphologyErrorKind::BreveNotGlide,
                4..5,
                MorphologyContextKind::Cmevla,
                1..6
            )
        );
        case!(
            glyph_u,
            rejected(
                ".mĭl\u{edab}n.",
                MorphologyErrorKind::BreveNotGlide,
                4..5,
                MorphologyContextKind::Cmevla,
                1..6
            )
        );
        case!(
            required_u,
            rejected(
                "sĭmlў",
                MorphologyErrorKind::BreveNotGlide,
                4..5,
                MorphologyContextKind::Fuhivla,
                0..5
            )
        );
        case!(
            composed_i,
            rejected(
                ".mĭlи\u{0306}n.",
                MorphologyErrorKind::BreveNotGlide,
                4..6,
                MorphologyContextKind::Cmevla,
                1..7
            )
        );
        case!(
            composed_u,
            rejected(
                "si\u{0306}mlу\u{0306}",
                MorphologyErrorKind::BreveNotGlide,
                5..7,
                MorphologyContextKind::Fuhivla,
                0..7
            )
        );
        case!(
            reverse_name,
            rejected(
                ".mйlĭn.",
                MorphologyErrorKind::BreveNotGlide,
                2..3,
                MorphologyContextKind::Cmevla,
                1..6
            )
        );
        case!(
            reverse_root,
            rejected(
                "sйmlŭ",
                MorphologyErrorKind::BreveNotGlide,
                1..2,
                MorphologyContextKind::Fuhivla,
                0..5
            )
        );
        case!(
            required_alone,
            rejected(
                ".milйn.",
                MorphologyErrorKind::BreveNotGlide,
                4..5,
                MorphologyContextKind::Cmevla,
                1..6
            )
        );
        case!(
            double_consonant,
            rejected(
                ".mĭlйnn.",
                MorphologyErrorKind::BreveNotGlide,
                4..5,
                MorphologyContextKind::Fuhivla,
                1..7
            )
        );
        case!(
            apostrophe,
            rejected(
                "sĭmlў'",
                MorphologyErrorKind::InvalidApostrophe,
                5..6,
                MorphologyContextKind::Fuhivla,
                0..6
            )
        );
        case!(
            mz,
            accepted(
                "namzĭ",
                &[(Gismu, "námzi", 0..5)],
                &[(ExperimentalMz, 2..4), (Hint, 4..5)]
            )
        );
        case!(
            cgv,
            accepted(
                "atkŭ,ĭla",
                &[(Fuhivla, "atkŭíla", 0..8)],
                &[(ExperimentalCgv, 2..6), (Hint, 5..6)]
            )
        );
        case!(onset, accepted("ĭ,a", &[(Cmavo, "ĭa", 0..3)], &[]));
        case!(falling, accepted("ca,ĭ", &[(Cmavo, "caĭ", 0..4)], &[]));
        case!(
            final_pair,
            accepted("múvgaŭ", &[(Lujvo, "múv-gaŭ", 0..6)], &[])
        );
        case!(
            repeated,
            accepted(
                "leĭismu",
                &[(Cmavo, "le", 0..2), (Fuhivla, "ĭísmu", 2..7)],
                &[]
            )
        );
        case!(
            adjacent,
            accepted("ĭĭ", &[(Cmavo, "ĭi", 0..2)], &[(Hint, 1..2)])
        );
        case!(
            boundary,
            accepted(
                "mĭйa",
                &[(Cmavo, "mi", 0..2), (Cmavo, "ĭa", 2..4)],
                &[(Hint, 1..2)]
            )
        );
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn pronunciation_syllables_allow_y_nuclei_and_native_clusters() {
        let cases = [
            ("jetcybolxáda", vec!["je", "tcy", "bol", "xá", "da"]),
            ("bolxáda", vec!["bol", "xá", "da"]),
            ("dikyjvo", vec!["di", "ky", "jvo"]),
            ("díkyjvo", vec!["dí", "ky", "jvo"]),
            ("cidjrspageti", vec!["cid", "jr", "spa", "ge", "ti"]),
            ("krĭófla", vec!["krĭó", "fla"]),
            ("trĭárko", vec!["trĭár", "ko"]),
        ];

        for (source, expected) in cases {
            assert_eq!(
                pronunciation_syllables_for_test(source),
                expected,
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valsi_analysis_classifies_lujvo_with_parts() {
        let analysis = analyze_valsi("jetcybolxada");

        assert!(matches!(analysis.result.status, ValsiAnalysisStatus::Valid));
        let word = analysis
            .result
            .classification
            .as_ref()
            .and_then(ValsiClassification::plain_word)
            .expect("valid analysis has classification");
        assert_eq!(word.category, WordKind::Lujvo);
        assert_eq!(word.phonemes.as_str(), "jetcybolxáda");
        assert_eq!(word.split.as_deref(), Some("jetc-y-bolxáda"));
        assert_eq!(
            word.parts
                .iter()
                .map(|part| part.text.as_str())
                .collect::<Vec<_>>(),
            vec!["jetc", "y", "bolxáda"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valsi_analysis_reports_invalid_and_not_single_word() {
        let invalid = analyze_valsi("aa");
        assert!(matches!(
            invalid.result.status,
            ValsiAnalysisStatus::Invalid
        ));
        assert!(invalid.result.error.is_some());

        let multiple = analyze_valsi("coibroda");
        assert!(matches!(
            multiple.result.status,
            ValsiAnalysisStatus::NotSingleWord
        ));
        assert_eq!(multiple.result.words.len(), 2);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valsi_analysis_reports_exact_stage_3_forms() {
        let plain = PhonemeRenderOptions {
            mark_stress: StressMark::None,
            mark_glides: GlideMark::None,
        };
        let stage_splits = |input: &str| -> Vec<String> {
            let analysis = analyze_valsi(input);
            assert_eq!(
                analysis.result.status,
                ValsiAnalysisStatus::Valid,
                "{input}: {:?}",
                analysis.result.error
            );
            let word = analysis
                .result
                .classification
                .as_ref()
                .and_then(ValsiClassification::plain_word)
                .unwrap_or_else(|| panic!("{input}: expected plain word classification"));
            assert_eq!(word.category, WordKind::Fuhivla, "{input}");
            word.stage
                .as_ref()
                .map(|form| {
                    form.splits
                        .iter()
                        .map(|split| split.render(plain))
                        .collect()
                })
                .unwrap_or_default()
        };

        let positive_cases: &[(&str, &[&str])] = &[
            ("cidjrspageti", &["cidj-r-spageti"]),
            ("djarspageti", &["dja-r-spageti"]),
            ("saskrku'arka", &["sask-r-ku'arka"]),
            ("tricrxaceru", &["tric-r-xaceru"]),
            ("ricrxaceru", &["ric-r-xaceru"]),
            ("saktrxaceru", &["sakt-r-xaceru"]),
            ("cirlrbri", &["cirl-r-bri"]),
            ("sincrkobra", &["sinc-r-kobra"]),
            ("lerfrdjamo", &["lerf-r-djamo"]),
            ("lerldjamo", &["ler-l-djamo"]),
            ("bangrblgari'a", &["bang-r-blgari'a"]),
            ("gugdrblgari'a", &["gugd-r-blgari'a"]),
            ("bangrkore'a", &["bang-r-kore'a"]),
            ("kulnrblgari'a", &["kul-n-rblgari'a", "kuln-r-blgari'a"]),
            ("kulnrkore'a", &["kul-n-rkore'a", "kuln-r-kore'a"]),
            ("cmacrntegrale", &["cmac-r-ntegrale"]),
            ("cidjrkatulu", &["cidj-r-katulu"]),
            ("cmacrnintegrale", &["cmac-r-nintegrale"]),
            ("dinjrnintegrale", &["dinj-r-nintegrale"]),
            ("tarmrnintegrale", &["tarm-r-nintegrale"]),
            ("lerntamo", &["ler-n-tamo"]),
            ("ricnramo", &["ric-n-ramo"]),
            ("lerlnamo", &["ler-l-namo"]),
            ("banlramo", &["ban-l-ramo"]),
            ("lerltcamo", &["ler-l-tcamo"]),
            ("lerltsamo", &["ler-l-tsamo"]),
            ("lerldzamo", &["ler-l-dzamo"]),
            ("cidrntama", &["cid-r-ntama", "cidr-n-tama"]),
            // CLL 4.46-4.56 with commas as printed.
            ("cid,jr,spageti", &["cidj-r-spageti"]),
            ("djar,spageti", &["dja-r-spageti"]),
            ("tri,cr,xaceru", &["tric-r-xaceru"]),
            ("ri,cr,xaceru", &["ric-r-xaceru"]),
            ("cir,lr,bri", &["cirl-r-bri"]),
            ("sin,cr,kobra", &["sinc-r-kobra"]),
            ("sas,kr,ku'arka", &["sask-r-ku'arka"]),
            ("ler,fr,djamo", &["lerf-r-djamo"]),
            ("le,rl,djamo", &["ler-l-djamo"]),
            ("ban,gr,blgari'a", &["bang-r-blgari'a"]),
            ("kul,nr,blgari'a", &["kul-n-rblgari'a", "kuln-r-blgari'a"]),
            ("gug,dr,blgari'a", &["gugd-r-blgari'a"]),
        ];
        for &(input, expected) in positive_cases {
            let expected: Vec<String> = expected.iter().map(|&s| s.to_owned()).collect();
            assert_eq!(stage_splits(input), expected, "{input}");
        }

        // Default marks preserve stress on classifier (`cirlrbri`) or rest (`le,rl,djamo`).
        let cirlrbri = analyze_valsi("cirlrbri");
        let cirlrbri_word = cirlrbri
            .result
            .classification
            .as_ref()
            .and_then(ValsiClassification::plain_word)
            .expect("plain word");
        let cirlrbri_form = cirlrbri_word.stage.as_ref().expect("stage-3 form");
        assert_eq!(
            cirlrbri_form.splits[0].render(PhonemeRenderOptions::default()),
            "círl-r-bri"
        );

        let absent_cases = [
            "riclkobra",
            "ricnkobra",
            "lerltamo",
            "kanria",
            "cidjrxia",
            "cidjrkamzi",
            "baurspageti",
            "ba'irspageti",
            "cimzrspageti",
            "spageti",
            "ku'arka",
            ".integrale",
            "slinkuui",
            "spraile",
            "ro'i'inre'o",
            "tarmkani",
            "tabdmkani",
        ];
        for input in absent_cases {
            assert!(stage_splits(input).is_empty(), "{input}");
        }

        let invalid_cases = [
            "cidjrktulu",
            "lerndjamo",
            "slinku'i",
            "tcalfe",
            "ktraile",
            "trkaile",
            "ctckrana",
            "tabdmlani",
            "barkfa",
            "me la'o ly. spaghetti .ly.",
            "bri",
        ];
        for input in invalid_cases {
            let analysis = analyze_valsi(input);
            assert_eq!(
                analysis.result.status,
                ValsiAnalysisStatus::Invalid,
                "{input}"
            );
            assert!(analysis.result.classification.is_none(), "{input}");
        }

        for input in ["me la .spagetis.", "xaceru"] {
            let analysis = analyze_valsi(input);
            assert_eq!(
                analysis.result.status,
                ValsiAnalysisStatus::NotSingleWord,
                "{input}"
            );
            assert!(analysis.result.words.len() > 1, "{input}");
        }

        for input in ["kobra", "djamo"] {
            let analysis = analyze_valsi(input);
            let word = analysis
                .result
                .classification
                .as_ref()
                .and_then(ValsiClassification::plain_word)
                .expect("plain word");
            assert_eq!(word.category, WordKind::Gismu, "{input}");
            assert!(word.stage.is_none(), "{input}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stage_3_form_serde_round_trips_and_rejects_inconsistent_shapes() {
        for input in ["le,rl,djamo", "kulnrkore'a", "spageti"] {
            let analysis = analyze_valsi(input);
            let word = analysis
                .result
                .classification
                .as_ref()
                .and_then(ValsiClassification::plain_word)
                .expect("plain word");
            let json = serde_json::to_string(word).expect("serialize classification");
            let decoded: PlainWordClassification =
                serde_json::from_str(&json).expect("deserialize classification");
            assert_eq!(&decoded, word, "{input}");
        }

        let single = analyze_valsi("le,rl,djamo");
        let single_word = single
            .result
            .classification
            .as_ref()
            .and_then(ValsiClassification::plain_word)
            .expect("plain word");
        assert_eq!(
            serde_json::to_value(&single_word.stage).expect("serialize stage"),
            serde_json::json!({
                "stage-3-form": [{"classifier": "ler", "hyphen": "l", "rest": "djámo"}]
            })
        );

        let invalid_json_cases = [
            // Non-fu'ivla with a stage-3 form.
            r#"{"category":"gismu","phonemes":"kláma","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"ler","hyphen":"l","rest":"djámo"}]}}"#,
            // Empty split list.
            r#"{"category":"fu'ivla","phonemes":"lerldjámo","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[]}}"#,
            // More than two splits.
            r#"{"category":"fu'ivla","phonemes":"kulnrkoré'a","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"kul","hyphen":"n","rest":"rkoré'a"},{"classifier":"kuln","hyphen":"r","rest":"koré'a"},{"classifier":"cidj","hyphen":"r","rest":"spagéti"}]}}"#,
            // Non-increasing classifier lengths (4 before 3).
            r#"{"category":"fu'ivla","phonemes":"kulnrkoré'a","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"kuln","hyphen":"r","rest":"koré'a"},{"classifier":"kul","hyphen":"n","rest":"rkoré'a"}]}}"#,
            // Equal classifier lengths (3 and 3).
            r#"{"category":"fu'ivla","phonemes":"lerldjámo","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"ler","hyphen":"l","rest":"djámo"},{"classifier":"ler","hyphen":"l","rest":"djámo"}]}}"#,
            // Vowel-initial rest.
            r#"{"category":"fu'ivla","phonemes":"cidjragéti","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"cidj","hyphen":"r","rest":"agéti"}]}}"#,
            // Invalid hyphen enum value.
            r#"{"category":"fu'ivla","phonemes":"lerldjámo","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"ler","hyphen":"y","rest":"djámo"}]}}"#,
            // Wrong hyphen for boundary.
            r#"{"category":"fu'ivla","phonemes":"ricnkóbra","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"ric","hyphen":"n","rest":"kóbra"}]}}"#,
            // Wrong hyphen for r + t (not tc/ts).
            r#"{"category":"fu'ivla","phonemes":"lerltámo","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"ler","hyphen":"l","rest":"támo"}]}}"#,
            // CVV classifier rejected.
            r#"{"category":"fu'ivla","phonemes":"baurspagéti","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"bau","hyphen":"r","rest":"spagéti"}]}}"#,
            // CV'V classifier rejected.
            r#"{"category":"fu'ivla","phonemes":"ku'árka","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"ku'a","hyphen":"r","rest":"ka"}]}}"#,
            // Forbidden pair in CVCC classifier rejected.
            r#"{"category":"fu'ivla","phonemes":"cimzrspagéti","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"cimz","hyphen":"r","rest":"spagéti"}]}}"#,
            // Comma inside classifier rejected.
            r#"{"category":"fu'ivla","phonemes":"lerldjámo","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"le,r","hyphen":"l","rest":"djámo"}]}}"#,
        ];
        for json in invalid_json_cases {
            serde_json::from_str::<PlainWordClassification>(json)
                .expect_err(&format!("invalid classification must be rejected: {json}"));
        }

        #[cfg(feature = "expensive_contracts")]
        {
            // Concatenation does not match phonemes.
            serde_json::from_str::<PlainWordClassification>(
                r#"{"category":"fu'ivla","phonemes":"spagéti","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"ler","hyphen":"l","rest":"djámo"}]}}"#,
            )
            .expect_err("concatenation mismatch must be rejected under expensive_contracts");
            // Incomplete match set (missing second split).
            serde_json::from_str::<PlainWordClassification>(
                r#"{"category":"fu'ivla","phonemes":"kulnrkoré'a","selmaho":null,"split":null,"parts":[],"stage":{"stage-3-form":[{"classifier":"kul","hyphen":"n","rest":"rkoré'a"}]}}"#,
            )
            .expect_err("incomplete split list must be rejected under expensive_contracts");
            // Missing stage-3 form when word matches.
            serde_json::from_str::<PlainWordClassification>(
                r#"{"category":"fu'ivla","phonemes":"cidjrspagéti","selmaho":null,"split":null,"parts":[],"stage":null}"#,
            )
            .expect_err("absent stage on stage-3 form must be rejected under expensive_contracts");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn pronunciation_syllables_cover_long_dictionary_clusters() {
        let cases = [
            ("cipnrstrígi", vec!["cip", "nr", "strí", "gi"]),
            ("cabrspréso", vec!["ca", "br", "spré", "so"]),
            ("bolstropfédo", vec!["bol", "strop", "fé", "do"]),
            ("ciskrpeŭédji", vec!["cis", "kr", "pe", "ŭé", "dji"]),
            ("bangrsfe'énska", vec!["ban", "gr", "sfe", "'én", "ska"]),
        ];

        for (source, expected) in cases {
            assert_eq!(
                pronunciation_syllables_for_test(source),
                expected,
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_rejects_invalid_three_consonant_onsets() {
        segment_words_with_modifiers("actla").expect_err("ctl is not a valid syllable onset");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_does_not_insert_implicit_y() {
        segment_words_with_modifiers("refgau").expect_err("fg must not be repaired with y");
        segment_words_with_modifiers("refygau").expect("explicit y hyphen remains valid");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_accepts_fuhivla_rafsi_inside_lujvo() {
        let words = segment_words_with_modifiers("tci'ilykemcantutra")
            .expect("camxes-std accepts fuhivla rafsi before ordinary lujvo rafsi");

        assert_eq!(base_phoneme_texts(&words), vec!["tci'ilykemcantútra"]);
        assert_eq!(base_word(&words[0]).map(Word::kind), Some(WordKind::Lujvo));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valsi_analysis_names_fuivla_rafsi() {
        for (lujvo, stem) in [("ierxydatsi'o", "ierx"), ("tci'ilykemcantutra", "tci'il")] {
            assert!(is_fuhivla_rafsi_stem(stem));
            let analysis = analyze_valsi(lujvo);
            let word = analysis
                .result
                .classification
                .as_ref()
                .and_then(ValsiClassification::plain_word)
                .expect("plain word classification");
            assert_eq!(canonicalize_text(&word.parts[0].text), stem);
            assert_eq!(
                word.parts[0].rafsi_kind,
                Some(ValsiLujvoRafsiKind::FuhivlaRafsi)
            );
        }
        assert!(!is_fuhivla_rafsi_stem("spaget"));
        // A full fu'ivla before `'y` keeps its class when its last syllable
        // carries the stress mark.
        for (lujvo, unstressed) in [
            ("splurtakni'yxau", "splurtakni'yxamgu"),
            ("actce'ybau", "actce'ybatci"),
        ] {
            let kinds = [lujvo, unstressed].map(|text| {
                analyze_valsi(text)
                    .result
                    .classification
                    .as_ref()
                    .and_then(ValsiClassification::plain_word)
                    .expect("plain word classification")
                    .parts[0]
                    .rafsi_kind
            });
            assert_ne!(kinds[0], Some(ValsiLujvoRafsiKind::Unknown), "{lujvo}");
            assert_eq!(kinds[0], kinds[1], "{lujvo}");
        }
        // A vowel-final part before `'y` is a fu'ivla rafsi: the full form of a
        // fu'ivla, or the short form of one whose final vowel follows an
        // apostrophe or a glide (CLL 4.16). `kla'y` stays an ordinary rafsi.
        for (lujvo, expected) in [
            ("actce'ybau", ValsiLujvoRafsiKind::FuhivlaRafsi),
            ("spageti'ykukte", ValsiLujvoRafsiKind::FuhivlaRafsi),
            ("adzau'ybau", ValsiLujvoRafsiKind::FuhivlaRafsi),
            ("adzybau", ValsiLujvoRafsiKind::FuhivlaRafsi),
        ] {
            let kind = analyze_valsi(lujvo)
                .result
                .classification
                .as_ref()
                .and_then(ValsiClassification::plain_word)
                .expect("plain word classification")
                .parts[0]
                .rafsi_kind;
            assert_eq!(kind, Some(expected), "{lujvo}");
        }
        // The kind covers short forms and full forms, so its JSON name is
        // `fuhivla-rafsi`.
        assert_eq!(
            serde_json::to_value(ValsiLujvoRafsiKind::FuhivlaRafsi).unwrap(),
            serde_json::json!("fuhivla-rafsi")
        );
        assert_eq!(
            ValsiLujvoRafsiKind::FuhivlaRafsi.variant_name(),
            "FUIVLARAFSI"
        );
        assert!(is_fuhivla_rafsi_form("actce"));
        assert!(is_fuhivla_rafsi_form("ierx"));
        assert!(!is_fuhivla_rafsi_form("kla"));
        assert!(!is_fuhivla_rafsi_form("klama"));
        // A string of ordinary rafsi before `y` or `'y` is not a fu'ivla
        // rafsi, as on main. The classifiers read canonical letters, so marked
        // text gets the same answer.
        for (lujvo, part, kind) in [
            ("velski'y'esku", 0, ValsiLujvoRafsiKind::Extended),
            ("jbobau'ybra", 0, ValsiLujvoRafsiKind::Extended),
            ("jbokla'ybangu", 0, ValsiLujvoRafsiKind::Extended),
            (
                "facyborselkaizilkanpyborselkaimau'yraunzu",
                8,
                ValsiLujvoRafsiKind::Extended,
            ),
        ] {
            let word = analyze_valsi(lujvo);
            let word = word
                .result
                .classification
                .as_ref()
                .and_then(ValsiClassification::plain_word)
                .expect("plain word classification");
            assert_eq!(word.parts[part].rafsi_kind, Some(kind), "{lujvo}");
        }
        for (marked, plain) in [("jbobáŭ", "jbobau"), ("ĭérx", "ierx"), ("áctce", "actce")] {
            assert_eq!(
                is_fuhivla_rafsi_form(marked),
                is_fuhivla_rafsi_form(plain),
                "{marked}"
            );
            assert_eq!(
                is_fuhivla_rafsi_stem(marked),
                is_fuhivla_rafsi_stem(plain),
                "{marked}"
            );
        }
        assert!(!is_fuhivla_rafsi_form("jbobau"));
        assert!(!is_fuhivla_rafsi_form("velski"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bare_rafsi_parser_accepts_every_segmenter_rafsi_class() {
        for (text, expected_kind) in [
            ("lob", ValsiLujvoRafsiKind::Cvc),
            ("jbo", ValsiLujvoRafsiKind::Ccv),
            ("gau", ValsiLujvoRafsiKind::Cvv),
            ("gism", ValsiLujvoRafsiKind::Long),
            ("gismu", ValsiLujvoRafsiKind::Gismu),
            ("spageti", ValsiLujvoRafsiKind::Fuhivla),
            ("tci'ily", ValsiLujvoRafsiKind::Cultural),
            ("lobklama", ValsiLujvoRafsiKind::Extended),
        ] {
            assert_eq!(segment::classify_lujvo_rafsi(text), expected_kind, "{text}");
            assert!(
                matches!(LujvoPart::parse_bare_rafsi(text), Ok(LujvoPart::Rafsi(_))),
                "{text}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn apostrophe_after_y_needs_a_following_nucleus() {
        assert!(
            matches!(
                LujvoPart::parse_bare_rafsi("tady'"),
                Err(LujvoFragmentError::InvalidRafsi)
            ),
            "tady'"
        );
        let label_spans = |source: &str| {
            let error = segment_words_with_modifiers(source).expect_err(source);
            let diagnostic = error.to_diagnostic(None, source).expect(source);
            diagnostic
                .labels
                .iter()
                .map(|label| (label.primary, label.span.char_start, label.span.char_end))
                .collect::<Vec<_>>()
        };
        // The primary mark is the apostrophe. The secondary mark is the tail `'kla`.
        assert_eq!(label_spans("bródatady'kla"), label_spans("bródatabu'kla"));
        assert_eq!(
            label_spans("bródatady'kla"),
            vec![(true, 9, 10), (false, 9, 13)]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bare_rafsi_parser_accepts_consonant_final_fuhivla_stems() {
        for text in ["spaget", "kulnrfars", "akt"] {
            assert_eq!(
                segment::classify_lujvo_rafsi(text),
                ValsiLujvoRafsiKind::Unknown,
                "{text} exercises the fu'ivla-stem predicate rather than a known standalone class"
            );
            assert!(
                matches!(LujvoPart::parse_bare_rafsi(text), Ok(LujvoPart::Rafsi(_))),
                "{text}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn comma_in_a_rafsi_or_hyphen_matches_the_comma_free_form() {
        for (with_comma, without_comma) in [
            ("zba,iklam", "zbaiklam"),
            ("zba,iklama", "zbaiklama"),
            ("spag,et", "spaget"),
            ("b,ro", "bro"),
        ] {
            assert_eq!(
                LujvoPart::parse_bare_rafsi(with_comma),
                LujvoPart::parse_bare_rafsi(without_comma),
                "{with_comma}"
            );
            assert_eq!(
                segment::classify_lujvo_rafsi(with_comma),
                segment::classify_lujvo_rafsi(without_comma),
                "{with_comma}"
            );
        }
        assert_eq!(
            LujvoPart::parse_bare_rafsi("zbaiklam"),
            Err(LujvoFragmentError::InvalidRafsi)
        );
        assert_eq!(
            LujvoPart::parse_bare_rafsi("zbaiklama"),
            Err(LujvoFragmentError::InvalidRafsi)
        );
        assert!(matches!(
            LujvoPart::parse_bare_rafsi("spaget"),
            Ok(LujvoPart::Rafsi(_))
        ));
        assert!(matches!(
            LujvoPart::parse_bare_rafsi("bro"),
            Ok(LujvoPart::Rafsi(_))
        ));
        assert_eq!(
            LujvoPart::parse_bonding_hyphen("',y"),
            LujvoPart::parse_bonding_hyphen("'y")
        );
        assert!(matches!(
            LujvoPart::parse_bonding_hyphen("'y"),
            Ok(LujvoPart::Hyphen(_))
        ));
        assert_eq!(
            segment::fuhivla_stage_3_form("spag,eti"),
            segment::fuhivla_stage_3_form("spageti")
        );
        assert_eq!(
            segment::fuhivla_stage_3_form("le,rl,djámo"),
            segment::fuhivla_stage_3_form("lerldjámo")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_accepts_pathological_long_lujvo() {
        let cases = [
            "zgikemfi'inalka'esefsysajyke'ejvekemsefsyda'atoiflike'ejvejagborkemjilryjvesefsyborxenze'a",
            "jbojevysofkemsuzgugje'ake'eborkemfaipaltrusi'oke'ekemgubyseltru",
            "tci'ilykemcantutra",
        ];

        for source in cases {
            let words = segment_words_with_modifiers(source)
                .unwrap_or_else(|error| panic!("{source} should parse as lujvo: {error:?}"));
            let word = base_word(&words[0]).expect("base word");

            assert_eq!(words.len(), 1, "{source}");
            assert_eq!(word.kind(), WordKind::Lujvo, "{source}");
            assert!(
                word.lujvo_parts().is_some_and(|parts| parts.len() > 1),
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_slinkuhi_examples_remain_invalid() {
        // `jbaugri` is still `slinkuhi <- !rafsi_string consonant rafsi_string`.
        // `xlaglymlu` starts with the stressed y-less rafsi `xla`.
        // The tail is not a short final rafsi, and `!rafsi_string` fails.
        // Camxes rejects both as foreign words.
        let slinkuhi = segment_words_with_modifiers("jbaugri");
        assert!(
            matches!(
                &slinkuhi,
                Err(MorphologyError::Invalid {
                    kind: MorphologyErrorKind::Slinkuhi,
                    ..
                })
            ),
            "jbaugri: {slinkuhi:?}"
        );

        let rafsi_prefix = segment_words_with_modifiers("xlaglymlu");
        assert!(
            matches!(
                &rafsi_prefix,
                Err(MorphologyError::Invalid {
                    kind: MorphologyErrorKind::InvalidLujvo,
                    ..
                })
            ),
            "xlaglymlu: {rafsi_prefix:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn pronunciation_syllables_match_updated_jvot3_clusters() {
        let cases = [
            (
                "arnonkrtcerimola",
                vec!["ar", "non", "kr", "tce", "ri", "mo", "la"],
            ),
            ("bangrtcosena", vec!["ban", "gr", "tco", "se", "na"]),
            ("dansrdja'aza", vec!["dan", "sr", "dja", "'a", "za"]),
            ("nanbrtcuro", vec!["nan", "br", "tcu", "ro"]),
            ("mutcmle", vec!["mut", "cmle"]),
        ];

        for (source, expected) in cases {
            segment_words_with_modifiers(source).unwrap_or_else(|error| {
                panic!("{source} should parse after updated onset rules: {error:?}")
            });
            assert_eq!(
                pronunciation_syllables_for_test(source),
                expected,
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn latin_breve_in_glide_position_does_not_warn() {
        let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
            "faŭ la .saĭmn.",
            &MorphologyOptions::default(),
            None,
        );
        let data = attempt.into_data();
        let words = data.result.expect("valid morphology");

        assert_eq!(base_phonemes(&words[0]).as_deref(), Some("faŭ"));
        assert_eq!(base_phonemes(&words[2]).as_deref(), Some("saĭmn"));
        assert!(
            data.warnings
                .iter()
                .all(|warning| warning.kind != MorphologyWarningKind::BreveNotGlide)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn latin_breve_final_diphthong_stays_with_stressed_brivla() {
        let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
            "ko múvgaŭ ti",
            &MorphologyOptions::default(),
            None,
        );
        let data = attempt.into_data();
        let words = data.result.expect("valid morphology");

        assert_eq!(base_phoneme_texts(&words), vec!["ko", "múvgaŭ", "ti"]);
        assert_eq!(base_word(&words[1]).map(Word::kind), Some(WordKind::Lujvo));
        assert!(
            data.warnings
                .iter()
                .all(|warning| warning.kind != MorphologyWarningKind::BreveNotGlide)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn latin_breve_final_diphthong_counts_as_one_stress_nucleus() {
        for source in ["citkakei", "citkákeĭ"] {
            let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
                source,
                &MorphologyOptions::default(),
                None,
            );
            let data = attempt.into_data();
            let words = data.result.expect("valid morphology");

            assert_eq!(base_phoneme_texts(&words), vec!["citkákeĭ"], "{source}");
            assert_eq!(
                base_word(&words[0]).map(Word::kind),
                Some(WordKind::Fuhivla),
                "{source}"
            );
            assert!(
                data.warnings
                    .iter()
                    .all(|warning| warning.kind != MorphologyWarningKind::BreveNotGlide),
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_error_kind_codes_are_stable() {
        let cases = [
            (
                MorphologyErrorKind::InvalidCharacter,
                "morphology.invalid-character",
                "invalid character in Lojban word",
            ),
            (
                MorphologyErrorKind::ExpectedWord,
                "morphology.expected-word",
                "expected Lojban word",
            ),
            (
                MorphologyErrorKind::UnrecognizedWord,
                "morphology.unrecognized-word",
                "word is not a valid Lojban word",
            ),
            (
                MorphologyErrorKind::InvalidApostrophe,
                "morphology.invalid-apostrophe",
                "apostrophe is only allowed between vowels",
            ),
            (
                MorphologyErrorKind::GeminatedConsonant,
                "morphology.geminated-consonant",
                "geminated consonants are not allowed",
            ),
            (
                MorphologyErrorKind::VoicingMismatch,
                "morphology.voicing-mismatch",
                "adjacent consonants must agree in voicing",
            ),
            (
                MorphologyErrorKind::ForbiddenConsonantPair,
                "morphology.forbidden-consonant-pair",
                "forbidden consonant pair",
            ),
            (
                MorphologyErrorKind::ForbiddenConsonantTriple,
                "morphology.forbidden-consonant-triple",
                "forbidden consonant triple",
            ),
            (
                MorphologyErrorKind::VowelHiatus,
                "morphology.vowel-hiatus",
                "vowels in hiatus are not allowed",
            ),
            (
                MorphologyErrorKind::YHiatus,
                "morphology.y-hiatus",
                "y cannot be followed by a non-y vowel nucleus",
            ),
            (
                MorphologyErrorKind::BreveNotGlide,
                "morphology.breve-not-glide",
                "breve-marked vowel is not in a glide position",
            ),
            (
                MorphologyErrorKind::DigitApostrophe,
                "morphology.digit-apostrophe",
                "digit cannot be followed by apostrophe",
            ),
            (
                MorphologyErrorKind::DigitVowel,
                "morphology.digit-vowel",
                "digit cannot be followed by a vowel",
            ),
            (
                MorphologyErrorKind::Slinkuhi,
                "morphology.slinkuhi",
                "slinku'i form is not a valid word",
            ),
            (
                MorphologyErrorKind::InvalidLujvo,
                "morphology.invalid-lujvo",
                "invalid lujvo decomposition",
            ),
            (
                MorphologyErrorKind::IncompleteLujvo,
                "morphology.incomplete-lujvo",
                "incomplete lujvo",
            ),
            (
                MorphologyErrorKind::InvalidQuoteMarker,
                "morphology.invalid-quote-marker",
                "quote marker must be a single word",
            ),
            (
                MorphologyErrorKind::InvalidZoiDelimiter,
                "morphology.invalid-zoi-delimiter",
                "ZOI delimiter must be a single non-y word",
            ),
        ];

        for (kind, code, message) in cases {
            assert_eq!(kind.code(), code);
            assert_eq!(kind.message(), message);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_warning_kind_codes_are_stable() {
        let cases = [
            (
                MorphologyWarningKind::ExperimentalCgv,
                "morphology.warning.experimental-cgv",
                "experimental morphology: consonant-glide-vowel sequence",
            ),
            (
                MorphologyWarningKind::ExperimentalMz,
                "morphology.warning.experimental-mz",
                "experimental morphology: MZ consonant pair",
            ),
            (
                MorphologyWarningKind::BreveNotGlide,
                "morphology.warning.breve-not-glide",
                "breve-marked vowel is not in a glide position",
            ),
            (
                MorphologyWarningKind::IgnoredCharacters,
                "morphology.advice.ignored-characters",
                "non-Lojban characters ignored",
            ),
        ];

        for (kind, code, message) in cases {
            assert_eq!(kind.code(), code);
            assert_eq!(kind.message(), message);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_diagnostic_uses_precise_vowel_hiatus_span() {
        let error = segment_words_with_modifiers("aa").expect_err("vowel hiatus must fail");
        let diagnostic = error
            .to_diagnostic(None, "aa")
            .expect("parser error offsets belong to the source");

        assert_eq!(diagnostic.code, "morphology.vowel-hiatus");
        let label = diagnostic.primary_label();
        assert_eq!(label.span.byte_start, 0);
        assert_eq!(label.span.byte_end, 2);
        assert_eq!(label.span.char_start, 0);
        assert_eq!(label.span.char_end, 2);
        assert_eq!(label.message, "vowels in hiatus are not allowed");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_diagnostic_maps_non_ascii_source_span() {
        let source = "éa";
        let error = segment_words_with_modifiers(source).expect_err("vowel hiatus must fail");
        let diagnostic = error
            .to_diagnostic(None, source)
            .expect("parser error offsets belong to the source");

        assert_eq!(diagnostic.code, "morphology.vowel-hiatus");
        let label = diagnostic.primary_label();
        assert_eq!(label.span.byte_start, 0);
        assert_eq!(label.span.byte_end, 3);
        assert_eq!(label.span.char_start, 0);
        assert_eq!(label.span.char_end, 2);
        assert!(diagnostic.styled_notes.iter().any(|note| {
            note.segments
                .iter()
                .any(|segment| segment.text.contains("adjacent vowel nuclei"))
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_diagnostic_conversion_rejects_foreign_offsets() {
        let invalid = MorphologyError::Invalid {
            kind: MorphologyErrorKind::InvalidCharacter,
            char_start: 1,
            char_end: 0,
            text: String::new(),
            context: None,
            detail: None,
        };
        assert!(invalid.to_diagnostic(None, "é").is_err());

        let out_of_bounds = MorphologyError::UnterminatedZoiQuote {
            char_offset: 2,
            delimiter: "gy".to_owned(),
            context: None,
        };
        assert!(out_of_bounds.to_diagnostic(None, "é").is_err());

        let warning = MorphologyWarning::new(
            MorphologyWarningKind::ExperimentalCgv,
            1,
            2,
            "x".to_owned(),
            None,
        );
        assert!(
            warning
                .to_indexed_diagnostic(None, &IndexedSource::borrowed("é"))
                .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_warning_diagnostic_maps_comma_crossing_cgv_span() {
        let source = "melxi,or.";
        let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
            source,
            &MorphologyOptions::default(),
            None,
        );
        let data = attempt.into_data();
        data.result.expect("CgV relaxation should parse");
        assert_eq!(data.warnings.len(), 1);
        let diagnostic = data.warnings[0]
            .to_indexed_diagnostic(None, &IndexedSource::borrowed(source))
            .expect("parser warning offsets belong to the source");

        assert_eq!(diagnostic.code, "morphology.warning.experimental-cgv");
        let label = diagnostic.primary_label();
        assert_eq!(label.span.char_start, 3);
        assert_eq!(label.span.char_end, 7);
        assert_eq!(&source[label.span.byte_start..label.span.byte_end], "xi,o");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_warning_diagnostic_maps_comma_crossing_mz_span() {
        let source = "nam,zi";
        let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
            source,
            &MorphologyOptions::default(),
            None,
        );
        let data = attempt.into_data();
        data.result.expect("MZ relaxation should parse");
        assert_eq!(data.warnings.len(), 1);
        let diagnostic = data.warnings[0]
            .to_indexed_diagnostic(None, &IndexedSource::borrowed(source))
            .expect("parser warning offsets belong to the source");

        assert_eq!(diagnostic.code, "morphology.warning.experimental-mz");
        let label = diagnostic.primary_label();
        assert_eq!(label.span.char_start, 2);
        assert_eq!(label.span.char_end, 5);
        assert_eq!(&source[label.span.byte_start..label.span.byte_end], "m,z");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_comma_inside_a_falling_diphthong_does_not_create_hiatus() {
        // The PEG spells every vowel as `comma* [aA]` and so on, so a comma
        // between the halves of a falling diphthong marks a syllable boundary
        // for the reader without breaking the diphthong. `zo,is.` is a cmevla,
        // exactly as `zoi,s.` and `zois.` are; only the pronunciation the
        // writer indicates differs. `la zo,is.` names a horse in the
        // chrestomathy's Terry story.
        for source in ["zo,is.", "zoi,s.", "zois.", "ka,is.", "sa,u."] {
            let words = segment_words_with_modifiers(source)
                .unwrap_or_else(|error| panic!("`{source}` should segment: {error}"));
            assert_eq!(words.len(), 1, "`{source}` is one word");
        }
        assert_eq!(
            base_phoneme_texts(&segment_words_with_modifiers("zo,is.").unwrap()),
            vec!["zo,ĭs"]
        );

        // A comma still cannot break a rising glide, and two `i`s after the
        // first vowel are still not a diphthong.
        assert_eq!(
            base_phoneme_texts(&segment_words_with_modifiers("me,iin.").unwrap()),
            vec!["me,ĭin"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_resyncs_at_whitespace() {
        let source = "mi @@@ do";
        let strict_error = segment_words_with_modifiers(source).expect_err("strict API fails");
        let recovered = segment_words_with_modifiers_recovered(source);

        assert_eq!(base_phoneme_texts(&recovered.words), vec!["mi", "do"]);
        assert_eq!(recovered.errors, vec![strict_error]);
        assert_eq!(recovered.error_regions.len(), 1);
        assert_eq!(recovered.error_regions[0].char_start, 3);
        assert_eq!(recovered.error_regions[0].char_end, 7);
        assert_invalid_error(
            &recovered.errors[0],
            MorphologyErrorKind::InvalidCharacter,
            3,
            4,
            None,
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_reports_multiple_errors_in_order() {
        let recovered = segment_words_with_modifiers_recovered("mi @@@ do ### mi");

        assert_eq!(base_phoneme_texts(&recovered.words), vec!["mi", "do", "mi"]);
        assert_eq!(recovered.errors.len(), 2);
        assert_eq!(recovered.error_regions.len(), 2);
        assert_invalid_error(
            &recovered.errors[0],
            MorphologyErrorKind::InvalidCharacter,
            3,
            4,
            None,
        );
        assert_invalid_error(
            &recovered.errors[1],
            MorphologyErrorKind::InvalidCharacter,
            10,
            11,
            None,
        );
        assert_eq!(
            recovered
                .error_regions
                .iter()
                .map(|span| [span.char_start, span.char_end])
                .collect::<Vec<_>>(),
            vec![[3, 7], [10, 14]]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_stops_at_invalid_tail_without_whitespace() {
        let recovered = segment_words_with_modifiers_recovered("mi do @@@");

        assert_eq!(base_phoneme_texts(&recovered.words), vec!["mi", "do"]);
        assert_eq!(recovered.errors.len(), 1);
        assert_eq!(recovered.error_regions.len(), 1);
        assert_eq!(recovered.error_regions[0].char_start, 6);
        assert_eq!(recovered.error_regions[0].char_end, 9);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_resyncs_after_error_in_first_word() {
        let recovered = segment_words_with_modifiers_recovered("@@@ mi");

        assert_eq!(base_phoneme_texts(&recovered.words), vec!["mi"]);
        assert_eq!(recovered.errors.len(), 1);
        assert_eq!(recovered.error_regions.len(), 1);
        assert_eq!(recovered.error_regions[0].char_start, 0);
        assert_eq!(recovered.error_regions[0].char_end, 4);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_does_not_resync_unterminated_zoi() {
        let source = "zoi gy foo bar";
        let strict_error = segment_words_with_modifiers(source).expect_err("strict API fails");
        let recovered = segment_words_with_modifiers_recovered(source);

        assert!(recovered.words.is_empty());
        assert_eq!(recovered.errors, vec![strict_error]);
        assert_eq!(recovered.error_regions.len(), 1);
        assert_eq!(recovered.error_regions[0].char_start, 0);
        assert_eq!(recovered.error_regions[0].char_end, source.chars().count());
        assert!(matches!(
            recovered.errors[0],
            MorphologyError::UnterminatedZoiQuote { .. }
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_preserves_warnings_from_valid_stretches() {
        let recovered = segment_words_with_modifiers_recovered("namzi @@@ kamzifre");

        assert_eq!(
            base_phoneme_texts(&recovered.words),
            vec!["námzi", "kamzífre"]
        );
        assert_eq!(recovered.errors.len(), 1);
        assert_eq!(recovered.warnings.len(), 2);
        assert!(
            recovered
                .warnings
                .iter()
                .all(|warning| warning.kind == MorphologyWarningKind::ExperimentalMz)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn segments_simple_cmavo_and_gismu() {
        let words = segment_words_with_modifiers("mi klama do").expect("valid morphology");
        assert_eq!(words.len(), 3);
        assert_eq!(base_word(&words[0]).map(Word::kind), Some(WordKind::Cmavo));
        assert_eq!(base_phonemes(&words[0]).as_deref(), Some("mi"));
        assert_eq!(base_word(&words[1]).map(Word::kind), Some(WordKind::Gismu));
        assert_eq!(base_phonemes(&words[1]).as_deref(), Some("kláma"));
        assert_eq!(base_word(&words[2]).map(Word::kind), Some(WordKind::Cmavo));
        assert_eq!(
            base_word(&words[2]).map(|word| word.span().char_start),
            Some(9)
        );
        assert_eq!(
            base_word(&words[2]).map(|word| word.span().char_end),
            Some(11)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn segments_cyrillic_cmavo_and_gismu() {
        let words = segment_words_with_modifiers("ми клама до").expect("valid morphology");

        assert_eq!(base_phoneme_texts(&words), vec!["mi", "kláma", "do"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn segments_zbalermorna_cmavo_and_gismu() {
        let words = segment_words_with_modifiers(
            "\u{ed87}\u{eda2} \u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0} \u{ed91}\u{eda3}",
        )
        .expect("valid morphology");

        assert_eq!(base_phoneme_texts(&words), vec!["mi", "kláma", "do"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn normalizes_cyrillic_aliases_and_implicit_apostrophe() {
        let cases = [
            ("шой", "coĭ"),
            ("щой", "coĭ"),
            ("шо'и", "co'i"),
            ("шоһи", "co'i"),
            ("шои", "co'i"),
            ("мі", "mi"),
            ("лэ", "le"),
            ("лє", "le"),
            ("ӏфіныксӏ", "finyks"),
        ];

        for (source, expected) in cases {
            let words = segment_words_with_modifiers(source).expect("valid morphology");
            assert_eq!(
                base_phonemes(&words[0]).as_deref(),
                Some(expected),
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn normalizes_zbalermorna_glyphs() {
        let cases = [
            ("\u{ed87}\u{edb2}", "mi"),
            ("\u{ed86}\u{eda6}", "caĭ"),
            ("\u{ed82}\u{eda7}", "keĭ"),
            ("\u{ed86}\u{eda8}", "coĭ"),
            ("\u{ed86}\u{eda9}", "caŭ"),
            ("\u{ed86}\u{edb3}\u{edaa}", "coĭ"),
            ("\u{ed86}\u{edb3}\u{ed8a}\u{edb2}", "co'i"),
            ("\u{ed8b}\u{eda0}\u{eda1}", "a'e"),
            ("\u{ed86}\u{ed99}\u{ed9b}\u{ed8c}\u{eda8}", "coĭ"),
            (
                "\u{ed89}\u{ed83}\u{edb2}\u{ed97}\u{eda5}\u{ed82}\u{ed85}\u{ed89}",
                "finyks",
            ),
            (
                "\u{ed89}\u{edb0}\u{ed84}\u{edb2}\u{ed98}\u{ed85}\u{ed89}",
                "alís",
            ),
        ];

        for (source, expected) in cases {
            let words = segment_words_with_modifiers(source).expect("valid morphology");
            assert_eq!(
                base_phonemes(&words[0]).as_deref(),
                Some(expected),
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zbalermorna_rejects_unsupported_private_use_glyphs() {
        let error = segment_words_with_modifiers("\u{ed86}\u{edac}")
            .expect_err("unsupported zbalermorna glyph must not be silently dropped");

        assert!(
            matches!(
                error,
                MorphologyError::Invalid {
                    kind: MorphologyErrorKind::InvalidCharacter,
                    char_start: 1,
                    ..
                }
            ),
            "{error:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn normalizes_cyrillic_stress_marks() {
        let cases = [
            ("ӏалисӏ", "alis"),
            ("ӏалІсӏ", "alís"),
            ("ӏалі\u{0301}сӏ", "alís"),
            ("ӏалі\u{0300}сӏ", "alís"),
        ];

        for (source, expected) in cases {
            let words = segment_words_with_modifiers(source).expect("valid morphology");
            assert_eq!(
                base_phonemes(&words[0]).as_deref(),
                Some(expected),
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cyrillic_glide_letters_are_rejected_outside_glide_positions() {
        let error = segment_words_with_modifiers("й").expect_err("glide must be rejected");

        assert!(
            matches!(
                error,
                MorphologyError::Invalid {
                    kind: MorphologyErrorKind::BreveNotGlide,
                    ..
                }
            ),
            "{error:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn display_segmentation_keeps_magic_words_visible() {
        let si_words = segment_words_for_display_with_options_and_source_id(
            "mi si",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid display morphology");
        assert_eq!(base_phoneme_texts(&si_words.words), vec!["mi", "si"]);

        let zei_words = segment_words_for_display_with_options_and_source_id(
            "zei",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid display morphology");
        assert_eq!(base_phoneme_texts(&zei_words.words), vec!["zeĭ"]);
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_skipped_hesitations(
        source: &str,
        options: &MorphologyOptions,
        words: &[&str],
        skipped: &[(usize, usize)],
    ) {
        let segmentation =
            segment_words_for_display_with_options_and_source_id(source, options, None)
                .unwrap_or_else(|error| panic!("{source:?}: {error}"));
        let actual: Vec<_> = segmentation.words.iter().map(WordLike::to_string).collect();
        assert_eq!(actual, words, "{source:?}");
        let actual: Vec<_> = segmentation
            .noise_words
            .iter()
            .map(|word| {
                assert_eq!(word.canonical_phonemes(), "y", "{source:?}");
                (word.span().byte_start, word.span().byte_end)
            })
            .collect();
        assert_eq!(actual, skipped, "{source:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn display_segmentation_keeps_each_hesitation_that_a_quote_skips() {
        let options = MorphologyOptions::default();
        for (source, words, skipped) in [
            (
                "zo .y. valsi",
                &["cmavo:zo-<<gismu:válsi>>"][..],
                &[(4, 5)][..],
            ),
            ("ma'oi .y. si", &["cmavo:ma'oĭ-<<cmavo:si>>"], &[(7, 8)]),
            ("zo y y si", &["cmavo:zo-<<cmavo:si>>"], &[(3, 4), (5, 6)]),
            // The letter-word rule does not apply after `zo`, so the target is BU.
            ("zo .ybu", &["cmavo:zo-<<cmavo:bu>>"], &[(4, 5)]),
            (
                "lo'ai y broda sa'ai y brode le'ai",
                &["cmavo:lo'aĭ-<<gismu:bróda>>-cmavo:sa'aĭ-<<gismu:bróde>>-cmavo:le'aĭ"],
                &[(6, 7), (20, 21)],
            ),
            (
                "sa'ai y le'ai",
                &["cmavo:sa'aĭ-<<>>-cmavo:le'aĭ"],
                &[(6, 7)],
            ),
            // The first Y belongs to the letter word, and the last one is skipped.
            (
                "lo'ai y bu y le'ai",
                &["cmavo:lo'aĭ-<<cmavo:y-cmavo:bu>>-cmavo:le'aĭ"],
                &[(11, 12)],
            ),
        ] {
            assert_skipped_hesitations(source, &options, words, skipped);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn display_segmentation_writes_no_hesitation_twice() {
        let options = MorphologyOptions::default();
        for (source, words) in [
            // The replacement quote has no end, so its reader goes back.
            (
                "lo'ai y zei broda",
                &["cmavo:lo'aĭ", "cmavo:y", "cmavo:zeĭ", "gismu:bróda"][..],
            ),
            // The Y after `zei` is a word of the display read.
            (
                "lo broda zei y zoi cu klama",
                &[
                    "cmavo:lo",
                    "gismu:bróda",
                    "cmavo:zeĭ",
                    "cmavo:y",
                    "cmavo:zoĭ",
                    "cmavo:cu",
                    "gismu:kláma",
                ],
            ),
            // Y is part of the foreign text, and also of the text after `fa'o`.
            (
                "zoi gy. y .gy. fa'o y",
                &["cmavo:zoĭ-cmavo:gy-\"y\"-cmavo:gy", "cmavo:fa'o"],
            ),
        ] {
            assert_skipped_hesitations(source, &options, words, &[]);
        }

        let options = options
            .try_with_dialect_definition(
                &jbotci_dialect::parse_dialect_definition("((y -> mi))").expect("a dialect"),
            )
            .expect("a dialect");
        // A dialect changes the Y after `zei`, because it is a word. It does
        // not change a skipped Y.
        assert_skipped_hesitations(
            "lo broda zei y zoi cu klama",
            &options,
            &[
                "cmavo:lo",
                "gismu:bróda",
                "cmavo:zeĭ",
                "cmavo:mi",
                "cmavo:zoĭ",
                "cmavo:cu",
                "gismu:kláma",
            ],
            &[],
        );
        assert_skipped_hesitations(
            "zo .y. valsi",
            &options,
            &["cmavo:zo-<<gismu:válsi>>"],
            &[(4, 5)],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn display_segmentation_keeps_a_skipped_hesitation_of_an_erased_quote() {
        let source = "zo y si si";
        assert_skipped_hesitations(
            source,
            &MorphologyOptions::default(),
            &["cmavo:zo-<<cmavo:si>>", "cmavo:si"],
            &[(3, 4)],
        );
        assert_eq!(segment_words_with_modifiers(source), Ok(Vec::new()));
        assert!(
            segment_words_for_display_with_options_and_source_id(
                "zo y",
                &MorphologyOptions::default(),
                None,
            )
            .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn display_attempt_retains_warnings_traces_and_failure() {
        let options = MorphologyOptions {
            permissive_lexer: true,
            trace: jbotci_diagnostics::TraceOptions::enabled(
                jbotci_diagnostics::TraceLevel::Top,
                None,
                TracePhase::Morphology,
                jbotci_diagnostics::DEFAULT_TRACE_LIMIT,
            ),
            ..MorphologyOptions::default()
        };
        let attempt =
            segment_words_for_display_with_options_and_source_id_attempt("xu@no", &options, None)
                .into_data();
        assert_eq!(
            base_phoneme_texts(
                &attempt
                    .result
                    .expect("permissive display segmentation")
                    .words
            ),
            vec!["xu", "no"]
        );
        assert_eq!(attempt.warnings.len(), 1);
        assert_eq!(
            attempt.warnings[0].kind,
            MorphologyWarningKind::IgnoredCharacters
        );
        assert_eq!(attempt.warnings[0].text, "@");
        let trace = attempt.trace.expect("trace-enabled display segmentation");
        assert_eq!(trace.phase, TracePhase::Morphology);
        assert!(!trace.events.is_empty());

        let failure =
            segment_words_for_display_with_options_and_source_id_attempt("aa", &options, None)
                .into_data();
        assert!(matches!(
            failure.result,
            Err(MorphologyError::Invalid {
                kind: MorphologyErrorKind::VowelHiatus,
                char_start: 0,
                char_end: 2,
                ..
            })
        ));
        assert_eq!(
            failure.trace.expect("trace-enabled display failure").phase,
            TracePhase::Morphology
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_forming_character_query_uses_source_orthography_normalization() {
        for value in ['b', 'Y', '\'', ',', 'á', '\u{0301}', 'ж'] {
            assert!(
                is_word_forming_character(value),
                "{value:?} is accepted inside a morphology word spelling",
            );
        }
        for value in ['1', '.', ' ', '@', 'q'] {
            assert!(
                !is_word_forming_character(value),
                "{value:?} is not an identifier-style morphology word character",
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn normalizes_lojban_input_text_for_exact_lookups() {
        assert_eq!(normalize_lojban_input_text("").as_deref(), Some(""));
        assert_eq!(normalize_lojban_input_text(","), None);
        assert_eq!(normalize_lojban_input_text("\u{0301},"), None);
        assert_eq!(
            normalize_lojban_input_text("ми клама").as_deref(),
            Some("mi klama")
        );
        assert_eq!(normalize_lojban_input_text("шои").as_deref(), Some("co'i"));
        assert_eq!(normalize_lojban_input_text("шой").as_deref(), Some("coi"));
        assert_eq!(
            normalize_lojban_input_text("ӏфіныксӏ").as_deref(),
            Some(".finyks.")
        );
        assert_eq!(
            normalize_lojban_input_text(
                "\u{ed87}\u{eda2} \u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}"
            )
            .as_deref(),
            Some("mi klama")
        );
        assert_eq!(
            normalize_lojban_input_text("\u{ed86}\u{eda8}").as_deref(),
            Some("coi")
        );
        assert_eq!(
            normalize_lojban_input_text("\u{ed86}\u{edb3}\u{ed8a}\u{edb2}").as_deref(),
            Some("co'i")
        );
        assert_eq!(
            normalize_lojban_input_text(
                "\u{ed89}\u{ed83}\u{edb2}\u{ed97}\u{eda5}\u{ed82}\u{ed85}\u{ed89}"
            )
            .as_deref(),
            Some(".finyks.")
        );
    }

    /// The lookup steps of `input` as text: each letter, each word break and
    /// each unread character, in order.
    #[requires(true)]
    #[ensures(true)]
    fn lookup_transcript(input: &str) -> String {
        let mut text = String::new();
        transcribe_lookup_run(input, |step| {
            text.push(match step.into_data() {
                data!(LookupStep::Letter(value))
                | data!(LookupStep::WordBreak(value))
                | data!(LookupStep::Unread(value)) => value,
            })
        });
        text
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lookup_transcript_keeps_a_partial_conversion() {
        #[requires(true)]
        #[ensures(true)]
        fn transcript(input: &str) -> String {
            lookup_transcript(input)
        }

        let shorthand = transcript("\u{ed8b}\u{eda2}");
        assert_eq!(shorthand, "i'");
        assert!(!shorthand.contains('\u{ed8b}'));
        assert_eq!(transcript("\u{ed8b}\u{eda2}#"), "i'#");
        assert_eq!(transcript("клама#da"), "klama#da");
        assert_eq!(transcript("coһi#"), "co'i#");
        assert_eq!(transcript("шои"), "co'i");
        assert_eq!(transcript("\u{0306}"), "\u{0306}");
        assert_eq!(transcript("\u{0301}"), "");
    }

    /// Check that no source prefix of `text` ends inside a converter unit.
    ///
    /// A unit is one converter input character, or a Zbalermorna shorthand
    /// and its payload, with the stress marks after it. Its letters with a
    /// nonempty source range end where the unit ends, and every prefix that
    /// a word candidate can take ends after a whole unit.
    #[requires(true)]
    #[ensures(true)]
    fn assert_prefixes_end_at_unit_ends(text: &str) {
        let count = text.chars().count();
        if count == 0 {
            return;
        }
        let chars = segment::normalize_source_chars(
            text.chars().enumerate(),
            &MorphologyOptions::default(),
        );
        if let Some(last) = chars.last() {
            assert!(last.ends_unit, "{text:?}: the last letter ends a unit");
        }
        for (index, source_char) in chars.iter().enumerate() {
            if !source_char.ends_unit && source_char.source_start < source_char.source_end {
                assert_eq!(
                    source_char.source_end,
                    chars[index + 1].source_end,
                    "{text:?}: letter {index} ends inside its unit"
                );
            }
        }
        let unit_ends = std::iter::once(0)
            .chain(
                chars
                    .iter()
                    .enumerate()
                    .filter(|(_, source_char)| source_char.ends_unit)
                    .map(|(index, _)| index + 1),
            )
            .collect::<std::collections::BTreeSet<_>>();
        // The source span of each unit: its least start and its end.
        let mut unit_spans = Vec::new();
        let mut unit_start = None::<usize>;
        for source_char in &chars {
            let start = unit_start.map_or(source_char.source_start, |start: usize| {
                start.min(source_char.source_start)
            });
            unit_start = Some(start);
            if source_char.ends_unit {
                unit_spans.push((start, source_char.source_end));
                unit_start = None;
            }
        }
        for (position, letters) in grammar::normalized_prefix_letter_counts(count, chars)
            .into_iter()
            .enumerate()
        {
            let inside = unit_spans
                .iter()
                .any(|(start, end)| *start < position && position < *end);
            match letters {
                None => assert!(
                    inside,
                    "{text:?}: position {position} is a boundary but has no prefix"
                ),
                Some(letters) => {
                    assert!(
                        !inside,
                        "{text:?}: position {position} is inside a unit but has a prefix"
                    );
                    assert!(
                        unit_ends.contains(&letters),
                        "{text:?}: the prefix to {position} ends inside a unit, after {letters} letters"
                    );
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn canonically_equivalent_spellings_convert_alike() {
        use unicode_normalization::UnicodeNormalization;

        // Every character that the converter reads, and every character whose
        // decomposition the converter reads, gives one result in either
        // spelling, for the parser and for the lookup transcript.
        #[requires(true)]
        #[ensures(true)]
        fn transcript(input: &str) -> String {
            lookup_transcript(input)
        }

        // The letters that the converter keeps when it may skip what it
        // cannot read, as the index does. An unread character is named as
        // typed, so `Â` and `A` + U+0302 name different characters, but both
        // are rejected, and the index leaves both out.
        #[requires(true)]
        #[ensures(true)]
        fn kept(input: &str) -> String {
            segment::normalize_source_chars(
                input.chars().enumerate(),
                &MorphologyOptions::default(),
            )
            .iter()
            .map(|item| item.value)
            .collect()
        }

        // The parse of a word and the next word: phonemes, the kind of each
        // word, and where each word ends, counted from the end of the text.
        #[requires(true)]
        #[ensures(true)]
        fn parse(input: &str) -> Option<Vec<(String, usize)>> {
            let text = format!("{input} klama");
            let length = text.chars().count();
            segment_words_with_modifiers(&text).ok().map(|words| {
                words
                    .iter()
                    .filter_map(base_word)
                    .map(|word| {
                        (
                            word.phonemes().as_str().to_owned(),
                            length - word.span().char_end,
                        )
                    })
                    .collect()
            })
        }

        // The same for an attached word: `do` and `klama` right after the
        // input, with no space, so a word boundary inside the input's last
        // unit would show.
        #[requires(true)]
        #[ensures(true)]
        fn attached(input: &str) -> [Option<Vec<(String, usize)>>; 2] {
            ["do", "klama"].map(|next| {
                let text = format!("{input}{next}");
                let length = text.chars().count();
                segment_words_with_modifiers(&text).ok().map(|words| {
                    words
                        .iter()
                        .filter_map(base_word)
                        .map(|word| {
                            (
                                word.phonemes().as_str().to_owned(),
                                length - word.span().char_end,
                            )
                        })
                        .collect()
                })
            })
        }

        let options = MorphologyOptions::default();
        let strict = |text: &str| {
            segment::normalize_source_chars_checked(text.chars().enumerate(), &options)
                .map(|chars| chars.iter().map(|item| item.value).collect::<String>())
                .ok()
        };
        let mut checked = 0;
        for code in 0..=u32::from(char::MAX) {
            let Some(composed) = char::from_u32(code) else {
                continue;
            };
            let mut decomposed = String::new();
            unicode_normalization::char::decompose_canonical(composed, |value| {
                decomposed.push(value)
            });
            if decomposed.chars().eq(std::iter::once(composed)) {
                continue;
            }
            let composed_text = composed.to_string();
            let composed_strict = strict(&composed_text);
            let decomposed_strict = strict(&decomposed);
            let letters_and_marks = |text: &str| {
                text.chars().all(|value| {
                    value.is_alphabetic() || unicode_normalization::char::is_combining_mark(value)
                })
            };
            if !letters_and_marks(&composed_text) || !letters_and_marks(&decomposed) {
                // A decomposition into punctuation or a separator is not
                // used: the typed character stays as typed, so the
                // transcript cannot gain a word break (U+037E, U+226E).
                assert_eq!(transcript(&composed_text), composed_text, "{composed:?}");
                continue;
            }
            assert_prefixes_end_at_unit_ends(&composed_text);
            assert_prefixes_end_at_unit_ends(&decomposed);
            // The index uses the transcript even where both strict spellings
            // fail, so the transcripts must agree in every case.
            assert_eq!(
                kept(&composed_text),
                kept(&decomposed),
                "{composed:?} {decomposed:?}"
            );
            if composed_strict.is_none() && decomposed_strict.is_none() {
                continue;
            }
            assert_eq!(
                composed_strict, decomposed_strict,
                "{composed:?} {decomposed:?}"
            );
            assert_eq!(
                attached(&format!("a{composed_text}")),
                attached(&format!("a{decomposed}")),
                "{composed:?} {decomposed:?}"
            );
            // An invalid tail after the letter, which the relaxed search
            // reports.
            for (before, after) in [("k", "ibrodybra"), ("", "brodybra"), ("kai", "dybra")] {
                assert_eq!(
                    segment_around_unit(before, &composed_text, after),
                    segment_around_unit(before, &decomposed, after),
                    "{composed:?} {decomposed:?} {before} {after}"
                );
            }
            checked += 1;
        }
        // Mark sequences in either canonical order give one result, for the
        // parser and for the transcript, also where both spellings fail.
        let marks = [
            '\u{0301}', '\u{0300}', '\u{0306}', '\u{0327}', '\u{0323}', '\u{0302}', '\u{0308}',
            '\u{0303}',
        ];
        let mut pairs = 0;
        for base in ['a', 'e', 'i', 'o', 'u', 'y', 'I', 'и', 'у', 'е', 'а', 'И'] {
            for first in marks {
                for second in marks {
                    let forward = format!("а{base}{first}{second}");
                    let backward = format!("а{base}{second}{first}");
                    if forward.nfd().ne(backward.nfd()) {
                        continue;
                    }
                    assert_prefixes_end_at_unit_ends(&forward);
                    for other in [backward.clone(), forward.nfc().collect::<String>()] {
                        assert_prefixes_end_at_unit_ends(&other);
                        assert_eq!(kept(&forward), kept(&other), "{forward:?} {other:?}");
                        assert_eq!(parse(&forward), parse(&other), "{forward:?} {other:?}");
                        assert_eq!(
                            attached(&forward),
                            attached(&other),
                            "{forward:?} {other:?}"
                        );
                        // An unread mark is named where it was typed, so two
                        // mark orders can name it at different positions. The
                        // kind must still agree.
                        let unit = |text: &str| text.chars().skip(1).collect::<String>();
                        let tail =
                            |text: &str| match segment_around_unit("а", &unit(text), "brodybra") {
                                Err((MorphologyErrorKind::InvalidCharacter, _, _)) => {
                                    Err((MorphologyErrorKind::InvalidCharacter, 0, 0))
                                }
                                other => other,
                            };
                        assert_eq!(tail(&forward), tail(&other), "{forward:?} {other:?}");
                        assert_eq!(strict(&forward), strict(&other), "{forward:?} {other:?}");
                    }
                    pairs += 1;
                }
            }
        }
        assert!(pairs > 100, "{pairs}");
        // The case from the review: the cedilla does not hide the glide.
        assert_eq!(kept("аи\u{0327}\u{0306}"), kept("аи\u{0306}\u{0327}"));
        // The stressed Latin vowels, the four glides in each script and case,
        // and the Cyrillic grave letters.
        assert!(checked >= 40, "{checked}");
        for (composed, decomposed) in [
            ("coĭ", "coi\u{0306}"),
            ("aŭ", "au\u{0306}"),
            ("мѝ", "ми\u{0300}"),
            ("лѐ", "ле\u{0300}"),
            ("шой", "шои\u{0306}"),
        ] {
            assert_eq!(
                normalize_lojban_input_text(composed),
                normalize_lojban_input_text(decomposed),
                "{composed}"
            );
            assert!(
                normalize_lojban_input_text(composed).is_some(),
                "{composed}"
            );
            assert_eq!(transcript(composed), transcript(decomposed), "{composed}");
        }
        // Units of several letters, with each stress mark after them: the
        // four Zbalermorna diphthongs, the shorthand and its payload, and a
        // Cyrillic vowel with an implicit apostrophe.
        for unit in [
            "\u{eda6}",
            "\u{eda7}",
            "\u{eda8}",
            "\u{eda9}",
            "\u{ed8b}\u{eda2}",
            "\u{ed8b}\u{eda6}",
        ] {
            for mark in ['\u{0301}', '\u{0300}', '\u{ed98}'] {
                assert_prefixes_end_at_unit_ends(&format!("\u{ed82}{unit}{mark}\u{ed91}\u{eda3}"));
            }
        }
        for text in ["уаѝ", "уаи\u{0300}", "уаи\u{0301}", "уаи\u{0300}до"] {
            assert_prefixes_end_at_unit_ends(text);
        }
        assert_eq!(parse("уаѝ"), parse("уаи\u{0300}"));
        // A non-stress mark stays an unread character in either spelling.
        assert_eq!(normalize_lojban_input_text("klâma"), None);
        assert_eq!(normalize_lojban_input_text("kla\u{0302}ma"), None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_character_that_needs_a_partner_forms_words() {
        // The breve marks a glide on the vowel before it, and U+ED8B takes the
        // vowel after it. Each takes part in a word under its scripts.
        assert!(is_word_forming_character('\u{0306}'));
        assert!(is_word_forming_character('\u{ed8b}'));
        assert!(is_word_forming_character('\u{0301}'));
        assert!(is_word_forming_character('ś'));
        let no_scripts = MorphologyOptions {
            accept_latin: false,
            accept_cyrillic: false,
            accept_zbalermorna: false,
            ..MorphologyOptions::default()
        };
        for value in ['\u{0306}', '\u{ed8b}', '\u{0301}', '\u{0300}', 'a'] {
            assert!(
                !is_word_forming_character_with_options(value, &no_scripts),
                "{value:?}"
            );
        }
        let latin_only = MorphologyOptions {
            accept_cyrillic: false,
            accept_zbalermorna: false,
            ..MorphologyOptions::default()
        };
        assert!(is_word_forming_character_with_options(
            '\u{0306}',
            &latin_only
        ));
        assert!(!is_word_forming_character_with_options(
            '\u{ed8b}',
            &latin_only
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_postfix_stress_mark_belongs_to_its_word() {
        // Each stress mark stays in the source span of the word it stresses,
        // so the next word, and the digit run after `li`, start after it.
        #[requires(true)]
        #[ensures(true)]
        fn words(text: &str) -> Vec<(String, usize, usize)> {
            segment_words_with_modifiers(text)
                .unwrap_or_else(|error| panic!("{text}: {error}"))
                .iter()
                .map(|word| {
                    let word = base_word(word).expect("plain word");
                    (
                        word.phonemes().as_str().to_owned(),
                        word.span().char_start,
                        word.span().char_end,
                    )
                })
                .collect()
        }

        #[requires(true)]
        #[ensures(true)]
        fn phonemes(text: &str) -> Vec<String> {
            words(text)
                .into_iter()
                .map(|(phonemes, _, _)| phonemes)
                .collect()
        }

        let latin = phonemes("lí1.2");
        assert!(latin.iter().any(|word| word == "pi"), "{latin:?}");
        for text in [
            "лѝ1.2",
            "ли\u{0300}1.2",
            "ли\u{0301}1.2",
            "lí\u{0301}1.2",
            "\u{ed84}\u{eda2}\u{ed98}1.2",
        ] {
            assert_eq!(phonemes(text), latin, "{text}");
        }
        assert_eq!(phonemes("лѐ1.2"), phonemes("ле\u{0300}1.2"));
        let glide = phonemes("coĭ\u{0301}1.2");
        assert!(glide.iter().any(|word| word == "pi"), "{glide:?}");
        for (text, first_end) in [
            ("ми\u{0300}до клама", 3),
            ("ми\u{0301}до клама", 3),
            ("мѝдо клама", 2),
            ("mí\u{0301}do klama", 3),
            ("\u{ed87}\u{eda2}\u{ed98}\u{ed91}\u{eda3}", 3),
        ] {
            let words = words(text);
            assert_eq!(words[0].2, first_end, "{text}: {words:?}");
            assert_eq!(words[1].1, first_end, "{text}: {words:?}");
        }
        // A violation range covers the stress mark on its last letter.
        let Err(MorphologyError::Invalid {
            char_start,
            char_end,
            ..
        }) = segment_words_with_modifiers("klamm\u{0301}a")
        else {
            panic!("geminated consonants are an error");
        };
        assert_eq!((char_start, char_end), (3, 6));
        // An ignored Zbalermorna mark is a prefix, not a postfix, so it still
        // starts the next word.
        let carrier = words("\u{ed8c}\u{eda4}\u{edaa}\u{ed8c}\u{eda6}");
        assert_eq!(carrier[1].1, 2, "{carrier:?}");
    }

    /// The result of segmenting `text`: the phonemes and the end of each word,
    /// or the error kind and range. Positions count from the end of the text,
    /// so a composed and a decomposed spelling compare alike.
    #[requires(true)]
    #[ensures(true)]
    fn segment_from_end(
        text: &str,
    ) -> Result<Vec<(String, usize)>, (MorphologyErrorKind, usize, usize)> {
        let length = text.chars().count();
        match segment_words_with_modifiers(text) {
            Ok(words) => Ok(words
                .iter()
                .filter_map(base_word)
                .map(|word| {
                    (
                        word.phonemes().as_str().to_owned(),
                        length - word.span().char_end,
                    )
                })
                .collect()),
            Err(MorphologyError::Invalid {
                kind,
                char_start,
                char_end,
                ..
            }) => Err((kind, length - char_start, length - char_end)),
            Err(error) => panic!("{text:?}: {error}"),
        }
    }

    /// The result of segmenting `before` + `unit` + `after`, with each position
    /// in a frame where `unit` is one character. So two spellings of one unit
    /// compare alike. A position inside `unit` maps to `usize::MAX`, so a word
    /// boundary inside a unit shows as a difference.
    #[requires(true)]
    #[ensures(true)]
    fn segment_around_unit(
        before: &str,
        unit: &str,
        after: &str,
    ) -> Result<Vec<(String, usize, usize)>, (MorphologyErrorKind, usize, usize)> {
        let unit_start = before.chars().count();
        let unit_length = unit.chars().count();
        let frame = |position: usize| {
            if position <= unit_start {
                position
            } else if position >= unit_start + unit_length {
                position + 1 - unit_length
            } else {
                usize::MAX
            }
        };
        let text = format!("{before}{unit}{after}");
        match segment_words_with_modifiers(&text) {
            Ok(words) => Ok(words
                .iter()
                .filter_map(base_word)
                .map(|word| {
                    (
                        word.phonemes().as_str().to_owned(),
                        frame(word.span().char_start),
                        frame(word.span().char_end),
                    )
                })
                .collect()),
            Err(MorphologyError::Invalid {
                kind,
                char_start,
                char_end,
                ..
            }) => Err((kind, frame(char_start), frame(char_end))),
            Err(error) => panic!("{text:?}: {error}"),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_invalid_tail_after_a_unit_is_found_in_every_spelling() {
        // The relaxed search looks for the longest valid word before an
        // error. A position inside a unit used to stop that search, so
        // `ka` + U+0301 + `ibrodybra` reported `invalid-lujvo` on the whole
        // word, while `káibrodybra` reports `unrecognized-word` on `bra`, as
        // on main. Every spelling now reports `bra`.
        let unrecognized_bra = Err((MorphologyErrorKind::UnrecognizedWord, 3, 0));
        for mark in ['\u{0301}', '\u{0300}'] {
            for text in [
                "káibrodybra".to_owned(),
                format!("ka{mark}ibrodybra"),
                "bródadybra".to_owned(),
                format!("bro{mark}dadybra"),
                "śáibrodybra".to_owned(),
                format!("s{mark}áibrodybra"),
                "káibrobródabra".to_owned(),
                format!("káibrobro{mark}dabra"),
                "клѐмадыбра".to_owned(),
                format!("кле{mark}мадыбра"),
                "каѝбродыбра".to_owned(),
                format!("каи{mark}бродыбра"),
                // Zbalermorna `bródadybra`, and the shorthand in
                // `ta'íbrodybra`, with each mark.
                format!(
                    "\u{ed90}\u{ed94}\u{eda3}{mark}\u{ed91}\u{eda0}\u{ed91}\u{eda5}\u{ed90}\u{ed94}\u{eda0}"
                ),
                format!(
                    "\u{ed81}\u{ed8b}\u{eda0}\u{edb2}{mark}\u{ed90}\u{ed94}\u{eda3}\u{ed91}\u{eda5}\u{ed90}\u{ed94}\u{eda0}"
                ),
            ] {
                assert_eq!(segment_from_end(&text), unrecognized_bra, "{text:?}");
            }
        }
        // A combining mark after a diphthong glyph stresses nothing, because
        // the glyph ends in a glide. So that spelling reads `kaĭ bródybra`, as
        // on main, and only U+ED98 gives `káibrodybra`.
        for mark in ['\u{0301}', '\u{0300}'] {
            let text = format!(
                "\u{ed82}\u{eda6}{mark}\u{ed90}\u{ed94}\u{eda3}\u{ed91}\u{eda5}\u{ed90}\u{ed94}\u{eda0}"
            );
            assert_eq!(
                segment_from_end(&text),
                Ok(vec![("kaĭ".to_owned(), 8), ("bródybra".to_owned(), 0)]),
                "{text:?}"
            );
        }
        for text in [
            "\u{ed82}\u{eda6}\u{ed98}\u{ed90}\u{ed94}\u{eda3}\u{ed91}\u{eda5}\u{ed90}\u{ed94}\u{eda0}",
            "\u{ed90}\u{ed94}\u{eda3}\u{ed98}\u{ed91}\u{eda0}\u{ed91}\u{eda5}\u{ed90}\u{ed94}\u{eda0}",
            "\u{ed81}\u{ed8b}\u{eda0}\u{edb2}\u{ed98}\u{ed90}\u{ed94}\u{eda3}\u{ed91}\u{eda5}\u{ed90}\u{ed94}\u{eda0}",
        ] {
            assert_eq!(segment_from_end(text), unrecognized_bra, "{text:?}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn an_attached_word_starts_only_at_a_unit_boundary() {
        // Each multi-character unit kind, with an attached `do` or `klama`
        // and a cmavo before it. A word boundary inside the unit used to let
        // the search drop the unit (`as` + U+0301 + `do` read as `a do`). The
        // phonemes match main, and a composed spelling matches its
        // decomposed one. Each first word covers its postfix stress mark.
        #[requires(true)]
        #[ensures(true)]
        fn words(text: &str) -> Vec<(String, usize, usize)> {
            segment_words_with_modifiers(text)
                .unwrap_or_else(|error| panic!("{text:?}: {error}"))
                .iter()
                .map(|word| {
                    let word = base_word(word).expect("plain word");
                    (
                        word.phonemes().as_str().to_owned(),
                        word.span().char_start,
                        word.span().char_end,
                    )
                })
                .collect()
        }

        // A composed letter: `ś` is `s` with U+0301. `asdo` breaks the
        // voicing rule in both spellings, as on main.
        for text in ["as\u{0301}do", "aśdo"] {
            let Err(MorphologyError::Invalid { kind, .. }) = segment_words_with_modifiers(text)
            else {
                panic!("{text:?} breaks the voicing rule");
            };
            assert_eq!(kind, MorphologyErrorKind::VoicingMismatch, "{text:?}");
        }
        let owned = |words: &[(&str, usize, usize)]| {
            words
                .iter()
                .map(|(phonemes, start, end)| ((*phonemes).to_owned(), *start, *end))
                .collect::<Vec<_>>()
        };
        for (text, expected) in [
            ("as\u{0301}klama", owned(&[("askláma", 0, 8)])),
            ("aśklama", owned(&[("askláma", 0, 7)])),
            // A stressed Latin vowel, decomposed and composed, with each mark.
            ("mi\u{0301}do", owned(&[("mí", 0, 3), ("do", 3, 5)])),
            ("mído", owned(&[("mí", 0, 2), ("do", 2, 4)])),
            ("mi\u{0300}do", owned(&[("mí", 0, 3), ("do", 3, 5)])),
            ("mìdo", owned(&[("mí", 0, 2), ("do", 2, 4)])),
            ("mi\u{0301}klama", owned(&[("míkla", 0, 6), ("ma", 6, 8)])),
            ("míklama", owned(&[("míkla", 0, 5), ("ma", 5, 7)])),
            // A Cyrillic vowel with a stress mark, after a cmavo.
            ("аи\u{0300}до", owned(&[("a'í", 0, 3), ("do", 3, 5)])),
            ("аи\u{0301}до", owned(&[("a'í", 0, 3), ("do", 3, 5)])),
            ("аѝдо", owned(&[("a'í", 0, 2), ("do", 2, 4)])),
            ("аи\u{0300}клама", owned(&[("a'íkla", 0, 6), ("ma", 6, 8)])),
            ("аѝклама", owned(&[("a'íkla", 0, 5), ("ma", 5, 7)])),
            // The implicit Cyrillic apostrophe and its vowel.
            ("уаи\u{0300}до", owned(&[("u'a'í", 0, 4), ("do", 4, 6)])),
            ("уаѝдо", owned(&[("u'a'í", 0, 3), ("do", 3, 5)])),
            (
                "уаи\u{0300}клама",
                owned(&[("u'a'íkla", 0, 7), ("ma", 7, 9)]),
            ),
            // The Zbalermorna shorthand and its payload, with each mark.
            (
                "\u{ed8b}\u{eda2}\u{ed98}\u{eda0}\u{ed91}\u{eda3}",
                owned(&[("í'a", 0, 4), ("do", 4, 6)]),
            ),
            (
                "\u{ed8b}\u{eda2}\u{0301}\u{eda0}\u{ed91}\u{eda3}",
                owned(&[("i'a", 0, 4), ("do", 4, 6)]),
            ),
            (
                "\u{ed8b}\u{eda2}\u{ed98}\u{eda0}\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}",
                owned(&[("í'a", 0, 4), ("kláma", 4, 9)]),
            ),
            // A Zbalermorna diphthong glyph, with each mark.
            (
                "\u{eda6}\u{ed98}\u{ed91}\u{eda3}",
                owned(&[("áĭ", 0, 2), ("do", 2, 4)]),
            ),
            (
                "\u{eda6}\u{0301}\u{ed91}\u{eda3}",
                owned(&[("aĭ", 0, 2), ("do", 2, 4)]),
            ),
            (
                "\u{eda6}\u{0300}\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}",
                owned(&[("aĭ", 0, 2), ("kláma", 2, 7)]),
            ),
            // A Zbalermorna letter with each mark.
            (
                "\u{ed87}\u{eda2}\u{ed98}\u{ed91}\u{eda3}",
                owned(&[("mí", 0, 3), ("do", 3, 5)]),
            ),
            (
                "\u{ed87}\u{eda2}\u{0301}\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}",
                owned(&[("míkla", 0, 6), ("ma", 6, 8)]),
            ),
        ] {
            assert_eq!(words(text), expected, "{text:?}");
            assert_prefixes_end_at_unit_ends(text);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_stress_mark_keeps_each_converter_unit_whole() {
        #[requires(true)]
        #[ensures(true)]
        fn words(text: &str) -> Vec<(String, usize, usize)> {
            segment_words_with_modifiers(text)
                .unwrap_or_else(|error| panic!("{text:?}: {error}"))
                .iter()
                .map(|word| {
                    let word = base_word(word).expect("plain word");
                    (
                        word.phonemes().as_str().to_owned(),
                        word.span().char_start,
                        word.span().char_end,
                    )
                })
                .collect()
        }

        // A Zbalermorna diphthong glyph is one unit. A stress mark after it
        // stays in its word, and the glide stays too. The phonemes match main
        // and the spelling with no mark (`klamau do` reads `klámaŭ do`).
        for (word, phonemes) in [
            ("\u{ed80}\u{eda2}\u{ed98}\u{ed84}\u{ed82}\u{eda6}", "pílkaĭ"),
            ("\u{ed82}\u{eda0}\u{ed98}\u{ed97}\u{ed80}\u{eda7}", "kánpeĭ"),
            ("\u{ed81}\u{eda0}\u{ed98}\u{ed97}\u{ed82}\u{eda8}", "tánkoĭ"),
            ("\u{ed82}\u{ed84}\u{eda0}\u{ed98}\u{ed87}\u{eda9}", "klámaŭ"),
        ] {
            let plain = words(&format!("{word}\u{ed91}\u{eda3}"));
            assert_eq!(
                plain,
                [(phonemes.to_owned(), 0, 6), ("do".to_owned(), 6, 8)],
                "{word:?}"
            );
            for mark in ['\u{0301}', '\u{0300}'] {
                assert_eq!(
                    words(&format!("{word}{mark}\u{ed91}\u{eda3}")),
                    [(phonemes.to_owned(), 0, 7), ("do".to_owned(), 7, 9)],
                    "{word:?} {mark:?}"
                );
            }
        }
        // The shorthand and its payload are one unit, and the apostrophe is
        // part of it. A mark after the payload keeps the apostrophe, as on
        // main: `í'a` and `i'a` are cmavo.
        assert_eq!(
            words("\u{ed8b}\u{eda2}\u{ed98}\u{eda0}"),
            [("í'a".to_owned(), 0, 4)]
        );
        assert_eq!(
            words("\u{ed8b}\u{eda2}\u{0301}\u{eda0}"),
            [("i'a".to_owned(), 0, 4)]
        );
        // An apostrophe before a consonant or a digit is still an error, as on
        // main. Main marks the shorthand and its payload (`0..2`). The range
        // now also covers the stress mark, as for a mark on any last letter.
        for text in [
            "\u{ed8b}\u{eda2}\u{ed98}\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}",
            "\u{ed8b}\u{eda2}\u{0301}\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}",
            "\u{ed8b}\u{eda6}\u{ed98}\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}",
            "\u{ed8b}\u{eda6}\u{ed98}1.2",
        ] {
            let Err(MorphologyError::Invalid {
                kind,
                char_start,
                char_end,
                ..
            }) = segment_words_with_modifiers(text)
            else {
                panic!("{text:?} has an apostrophe before a consonant or digit");
            };
            assert_eq!(kind, MorphologyErrorKind::InvalidApostrophe, "{text:?}");
            assert_eq!((char_start, char_end), (0, 3), "{text:?}");
        }
        // The implicit Cyrillic apostrophe belongs to its vowel: `уаи` and a
        // grave mark read as `уаѝ` reads, one cmavo over the whole text.
        assert_eq!(words("уаи\u{0300}"), [("u'a'í".to_owned(), 0, 4)]);
        assert_eq!(words("уаѝ"), [("u'a'í".to_owned(), 0, 3)]);
        assert_eq!(
            words("уаи\u{0300} do"),
            [("u'a'í".to_owned(), 0, 4), ("do".to_owned(), 5, 7)]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lookup_transcript_reads_a_decomposed_cyrillic_glide() {
        #[requires(true)]
        #[ensures(true)]
        fn stream(parts: &[&str]) -> String {
            // The dictionary joins the pieces of one literal run before it
            // transcribes them.
            lookup_transcript(&parts.concat())
        }

        // `и` + U+0306 is `й`, and `у` + U+0306 is `ў`. Each pair is one glide,
        // so the vowel before it gets no apostrophe.
        for (composed, decomposed) in [
            ("шой", "шои\u{0306}"),
            ("ай", "аи\u{0306}"),
            ("аў", "ау\u{0306}"),
            ("ШОЙ", "ШОИ\u{0306}"),
            ("АЎ", "АУ\u{0306}"),
        ] {
            assert_eq!(stream(&[decomposed]), stream(&[composed]), "{decomposed}");
        }
        assert_eq!(stream(&["шои\u{0306}"]), "coĭ");
        // The pair can cross a literal piece.
        assert_eq!(stream(&["шои", "\u{0306}"]), "coĭ");
        assert_eq!(stream(&["шои", "", "\u{0306}"]), "coĭ");
        // A base with no breve is a vowel, at the end of a piece too.
        assert_eq!(stream(&["шои"]), "co'i");
        assert_eq!(stream(&["шои", "а"]), "co'i'a");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lookup_transcript_carries_state_across_literal_pieces() {
        #[requires(true)]
        #[ensures(true)]
        fn stream(parts: &[&str]) -> String {
            // The dictionary joins the pieces of one literal run before it
            // transcribes them.
            lookup_transcript(&parts.concat())
        }

        #[requires(true)]
        #[ensures(true)]
        fn whole(input: &str) -> String {
            stream(&[input])
        }

        assert_eq!(stream(&["шо", "и"]), whole("шои"));
        assert_eq!(stream(&["шо", "и"]), "co'i");
        assert_eq!(stream(&["шо", "", "и"]), "co'i");
        assert_eq!(stream(&["ш", "о", "и"]), "co'i");
        assert_eq!(stream(&["\u{ed8b}", "\u{eda2}"]), whole("\u{ed8b}\u{eda2}"));
        assert_eq!(stream(&["\u{ed8b}", "\u{eda2}"]), "i'");
        assert_eq!(stream(&["\u{ed8b}", "", "\u{eda2}"]), "i'");
        assert_eq!(stream(&["\u{ed8b}", "a"]), whole("\u{ed8b}a"));
        assert_eq!(stream(&["\u{ed8b}"]), "\u{ed8b}");

        // Two runs, as at a wildcard, transcribe apart.
        assert_eq!(
            format!("{}{}", lookup_transcript("шо"), lookup_transcript("и")),
            "coi"
        );
        assert_eq!(
            format!(
                "{}{}",
                lookup_transcript("\u{ed8b}"),
                lookup_transcript("\u{eda2}")
            ),
            "\u{ed8b}i"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zbalermorna_input_does_not_insert_implicit_apostrophes() {
        let error = segment_words_with_modifiers("\u{eda0}\u{eda0}")
            .expect_err("zbalermorna vowels should not insert apostrophes");

        assert!(
            matches!(
                error,
                MorphologyError::Invalid {
                    kind: MorphologyErrorKind::VowelHiatus,
                    ..
                }
            ),
            "{error:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn splits_adjacent_cmavo() {
        let words = segment_words_with_modifiers("mimi").expect("valid morphology");
        let phonemes: Vec<_> = words
            .iter()
            .map(|word| base_word(word).expect("base word").phonemes().into_string())
            .collect();
        assert_eq!(phonemes, vec!["mi".to_owned(), "mi".to_owned()]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn marks_cmavo_glides() {
        let words = segment_words_with_modifiers("coi .ui").expect("valid morphology");
        let phonemes: Vec<_> = words
            .iter()
            .map(|word| base_word(word).expect("base word").phonemes().into_string())
            .collect();
        assert_eq!(phonemes, vec!["coĭ".to_owned(), "ŭi".to_owned()]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn permissive_ignorable_classifier_uses_unicode_properties_and_explicit_reservations() {
        assert!(is_permissive_ignorable_character('@'));
        assert!(is_permissive_ignorable_character('#'));
        assert!(is_permissive_ignorable_character('*'));
        assert!(is_permissive_ignorable_character('-'));
        assert!(is_permissive_ignorable_character('🙂'));
        assert!(is_permissive_ignorable_character('\u{200d}'));
        assert!(!is_permissive_ignorable_character('漢'));

        assert_eq!(
            PERMISSIVE_IGNORABLE_RESERVED_CHARACTERS,
            &[
                '.', ',', '$', '0', '1', '2', '3', '4', '5', '6', '7', '8', '9', '\u{2080}',
                '\u{2081}', '\u{2082}', '\u{2083}', '\u{2084}', '\u{2085}', '\u{2086}', '\u{2087}',
                '\u{2088}', '\u{2089}', '\u{208a}', '\u{208b}', '\u{2e24}', '\u{2e25}', '\u{2011}',
            ]
        );
        for reserved in PERMISSIVE_IGNORABLE_RESERVED_CHARACTERS {
            assert!(
                !is_permissive_ignorable_character(*reserved),
                "reserved character U+{:04X} became ignorable",
                *reserved as u32
            );
        }
        for apostrophe in LATIN_APOSTROPHE_CHARACTERS {
            assert_eq!(normalize_latin_apostrophe(*apostrophe), '\'');
            assert!(
                !is_permissive_ignorable_character(*apostrophe),
                "apostrophe U+{:04X} became ignorable",
                *apostrophe as u32
            );
        }
        assert_eq!(normalize_latin_apostrophe('\u{2018}'), '\u{2018}');
        assert_eq!(normalize_latin_apostrophe('\u{02be}'), '\u{02be}');
        assert!(segment::is_separator('\u{2018}'));
        assert!(!LATIN_APOSTROPHE_CHARACTERS.contains(&'\u{2018}'));
    }

    /// Issue #1120. Permissive mode keeps every Latin apostrophe inside the word.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn permissive_lexer_keeps_latin_apostrophes_inside_words() {
        let permissive = permissive_lexer_options();
        let apostrophes = ['\'', '\u{2019}', '\u{02bc}', '\u{02d2}'];
        for apostrophe in apostrophes {
            let joined = format!("jo{apostrophe}a");
            let invalid = format!("mi{apostrophe}do");
            for options in [&MorphologyOptions::default(), &permissive] {
                let joined_attempt =
                    segment_words_with_modifiers_with_options_and_source_id_attempt(
                        &joined, options, None,
                    );
                let joined_data = joined_attempt.into_data();
                let permissive_mode = options.permissive_lexer;
                let words = joined_data.result.unwrap_or_else(|error| {
                    panic!("{joined} in permissive={permissive_mode}: {error}")
                });
                assert_eq!(
                    base_phoneme_texts(&words),
                    vec!["jo'a".to_owned()],
                    "{joined}"
                );
                assert!(
                    joined_data
                        .warnings
                        .iter()
                        .all(|warning| warning.kind != MorphologyWarningKind::IgnoredCharacters),
                    "{joined}"
                );

                let invalid_attempt =
                    segment_words_with_modifiers_with_options_and_source_id_attempt(
                        &invalid, options, None,
                    );
                let invalid_data = invalid_attempt.into_data();
                let Err(error) = invalid_data.result else {
                    panic!("{invalid} became words in permissive={permissive_mode}");
                };
                let MorphologyError::Invalid {
                    kind: MorphologyErrorKind::InvalidApostrophe,
                    ..
                } = error
                else {
                    panic!("{invalid}: {error:?}");
                };
                assert!(
                    invalid_data
                        .warnings
                        .iter()
                        .all(|warning| warning.kind != MorphologyWarningKind::IgnoredCharacters),
                    "{invalid}"
                );
            }
        }

        let break_source = "jo\u{2018}a";
        for options in [&MorphologyOptions::default(), &permissive] {
            let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
                break_source,
                options,
                None,
            );
            let data = attempt.into_data();
            let words = data
                .result
                .unwrap_or_else(|error| panic!("{break_source}: {error}"));
            assert_eq!(
                base_phoneme_texts(&words),
                vec!["jo".to_owned(), "a".to_owned()],
                "{break_source}"
            );
            assert!(
                data.warnings
                    .iter()
                    .all(|warning| warning.kind != MorphologyWarningKind::IgnoredCharacters),
                "{break_source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn permissive_lexer_segments_boundary_noise_with_native_source_spans() {
        let options = permissive_lexer_options();
        let cases = [
            (
                "coi! do",
                vec!["coĭ", "do"],
                vec![[0, 3, 0, 3], [5, 7, 5, 7]],
            ),
            (
                "mi *klama*",
                vec!["mi", "kláma"],
                vec![[0, 2, 0, 2], [4, 9, 4, 9]],
            ),
            ("mi🙂do", vec!["mi", "do"], vec![[0, 2, 0, 2], [6, 8, 3, 5]]),
        ];

        for (source, expected_words, expected_spans) in cases {
            let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
                source, &options, None,
            );
            let data = attempt.into_data();
            let words = data.result.expect("permissive segmentation");
            assert_eq!(base_phoneme_texts(&words), expected_words, "{source}");
            assert_eq!(
                words
                    .iter()
                    .map(|word| {
                        let span = base_word(word).expect("plain word").span();
                        [
                            span.byte_start,
                            span.byte_end,
                            span.char_start,
                            span.char_end,
                        ]
                    })
                    .collect::<Vec<_>>(),
                expected_spans,
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn permissive_lexer_masks_at_sign_mid_word_typo_as_a_split() {
        // This is the intentional masked-typo tradeoff of treating newly
        // ignorable characters as real segmentation boundaries.
        let strict_error = segment_words_with_modifiers("xu@no")
            .expect_err("strict morphology must reject the at sign");
        assert_invalid_error(
            &strict_error,
            MorphologyErrorKind::InvalidCharacter,
            2,
            3,
            None,
        );

        let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
            "xu@no",
            &permissive_lexer_options(),
            None,
        );
        let data = attempt.into_data();
        let words = data.result.expect("permissive morphology splits at @");
        assert_eq!(base_phoneme_texts(&words), vec!["xu", "no"]);
        assert_eq!(data.warnings.len(), 1);
        assert_eq!(
            data.warnings[0].kind,
            MorphologyWarningKind::IgnoredCharacters
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn permissive_lexer_preserves_every_reserved_and_legacy_character_behavior() {
        let options = permissive_lexer_options();
        let cases = [
            ("mi.do", None),
            ("mi,do", None),
            ("mi'do", Some(MorphologyErrorKind::InvalidApostrophe)),
            ("mi 2 do", None),
            ("mi $ do", Some(MorphologyErrorKind::InvalidCharacter)),
            ("mi - do", None),
            ("mi ₂ do", Some(MorphologyErrorKind::InvalidCharacter)),
            ("mi ‑ do", Some(MorphologyErrorKind::InvalidCharacter)),
            ("mi ⸤ do", Some(MorphologyErrorKind::InvalidCharacter)),
            ("mi ⸥ do", Some(MorphologyErrorKind::InvalidCharacter)),
        ];

        for (source, expected_error_kind) in cases {
            let strict = segment_words_with_modifiers_with_options_and_source_id_attempt(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .into_data();
            let permissive = segment_words_with_modifiers_with_options_and_source_id_attempt(
                source, &options, None,
            )
            .into_data();
            match (&strict.result, expected_error_kind) {
                (Ok(_), None) => {}
                (Err(MorphologyError::Invalid { kind, .. }), Some(expected)) => {
                    assert_eq!(*kind, expected, "{source}");
                }
                (actual, expected) => {
                    panic!("unexpected strict behavior for {source}: {actual:?}, {expected:?}");
                }
            }
            assert_eq!(permissive.result, strict.result, "{source}");
            assert!(
                permissive
                    .warnings
                    .iter()
                    .all(|warning| warning.kind != MorphologyWarningKind::IgnoredCharacters),
                "reserved or legacy character produced Advice: {source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn permissive_lexer_still_rejects_unknown_letter_characters() {
        let error = segment_words_with_modifiers_with_options_and_source_id(
            "mi 漢 do",
            &permissive_lexer_options(),
            None,
        )
        .expect_err("Letter-category characters are not ignorable");
        assert_invalid_error(&error, MorphologyErrorKind::InvalidCharacter, 3, 4, None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn permissive_lexer_leaves_zoi_and_laho_payload_text_untouched() {
        let permissive = permissive_lexer_options();
        let unchanged = [
            ("zoi gy !?#🙂 gy", "!?#🙂"),
            ("la'o gy !?#🙂 gy", "!?#🙂"),
            ("zoi gy text gy@tail gy", "text gy@tail"),
            ("la'o gy text gy@tail gy", "text gy@tail"),
        ];
        for (source, expected_payload) in unchanged {
            for mode in [&MorphologyOptions::default(), &permissive] {
                assert_quote_payload_is_not_ignored(source, mode, expected_payload, &[]);
            }
        }
        // The closer search and the closing word ignore the permissive tier,
        // so a boundary before or after the delimiter letters does not close
        // the quote in either mode (#1132).
        let payload_keeps_the_boundary = [
            ("zoi gy @gy gy", "@gy", 1),
            ("la'o gy @gy gy", "@gy", 1),
            ("zoi gy payload@gy gy", "payload@gy", 1),
            ("la'o gy payload@gy gy", "payload@gy", 1),
            ("zoi gy a #gy b gy", "a #gy b", 1),
            ("la'o gy a #gy b gy", "a #gy b", 1),
            ("zoi gy a gy# b gy", "a gy# b", 1),
            ("la'o gy a gy# b gy", "a gy# b", 1),
            ("mi cusku zoi gy. tag: #gy .gy", "tag: #gy", 3),
        ];
        for (source, expected_payload, word_count) in payload_keeps_the_boundary {
            for mode in [&MorphologyOptions::default(), &permissive] {
                let words =
                    segment_words_with_modifiers_with_options_and_source_id(source, mode, None)
                        .unwrap_or_else(|error| panic!("quote parse failed for {source}: {error}"));
                assert_eq!(words.len(), word_count, "{source}");
                let quote = words
                    .iter()
                    .find_map(|word| match word.as_data() {
                        data!(WordLike::DelimitedNonLojbanQuote { quoted_text, .. }) => {
                            Some(quoted_text)
                        }
                        _ => None,
                    })
                    .unwrap_or_else(|| panic!("expected a delimited quote: {source}"));
                assert_eq!(quote.text, expected_payload, "{source}");
                if word_count == 1 {
                    assert_quote_payload_is_not_ignored(source, mode, expected_payload, &[]);
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn permissive_lexer_keeps_lohu_content_and_lehu_delimiter_logic_structured() {
        let source = "lo'u mi @ do le'u klama";
        let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
            source,
            &permissive_lexer_options(),
            None,
        );
        let data = attempt.into_data();
        let words = data.result.expect("valid permissive LOhU quote");
        let [quoted, following] = words.as_slice() else {
            panic!("expected a quote followed by one plain word");
        };
        let data!(WordLike::QuotedWords { quoted_words, .. }) = quoted.as_data() else {
            panic!("expected LOhU quote");
        };
        assert_eq!(
            quoted_words
                .iter()
                .map(|word| word.phonemes().into_string())
                .collect::<Vec<_>>(),
            vec!["mi", "do"]
        );
        assert_eq!(base_phonemes(following).as_deref(), Some("kláma"));
        assert_eq!(
            data.warnings
                .iter()
                .filter(|warning| warning.kind == MorphologyWarningKind::IgnoredCharacters)
                .count(),
            1
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn permissive_lexer_emits_one_counted_advice_at_the_first_ignored_character() {
        let source = "@mi🙂do#";
        let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
            source,
            &permissive_lexer_options(),
            None,
        );
        let data = attempt.into_data();
        data.result.expect("permissive morphology");
        let ignored = data
            .warnings
            .iter()
            .filter(|warning| warning.kind == MorphologyWarningKind::IgnoredCharacters)
            .collect::<Vec<_>>();
        let [ignored] = ignored.as_slice() else {
            panic!("expected exactly one ignored-character Advice");
        };
        assert_eq!(
            ignored.ignored_character_count.map(NonZeroUsize::get),
            Some(3)
        );

        let diagnostic = ignored
            .to_indexed_diagnostic(None, &IndexedSource::borrowed(source))
            .expect("parser warning offsets belong to the source");
        assert_eq!(diagnostic.severity, DiagnosticSeverity::Advice);
        assert_eq!(diagnostic.code, "morphology.advice.ignored-characters");
        assert_eq!(diagnostic.message, "3 non-Lojban characters ignored");
        let label = diagnostic.primary_label();
        assert_eq!(label.span.byte_start, 0);
        assert_eq!(label.span.byte_end, 1);
        assert_eq!(label.span.char_start, 0);
        assert_eq!(label.span.char_end, 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ignored_character_advice_is_absent_without_newly_ignored_characters() {
        let options = permissive_lexer_options();
        for source in ["mi do", "coi! do", "mi - do"] {
            let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
                source, &options, None,
            );
            let data = attempt.into_data();
            data.result.expect("valid morphology");
            assert!(
                data.warnings
                    .iter()
                    .all(|warning| warning.kind != MorphologyWarningKind::IgnoredCharacters),
                "legacy separators must stay silent: {source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn default_morphology_does_not_silently_enable_the_permissive_lexer() {
        let attempt = segment_words_with_modifiers_with_options_and_source_id_attempt(
            "mi @ do",
            &MorphologyOptions::default(),
            None,
        );
        let data = attempt.into_data();
        let error = data
            .result
            .expect_err("the strict default must continue to reject @");
        assert_invalid_error(&error, MorphologyErrorKind::InvalidCharacter, 3, 4, None);
        assert!(data.warnings.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_permissive_morphology_uses_boundaries_without_error_regions() {
        let recovered = segment_words_with_modifiers_recovered_with_options_and_source_id(
            "mi @ do",
            &permissive_lexer_options(),
            None,
        );
        assert_eq!(base_phoneme_texts(&recovered.words), vec!["mi", "do"]);
        assert!(recovered.errors.is_empty());
        assert!(recovered.error_regions.is_empty());
        assert_eq!(
            recovered
                .warnings
                .iter()
                .filter(|warning| warning.kind == MorphologyWarningKind::IgnoredCharacters)
                .count(),
            1
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn phonemes_render_stress_and_glides() {
        let phonemes = Phonemes::from_canonical("bródacoĭ".to_owned()).expect("valid phonemes");
        assert_eq!(phonemes.render(PhonemeRenderOptions::default()), "bródacoĭ");
        assert_eq!(
            phonemes.render(PhonemeRenderOptions {
                mark_stress: StressMark::None,
                mark_glides: GlideMark::None,
            }),
            "brodacoi"
        );
        assert_eq!(
            phonemes.render(PhonemeRenderOptions {
                mark_stress: StressMark::Caps,
                mark_glides: GlideMark::Breve,
            }),
            "brOdacoĭ"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn applies_cbm_dialect_to_morphology_options() {
        let dialect = DialectDefinition {
            cmavo_entries: Vec::new(),
            features: std::collections::BTreeSet::from([DialectFeature::Cbm]),
        };
        let options = MorphologyOptions::default().with_dialect_definition(&dialect);
        assert!(options.cmevla_as_relation_words);
        let words = segment_words_with_modifiers_with_options_and_source_id(
            "mi .alis. do sa broda",
            &options,
            None,
        )
        .expect("valid morphology");
        let phonemes: Vec<_> = words
            .iter()
            .map(|word| base_word(word).expect("base word").phonemes().into_string())
            .collect();
        assert_eq!(phonemes, vec!["bróda".to_owned()]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn applies_case_insensitive_dialect_to_morphology_options() {
        let dialect = DialectDefinition {
            cmavo_entries: Vec::new(),
            features: std::collections::BTreeSet::from([DialectFeature::CaseInsensitive]),
        };
        let options = MorphologyOptions::default().with_dialect_definition(&dialect);
        let words =
            segment_words_with_modifiers_with_options_and_source_id("NALSELTRO", &options, None)
                .expect("valid morphology");
        assert_eq!(base_phonemes(&words[0]).as_deref(), Some("nalséltro"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn applies_combined_dialect_formula_to_morphology_options() {
        let dialect = DialectDefinition {
            cmavo_entries: Vec::new(),
            features: std::collections::BTreeSet::from([DialectFeature::CaseInsensitive]),
        };
        let options = MorphologyOptions::default().with_dialect_definition(&dialect);
        let words =
            segment_words_with_modifiers_with_options_and_source_id("la ITALIAS.", &options, None)
                .expect("valid morphology");
        assert_eq!(base_phonemes(&words[1]).as_deref(), Some("italĭas"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn applies_cmavo_dialect_swaps_in_order() {
        let dialect = DialectDefinition {
            cmavo_entries: vec![
                new!(CmavoDialectEntry::Swap {
                    left: "ce'u".to_owned(),
                    right: "ce".to_owned(),
                }),
                new!(CmavoDialectEntry::Swap {
                    left: "ce'u".to_owned(),
                    right: "ki".to_owned(),
                }),
            ],
            features: std::collections::BTreeSet::new(),
        };
        let options = MorphologyOptions::default().with_dialect_definition(&dialect);

        let words = segment_words_with_modifiers_with_options_and_source_id("ce", &options, None)
            .expect("valid morphology");

        assert_eq!(base_phoneme_texts(&words), vec!["ki"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn applies_cmavo_dialect_expansions() {
        let dialect = DialectDefinition {
            cmavo_entries: vec![new!(CmavoDialectEntry::Expansion {
                source: "la'u".to_owned(),
                replacement: vec!["la'e".to_owned(), "di'u".to_owned()],
            })],
            features: std::collections::BTreeSet::new(),
        };
        let options = MorphologyOptions::default().with_dialect_definition(&dialect);

        let words = segment_words_with_modifiers_with_options_and_source_id("la'u", &options, None)
            .expect("valid morphology");

        assert_eq!(base_phoneme_texts(&words), vec!["la'e", "di'u"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn applies_compiled_non_cmavo_dialect_entries() {
        let dialect =
            jbotci_dialect::parse_dialect_definition("((klama <-> cadzu))").expect("dialect");
        let options = MorphologyOptions::default().with_dialect_definition(&dialect);

        let words =
            segment_words_with_modifiers_with_options_and_source_id("mi klama", &options, None)
                .expect("valid morphology");

        assert_eq!(base_phoneme_texts(&words), vec!["mi", "cádzu"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejects_morphologically_invalid_compiled_dialect_words() {
        let dialect = jbotci_dialect::parse_dialect_definition("((aaa <-> eee))").expect("dialect");

        assert!(
            MorphologyOptions::default()
                .try_with_dialect_definition(&dialect)
                .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn applies_multiple_cmavo_dialect_entries() {
        let dialect = DialectDefinition {
            cmavo_entries: vec![
                new!(CmavoDialectEntry::Expansion {
                    source: "po".to_owned(),
                    replacement: vec!["lo".to_owned(), "su'u".to_owned()],
                }),
                new!(CmavoDialectEntry::Expansion {
                    source: "nei".to_owned(),
                    replacement: vec!["kei".to_owned()],
                }),
                new!(CmavoDialectEntry::Swap {
                    left: "ce'u".to_owned(),
                    right: "ce".to_owned(),
                }),
                new!(CmavoDialectEntry::Swap {
                    left: "ke'a".to_owned(),
                    right: "ki".to_owned(),
                }),
                new!(CmavoDialectEntry::Swap {
                    left: "tu'a".to_owned(),
                    right: "tau".to_owned(),
                }),
                new!(CmavoDialectEntry::Swap {
                    left: "su'o".to_owned(),
                    right: "su".to_owned(),
                }),
            ],
            features: std::collections::BTreeSet::new(),
        };
        let options = MorphologyOptions::default().with_dialect_definition(&dialect);

        let words = segment_words_with_modifiers_with_options_and_source_id(
            "po nei ce ki tau su'o",
            &options,
            None,
        )
        .expect("valid morphology");

        assert_eq!(
            base_phoneme_texts(&words),
            vec!["lo", "su'u", "keĭ", "ce'u", "ke'a", "tu'a", "su"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn decomposes_v0_lujvo_examples() {
        let cases: &[(&str, &[&str])] = &[
            ("gerzda", &["rafsi:ger", "rafsi:zda"]),
            ("sutkla", &["rafsi:sut", "rafsi:kla"]),
            ("ge'urzdani", &["rafsi:ge'u", "hyphen:r", "rafsi:zdani"]),
            ("ba'irgau", &["rafsi:ba'i", "hyphen:r", "rafsi:gaŭ"]),
            ("so'irdja", &["rafsi:so'i", "hyphen:r", "rafsi:dja"]),
            ("ci'artai", &["rafsi:ci'a", "hyphen:r", "rafsi:taĭ"]),
            ("ro'inre'o", &["rafsi:ro'i", "hyphen:n", "rafsi:re'o"]),
            ("baurgri", &["rafsi:baŭ", "hyphen:r", "rafsi:gri"]),
            ("bajyzda", &["rafsi:baj", "hyphen:y", "rafsi:zda"]),
            ("kamykla", &["rafsi:kam", "hyphen:y", "rafsi:kla"]),
            ("papykla", &["rafsi:pap", "hyphen:y", "rafsi:kla"]),
            ("selpa'i", &["rafsi:sel", "rafsi:pa'i"]),
            ("tolsi'arai", &["rafsi:tol", "rafsi:si'a", "rafsi:raĭ"]),
            (
                "jboplijvogau",
                &["rafsi:jbo", "rafsi:pli", "rafsi:jvo", "rafsi:gaŭ"],
            ),
            ("baibra", &["rafsi:baĭ", "rafsi:bra"]),
            ("xlagau", &["rafsi:xla", "rafsi:gaŭ"]),
        ];

        for (source, expected) in cases {
            assert_eq!(lujvo_part_labels(source), *expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cmavo_do_not_have_lujvo_parts() {
        for source in ["mi", "do", "lo"] {
            let words = segment_words_with_modifiers(source).expect("valid morphology");
            let word = base_word(&words[0]).expect("base word");
            assert!(word.lujvo_parts().is_none(), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_equivalence_ignores_spans_and_diacritics_on_words() {
        let mut left = segment_words_with_modifiers("coi").expect("valid morphology");
        let mut right = segment_words_with_modifiers("coi").expect("valid morphology");
        let word = match right[0].as_data() {
            data!(WordLike::PlainWord(word)) => word.clone(),
            _ => panic!("expected bare word"),
        };
        right[0] = WordLike::bare(Word::from_kind(
            word.kind(),
            Phonemes::from_canonical("coĭ".to_owned()).expect("valid phonemes"),
            SourceSpan::new(None, 99, 102, 99, 102).expect("valid span"),
        ));

        assert!(word_like_syntax_eq(&left.remove(0), &right.remove(0)));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strip_diacritics_allows_combining_marks_only() {
        assert_eq!(strip_diacritics("\u{0301}\u{0300}\u{0306}"), "");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn diacritic_helpers_distinguish_glide_preservation_from_folding() {
        let source = "coĭ taŭ bródà\u{0301}";

        assert_eq!(strip_lojban_diacritics(source), "coĭ taŭ broda");
        assert_eq!(fold_lojban_diacritics(source), "coi tau broda");
        assert_eq!(strip_diacritics(source), "coi tau broda");
        assert!(stripped_lojban_diacritics_eq("coĭ", "coĭ"));
        assert!(!stripped_lojban_diacritics_eq("coĭ", "coi"));
        assert!(folded_lojban_diacritics_eq("coĭ", "coi"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_equivalence_ignores_zoi_verbatim_spans_not_text() {
        let left = WordLike::zoi_quote(
            test_word(WordKind::Cmavo, "zoĭ", 0),
            test_word(WordKind::Cmavo, "gy", 4),
            Verbatim::new(
                SourceSpan::new(None, 7, 12, 7, 12).expect("valid span"),
                "broda".to_owned(),
            ),
            test_word(WordKind::Cmavo, "gy", 13),
        );
        let right = WordLike::zoi_quote(
            test_word(WordKind::Cmavo, "zoĭ", 20),
            test_word(WordKind::Cmavo, "gy", 24),
            Verbatim::new(
                SourceSpan::new(None, 27, 32, 27, 32).expect("valid span"),
                "broda".to_owned(),
            ),
            test_word(WordKind::Cmavo, "gy", 33),
        );
        let different_text = WordLike::zoi_quote(
            test_word(WordKind::Cmavo, "zoĭ", 20),
            test_word(WordKind::Cmavo, "gy", 24),
            Verbatim::new(
                SourceSpan::new(None, 27, 32, 27, 32).expect("valid span"),
                "brode".to_owned(),
            ),
            test_word(WordKind::Cmavo, "gy", 33),
        );

        assert!(word_like_syntax_eq(&left, &right));
        assert!(!word_like_syntax_eq(&left, &different_text));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_equivalence_ignores_single_word_quote_verbatim_spans_not_text() {
        let left = WordLike::single_word_quote(
            test_word(WordKind::Cmavo, "zo'oi", 0),
            Verbatim::new(
                SourceSpan::new(None, 6, 11, 6, 11).expect("valid span"),
                "hello".to_owned(),
            ),
        );
        let right = WordLike::single_word_quote(
            test_word(WordKind::Cmavo, "zo'oi", 20),
            Verbatim::new(
                SourceSpan::new(None, 26, 31, 26, 31).expect("valid span"),
                "hello".to_owned(),
            ),
        );
        let different_text = WordLike::single_word_quote(
            test_word(WordKind::Cmavo, "zo'oi", 20),
            Verbatim::new(
                SourceSpan::new(None, 26, 31, 26, 31).expect("valid span"),
                "hullo".to_owned(),
            ),
        );

        assert!(word_like_syntax_eq(&left, &right));
        assert!(!word_like_syntax_eq(&left, &different_text));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_cmavo_dialect_entries_are_rejected() {
        let panic = std::panic::catch_unwind(|| {
            let _ = new!(CmavoDialectEntry::Expansion {
                source: "mi".to_owned(),
                replacement: Vec::new(),
            });
        });
        assert!(panic.is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_deserialization_rejects_invalid_words() {
        let error = serde_json::from_str::<Word>(
            r#"{
                "Cmavo": {
                    "phonemes": "",
                    "span": {
                        "source_id": null,
                        "byte_start": 0,
                        "byte_end": 0,
                        "char_start": 0,
                        "char_end": 0,
                        "start": null,
                        "end": null
                    }
                }
            }"#,
        )
        .expect_err("empty phoneme text must be rejected");

        assert!(
            error
                .to_string()
                .contains("phoneme text must contain a character other than a comma")
        );

        let commas = serde_json::from_str::<Word>(
            r#"{
                "Cmavo": {
                    "phonemes": ",",
                    "span": {
                        "source_id": null,
                        "byte_start": 0,
                        "byte_end": 1,
                        "char_start": 0,
                        "char_end": 1,
                        "start": null,
                        "end": null
                    }
                }
            }"#,
        )
        .expect_err("comma-only phoneme text must be rejected");
        assert!(
            commas.to_string().contains("character other than a comma"),
            "{commas}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_like_deserializes_compact_constructor_json() {
        let word_like = serde_json::from_str::<WordLike>(
            r#"{
                "QuotedWord": {
                    "zo": {"Cmavo": {"phonemes": "zo", "span": {"source_id": null, "byte_start": 0, "byte_end": 2, "char_start": 0, "char_end": 2, "start": null, "end": null}}},
                    "word": {"Cmavo": {"phonemes": "coi", "span": {"source_id": null, "byte_start": 3, "byte_end": 6, "char_start": 3, "char_end": 6, "start": null, "end": null}}}
                }
            }"#,
        )
        .expect("compact constructor JSON should deserialize");

        let data!(WordLike::QuotedWord { zo, word }) = word_like.as_data() else {
            panic!("expected zo quote");
        };
        assert!(zo.is_cmavo(Cmavo::Zo));
        assert_eq!(word.phonemes().as_str(), "coi");
        assert_eq!(word.span().char_start, 3);
        assert_eq!(word.span().char_end, 6);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_like_constructor_rejects_wrong_zo_marker() {
        let panic = std::panic::catch_unwind(|| {
            let _ = WordLike::zo_quote(
                test_word(WordKind::Cmavo, "mi", 0),
                test_word(WordKind::Cmavo, "do", 3),
            );
        });
        assert!(panic.is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_like_constructor_rejects_wrong_bu_marker() {
        let panic = std::panic::catch_unwind(|| {
            let _ = WordLike::letter(
                WordLike::bare(test_word(WordKind::Cmavo, "a", 0)),
                test_word(WordKind::Cmavo, "cu", 2),
            );
        });
        assert!(panic.is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_like_constructor_rejects_unordered_zoi_quote_spans() {
        let panic = std::panic::catch_unwind(|| {
            let _ = WordLike::zoi_quote(
                test_word(WordKind::Cmavo, "zoi", 0),
                test_word(WordKind::Cmavo, "gy", 4),
                Verbatim::new(
                    SourceSpan::new(None, 10, 12, 10, 12).expect("valid test span"),
                    "xx".to_owned(),
                ),
                test_word(WordKind::Cmavo, "gy", 8),
            );
        });
        assert!(panic.is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn word_like_constructor_rejects_mismatched_zoi_quote_delimiters() {
        let panic = std::panic::catch_unwind(|| {
            let _ = WordLike::zoi_quote(
                test_word(WordKind::Cmavo, "zoi", 0),
                test_word(WordKind::Cmavo, "gy", 4),
                Verbatim::new(
                    SourceSpan::new(None, 7, 11, 7, 11).expect("valid test span"),
                    "test".to_owned(),
                ),
                test_word(WordKind::Cmavo, "ly", 12),
            );
        });
        assert!(panic.is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn typed_cmavo_parsing_is_canonical_and_multi_class() {
        assert_eq!(Cmavo::from_text("NÁ'E"), Some(Cmavo::Nahe));
        assert_eq!(Cmavo::from_text("na\u{02bc}e"), Some(Cmavo::Nahe));
        assert_eq!(Cmavo::from_text("na\u{2019}e"), Some(Cmavo::Nahe));
        assert_eq!(Cmavo::from_text("nahe"), Some(Cmavo::Nahe));
        assert_eq!(Cmavo::Nahe.canonical_text(), "na'e");
        assert!(Selmaho::Nahe.contains(Cmavo::Nahe));
        assert_eq!(Cmavo::Nahe.primary_selmaho(), Some(Selmaho::Nahe));

        assert!(Selmaho::Ja.contains(Cmavo::Je));
        assert!(Selmaho::Jehi.contains(Cmavo::Je));
        assert_eq!(Cmavo::Je.primary_selmaho(), Some(Selmaho::Ja));

        let word = test_word(WordKind::Cmavo, "na'e", 0);
        assert_eq!(word.selmaho_kind(), Some(Selmaho::Nahe));
        assert_eq!(word.selmaho(), Some("NAhE"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn canonical_text_folds_latin_apostrophe_spellings() {
        assert_eq!(canonicalize_text("nahe"), "na'e");
        assert_eq!(canonicalize_text("NA\u{02bc}E"), "na'e");
        assert_eq!(canonicalize_text("nA\u{2019}e"), "na'e");
        assert_eq!(canonicalize_text("TA'Á,kla"), "ta'akla");
        assert_eq!(canonicalize_text("co\u{2018}a"), "co\u{2018}a");
        assert_eq!(canonicalize_text(""), "");
        assert_eq!(canonicalize_text(","), "");
        assert_eq!(canonicalize_text(",,"), "");
        assert_eq!(canonicalize_text("\u{0301}"), "");
        assert_eq!(canonicalize_text("\u{0300}"), "");
        assert_eq!(canonicalize_text("\u{0306}"), "");
        assert_eq!(canonicalize_text(",,\u{0301}"), "");
        assert_eq!(normalize_lojban_input_text(","), None);
        assert_eq!(normalize_lojban_input_text(",,"), None);
        assert_eq!(normalize_lojban_input_text("\u{0301}"), None);
        assert_eq!(normalize_lojban_input_text("da,").as_deref(), Some("da"));
        assert!(Phonemes::from_canonical(",".to_owned()).is_err());
        assert!(Phonemes::from_canonical(",,".to_owned()).is_err());
        let comma_word = test_word(WordKind::Cmevla, "d,an", 0);
        assert_eq!(comma_word.canonical_phonemes(), "dan");
        assert!(canonical_text_eq("nahe", "na'e"));
        assert!(canonical_text_eq("nuhempcr", "nu'empcr"));
        assert!(!canonical_text_eq("jo\u{2018}a", "jo'a"));
        assert!(canonical_text_is_all("ý,y", 'y'));
        assert!(!canonical_text_is_all("yhy", 'y'));

        let lujvo = parse_lujvo_word_parts("ta'akla");
        assert!(lujvo.is_some());
        for word in ["TA'Á,kla", "ta\u{02bc}akla", "ta\u{2019}akla", "tahakla"] {
            assert_eq!(parse_lujvo_word_parts(word), lujvo, "{word}");
        }

        let cmevla = parse_name_rafsi_plans("ta'arklam", &CancellationToken::never()).unwrap();
        assert_eq!(cmevla.len(), 1);
        for word in [
            "TA'Á,rklam",
            "ta\u{02bc}arklam",
            "ta\u{2019}arklam",
            "taharklam",
        ] {
            assert_eq!(
                parse_name_rafsi_plans(word, &CancellationToken::never()).unwrap(),
                cmevla,
                "{word}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_cmavo_round_trips_through_canonical_text() {
        assert_eq!(Cmavo::ALL.len(), Cmavo::Zy as usize + 1);
        for (expected_index, cmavo) in Cmavo::ALL.iter().copied().enumerate() {
            assert_eq!(cmavo as usize, expected_index);
            assert_eq!(
                Cmavo::from_text(cmavo.canonical_text()),
                Some(cmavo),
                "{cmavo:?} canonical text does not map back to the same variant"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn quote_opener_classifier_covers_every_morphology_quote_form() {
        let actual = Cmavo::ALL
            .iter()
            .copied()
            .filter(|cmavo| cmavo.is_quote_opener())
            .collect::<std::collections::BTreeSet<_>>();
        let expected = std::collections::BTreeSet::from([
            Cmavo::Lohai,
            Cmavo::Sahai,
            Cmavo::Lehai,
            Cmavo::Lohu,
            Cmavo::Zoi,
            Cmavo::Laho,
            Cmavo::Zo,
            Cmavo::Mahoi,
            Cmavo::Zohoi,
            Cmavo::Lahoi,
            Cmavo::Rahoi,
            Cmavo::Mehoi,
        ]);

        assert_eq!(actual, expected);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_selmaho_round_trips_through_name() {
        for selmaho in Selmaho::ALL.iter().copied() {
            assert_eq!(
                Selmaho::from_name(selmaho.name()),
                Some(selmaho),
                "{selmaho:?} name does not map back to the same variant"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn selmaho_all_is_complete_and_ordered_for_primary_precedence() {
        assert_eq!(Selmaho::ALL.len(), Selmaho::Zoi as usize + 1);
        for (expected_index, selmaho) in Selmaho::ALL.iter().copied().enumerate() {
            assert_eq!(selmaho as usize, expected_index);
            assert_eq!(
                Selmaho::ALL
                    .iter()
                    .copied()
                    .filter(|entry| *entry == selmaho)
                    .count(),
                1,
                "{selmaho:?} appears more than once in Selmaho::ALL"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn restored_cmavo_belong_to_exactly_one_class() {
        let cases = [
            (Cmavo::Bihe, "BIhE"),
            (Cmavo::Bo, "BO"),
            (Cmavo::Boi, "BOI"),
            (Cmavo::Cei, "CEI"),
            (Cmavo::Daho, "DAhO"),
            (Cmavo::Doi, "DOI"),
            (Cmavo::Dohu, "DOhU"),
            (Cmavo::Fehe, "FEhE"),
            (Cmavo::Fehu, "FEhU"),
            (Cmavo::Fiho, "FIhO"),
            (Cmavo::Foi, "FOI"),
            (Cmavo::Fuhe, "FUhE"),
            (Cmavo::Fuho, "FUhO"),
            (Cmavo::Gehu, "GEhU"),
            (Cmavo::Jai, "JAI"),
            (Cmavo::Ke, "KE"),
            (Cmavo::Kehe, "KEhE"),
            (Cmavo::Kei, "KEI"),
            (Cmavo::Ki, "KI"),
            (Cmavo::Kuhe, "KUhE"),
            (Cmavo::Kuho, "KUhO"),
            (Cmavo::Luhu, "LUhU"),
            (Cmavo::Maho, "MAhO"),
            (Cmavo::Me, "ME"),
            (Cmavo::Mehu, "MEhU"),
            (Cmavo::Mohe, "MOhE"),
            (Cmavo::Nahu, "NAhU"),
            (Cmavo::Nihe, "NIhE"),
            (Cmavo::Nuha, "NUhA"),
            (Cmavo::Nuhi, "NUhI"),
            (Cmavo::Nuhu, "NUhU"),
            (Cmavo::Peho, "PEhO"),
            (Cmavo::Raho, "RAhO"),
            (Cmavo::Sehu, "SEhU"),
            (Cmavo::Tei, "TEI"),
            (Cmavo::Tehu, "TEhU"),
            (Cmavo::Tuhu, "TUhU"),
            (Cmavo::Vuho, "VUhO"),
            (Cmavo::Zihe, "ZIhE"),
        ];
        for (cmavo, name) in cases {
            let membership = Selmaho::ALL
                .iter()
                .copied()
                .filter(|selmaho| selmaho.contains(cmavo))
                .map(Selmaho::name)
                .collect::<Vec<_>>();
            assert_eq!(membership, vec![name], "{}", cmavo.canonical_text());
            assert_eq!(cmavo.primary_selmaho().map(Selmaho::name), Some(name));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn typed_cmavo_checks_are_only_for_bare_cmavo_words() {
        let cmavo = test_word(WordKind::Cmavo, "zo", 0);
        let quoted = test_word(WordKind::Cmavo, "coi", 3);
        let word_like = WordLike::zo_quote(cmavo, quoted);

        assert_eq!(word_like.bare_word(), None);
        assert_eq!(word_like.cmavo(), None);
        assert!(!word_like.is_cmavo(Cmavo::Zo));
        assert!(!word_like.is_selmaho(Selmaho::Zo));

        let bare = WordLike::bare(test_word(WordKind::Cmavo, "zo", 0));
        assert_eq!(bare.bare_word().and_then(Word::cmavo), Some(Cmavo::Zo));
        assert!(bare.is_cmavo(Cmavo::Zo));
        assert!(bare.is_selmaho(Selmaho::Zo));
        assert!(bare.is_one_of_selmaho(&[Selmaho::A, Selmaho::Zo]));

        let letter = WordLike::letter(
            WordLike::bare(test_word(WordKind::Cmavo, "zo", 0)),
            test_word(WordKind::Cmavo, "bu", 3),
        );
        assert_eq!(letter.cmavo(), None);
        assert!(!letter.is_cmavo(Cmavo::Zo));

        let zei_lujvo = WordLike::zei_lujvo(
            WordLike::bare(test_word(WordKind::Cmavo, "zo", 0)),
            test_word(WordKind::Cmavo, "zei", 3),
            test_word(WordKind::Cmavo, "coi", 7),
        );
        assert_eq!(zei_lujvo.cmavo(), None);
        assert!(!zei_lujvo.is_cmavo(Cmavo::Zo));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn segments_mahoi_as_a_distinct_selmaho_quote() {
        let words = segment_words_with_modifiers("ma'oi ba").expect("valid MAhOI quote");
        let [word_like] = words.as_slice() else {
            panic!("MAhOI and its target must form one morphology token: {words:?}");
        };
        let data!(WordLike::SelmahoQuotedWord { mahoi, word }) = word_like.as_data() else {
            panic!("MAhOI must not be represented as a literal ZO quote: {word_like:?}");
        };

        assert_eq!(mahoi.cmavo(), Some(Cmavo::Mahoi));
        assert_eq!(word.cmavo(), Some(Cmavo::Ba));
        assert_eq!(word_like.quote_marker_cmavo(), Some(Cmavo::Mahoi));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn quote_marker_cmavo_checks_quote_markers_only() {
        let zo_quote = WordLike::zo_quote(
            test_word(WordKind::Cmavo, "zo", 0),
            test_word(WordKind::Cmavo, "coi", 3),
        );
        assert_eq!(zo_quote.quote_marker_cmavo(), Some(Cmavo::Zo));
        assert!(zo_quote.is_quote_marker_cmavo(Cmavo::Zo));
        assert!(!zo_quote.is_cmavo(Cmavo::Zo));

        let zoi_quote = WordLike::zoi_quote(
            test_word(WordKind::Cmavo, "zoi", 0),
            test_word(WordKind::Cmavo, "gy", 4),
            Verbatim::new(
                SourceSpan::new(None, 7, 11, 7, 11).expect("valid test span"),
                "test".to_owned(),
            ),
            test_word(WordKind::Cmavo, "gy", 12),
        );
        assert_eq!(zoi_quote.quote_marker_cmavo(), Some(Cmavo::Zoi));

        let lohu_quote = WordLike::lohu_quote(
            test_word(WordKind::Cmavo, "lo'u", 0),
            vec![test_word(WordKind::Cmavo, "coi", 5)],
            test_word(WordKind::Cmavo, "le'u", 9),
        );
        assert_eq!(lohu_quote.quote_marker_cmavo(), Some(Cmavo::Lohu));

        let single_word_quote = WordLike::single_word_quote(
            test_word(WordKind::Cmavo, "zo'oi", 0),
            Verbatim::new(
                SourceSpan::new(None, 6, 11, 6, 11).expect("valid test span"),
                "hello".to_owned(),
            ),
        );
        assert_eq!(single_word_quote.quote_marker_cmavo(), Some(Cmavo::Zohoi));

        let letter = WordLike::letter(
            WordLike::bare(test_word(WordKind::Cmavo, "a", 0)),
            test_word(WordKind::Cmavo, "bu", 2),
        );
        assert_eq!(letter.quote_marker_cmavo(), None);
    }

    #[requires(true)]
    #[ensures(ret.permissive_lexer)]
    fn permissive_lexer_options() -> MorphologyOptions {
        MorphologyOptions::default().with_dialect_definition(&DialectDefinition {
            cmavo_entries: Vec::new(),
            features: std::collections::BTreeSet::from([DialectFeature::PermissiveLexer]),
        })
    }

    #[requires(!phonemes.is_empty())]
    #[ensures(ret.kind() == kind)]
    fn test_word(kind: WordKind, phonemes: &str, byte_start: usize) -> Word {
        let byte_end = byte_start + phonemes.len();
        let char_end = byte_start + phonemes.chars().count();
        Word::from_kind(
            kind,
            Phonemes::from_canonical(phonemes.to_owned()).expect("valid test phonemes"),
            SourceSpan::new(None, byte_start, byte_end, byte_start, char_end)
                .expect("valid test span"),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn base_word(word: &WordLike) -> Option<&Word> {
        match word.as_data() {
            data!(WordLike::PlainWord(word)) => Some(word),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn base_phonemes(word: &WordLike) -> Option<String> {
        base_word(word).map(|word| word.phonemes().into_string())
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|text| !text.is_empty()))]
    fn base_phoneme_texts(words: &[WordLike]) -> Vec<String> {
        words
            .iter()
            .map(|word| base_phonemes(word).expect("base word"))
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_quote_payload_is_not_ignored(
        source: &str,
        mode: &MorphologyOptions,
        expected_payload: &str,
        following: &[&str],
    ) {
        let attempt =
            segment_words_with_modifiers_with_options_and_source_id_attempt(source, mode, None);
        let data = attempt.into_data();
        let words = data
            .result
            .unwrap_or_else(|error| panic!("quote parse failed for {source}: {error}"));
        assert_eq!(words.len(), 1 + following.len(), "{source}");
        let data!(WordLike::DelimitedNonLojbanQuote { quoted_text, .. }) = words[0].as_data()
        else {
            panic!("expected delimited quote: {source}");
        };
        assert_eq!(quoted_text.text, expected_payload, "{source}");
        assert_eq!(
            &source[quoted_text.span.byte_start..quoted_text.span.byte_end],
            expected_payload,
            "{source}"
        );
        for (word, expected) in words[1..].iter().zip(following) {
            assert_eq!(base_phonemes(word).as_deref(), Some(*expected), "{source}");
        }
        assert!(
            data.warnings
                .iter()
                .all(|warning| warning.kind != MorphologyWarningKind::IgnoredCharacters),
            "quote payload characters must not be counted as ignored: {source}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_invalid_error(
        error: &MorphologyError,
        expected_kind: MorphologyErrorKind,
        expected_start: usize,
        expected_end: usize,
        expected_context: Option<MorphologyContextKind>,
    ) {
        let MorphologyError::Invalid {
            kind,
            char_start,
            char_end,
            context,
            ..
        } = error
        else {
            panic!("expected invalid morphology error, got {error:?}");
        };
        assert_eq!(*kind, expected_kind);
        assert_eq!(*char_start, expected_start);
        assert_eq!(*char_end, expected_end);
        assert_eq!(
            context.as_ref().map(|context| context.kind),
            expected_context
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cmevla_rafsi_chain_needs_no_hyphen_to_be_a_candidate() {
        // `fek` + `lat` and `jet` + `rok` both bond with nothing between
        // them, so nothing in the spelling marks the seam and the split has
        // to be found by bonding the rafsi back together. `jetrok` is the
        // #190 word; `feklat` is #914, and only its second rafsi starting
        // with something other than `r` ever told them apart.
        for (source, expected) in [
            ("feklat", ["rafsi:fek", "rafsi:lat"]),
            ("jetrok", ["rafsi:jet", "rafsi:rok"]),
        ] {
            let candidates = cmevla_lujvo_part_candidate_labels(source);
            assert!(
                candidates.contains(&expected.map(str::to_owned).to_vec()),
                "{source}: {candidates:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cmevla_may_leave_out_the_hyphen_before_an_r_initial_rafsi() {
        // `bau` and `rok` bond as `bau` + `n` + `rok`, because a lujvo would
        // otherwise fall apart at the seam. A cmevla ends in a consonant and
        // holds together without it, so the written `baurok` is still those
        // two rafsi.
        assert!(
            cmevla_lujvo_part_candidate_labels("baurok")
                .contains(&vec!["rafsi:bau".to_owned(), "rafsi:rok".to_owned()]),
            "{:?}",
            cmevla_lujvo_part_candidate_labels("baurok")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cmevla_candidate_must_spell_what_bonding_its_rafsi_produces() {
        // Dropping the hyphen is licensed for the `r`-hyphen alone. `bau`
        // and `kak` bond as `baurkak`, so the perfectly pronounceable
        // `baukak` is not those two rafsi written together; neither is
        // `bakkak`, which `bak` and `kak` bond into as `bakykak`.
        for rejected in ["baukak", "bakkak"] {
            assert_eq!(
                cmevla_lujvo_part_candidate_labels(rejected),
                Vec::<Vec<String>>::new(),
                "{rejected}"
            );
        }
        assert!(
            cmevla_lujvo_part_candidate_labels("baurkak").contains(&vec![
                "rafsi:bau".to_owned(),
                "hyphen:r".to_owned(),
                "rafsi:kak".to_owned(),
            ]),
            "{:?}",
            cmevla_lujvo_part_candidate_labels("baurkak")
        );
        assert!(
            cmevla_lujvo_part_candidate_labels("bakykak").contains(&vec![
                "rafsi:bak".to_owned(),
                "hyphen:y".to_owned(),
                "rafsi:kak".to_owned(),
            ]),
            "{:?}",
            cmevla_lujvo_part_candidate_labels("bakykak")
        );
    }

    #[requires(!source.is_empty())]
    #[ensures(ret.iter().all(|labels| !labels.is_empty()))]
    fn cmevla_lujvo_part_candidate_labels(source: &str) -> Vec<Vec<String>> {
        parse_name_rafsi_plans(source, &CancellationToken::never())
            .unwrap()
            .into_iter()
            .filter_map(|plan| plan.parts())
            .map(|parts| parts.iter().map(jvopau_label).collect())
            .collect()
    }

    #[requires(!source.is_empty())]
    #[ensures(ret.iter().all(|label| !label.is_empty()))]
    fn lujvo_part_labels(source: &str) -> Vec<String> {
        let words = segment_words_with_modifiers(source).expect("valid morphology");
        let word = base_word(&words[0]).expect("base word");
        word.lujvo_parts()
            .expect("lujvo parts")
            .iter()
            .map(jvopau_label)
            .collect()
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn jvopau_label(part: &LujvoPart) -> String {
        match part {
            LujvoPart::Rafsi(phonemes) => format!("rafsi:{}", render_unstressed(phonemes)),
            LujvoPart::Hyphen(phonemes) => format!("hyphen:{}", render_unstressed(phonemes)),
        }
    }

    #[requires(!source.is_empty())]
    #[ensures(ret.iter().all(|syllable| !syllable.is_empty()))]
    fn pronunciation_syllables_for_test(source: &str) -> Vec<String> {
        let phonemes = Phonemes::from_canonical(source.to_owned()).expect("valid phonemes");
        pronunciation_syllables(&phonemes).expect("syllabified phonemes")
    }

    #[requires(!phonemes.as_str().is_empty())]
    #[ensures(!ret.is_empty())]
    fn render_unstressed(phonemes: &Phonemes) -> String {
        phonemes.render(PhonemeRenderOptions {
            mark_stress: StressMark::None,
            mark_glides: GlideMark::Breve,
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn all_word_like_variants_round_trip_through_serde_json() {
        let samples = [
            "klama",
            "zo broda",
            "ma'oi ui",
            "zoi gy hello gy",
            "lo'u mi klama le'u",
            "lo'ai mi sa'ai do le'ai",
            "la'oi foo",
            ".abu",
            "broda zei brode",
        ];
        for source in samples {
            let words = segment_words_with_modifiers(source).expect("valid morphology");
            assert_eq!(words.len(), 1, "expected 1 WordLike for {source:?}");
            let encoded = serde_json::to_string(&words[0]).expect("serialize WordLike");
            let decoded: WordLike = serde_json::from_str(&encoded).expect("deserialize WordLike");
            assert_eq!(decoded, words[0], "round-trip mismatch for {source:?}");
        }
    }
}
