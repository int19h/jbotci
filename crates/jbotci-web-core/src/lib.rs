#![recursion_limit = "1024"]

//! Shared web/API view models and gentufa parser facade.

#[cfg(test)]
mod cancellation_tests;
#[cfg(test)]
mod compound_tests;
pub mod morphology_reports;

pub use morphology_reports::{
    VlaseiAnalysis, VlataiReport, analyze_vlasei_indexed, analyze_vlatai, possible_rafsi_for_gismu,
    vlatai_diagnostics, vlatai_indexed_diagnostics,
};

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::sync::Arc;

#[allow(unused_imports)]
use bityzba::{
    data, ensures, expensive_ensures, expensive_invariant, expensive_requires, invariant, new,
    requires,
};
use jbotci_cll::{
    CllBlock, CllError, CllExample, CllIndexEntryData, CllIndexPath, CllPageReferenceCollector,
    CllPageReferences, CllParagraphRole, CllSearchChunkKind, CllSection, CuktaSearchMode,
    CuktaSearchWindow, CuktaTargetFilter, DEFAULT_CUKTA_SECTION_ID, DEFAULT_CUKTA_WEB_RESULT_COUNT,
    MAX_CUKTA_RESULT_COUNT, chrestomathy_section_parse_href, cll_index_entries, cll_index_entry_id,
    cll_index_see_position, cll_lookup_section, cll_next_section_id, cll_numbered_title,
    cll_previous_section_id, cll_resolve_section_reference, cll_search_all_chunks,
    cll_search_chunk_href, cll_section_chapter_title, cll_section_prelude_blocks, cukta_search,
    embedded_cll_site, format_section_display_title, truncate_preview,
};
use jbotci_diagnostics::{
    Diagnostic, DiagnosticNoteMode, DiagnosticPhase, DiagnosticSeverity,
    diagnostic_text_segments_text,
};
use jbotci_dialect::{DialectDefinition, parse_dialect_definition};
pub use jbotci_dictionary::EntryIndex;
use jbotci_dictionary::{Dictionary, DictionaryEntry, LookupKey, WordType};
use jbotci_embedding_inputs::embedding_input_corpus_json;
use jbotci_gentufa::{
    AppliedGentufaCompound, GentufaCompoundKind, GentufaCompoundLayout, GentufaCompoundMember,
    GentufaCompoundSpec, block_annotation_recipients, generated_model_blocks_layout_with_compounds,
    generated_model_blocks_layout_with_references as generated_syntax_blocks_layout_with_references,
    range_from_span as web_range_from_source_span, recovered_generated_model_blocks_layout,
    recovered_generated_model_blocks_layout_with_compounds, reference_label_from_output,
    reference_stem_spelling,
};
pub use jbotci_gentufa::{
    DEFAULT_GENTUFA_PNG_SCALE, GentufaBlockAnnotation, GentufaBlockOptions, GentufaBlockRole,
    GentufaOrthography, ReferenceLabel, ReferenceMarkerKey, ReferenceMarkerRole,
    ReferenceMarkerSource, ReferenceMarkerSourceData, ReferenceSlotLabel, WebSourceRange,
    reference_slot_display_text, reference_stem_display_text,
};
pub use jbotci_gimfihi::{
    CollisionScope, GIMFIHI_DEFAULT_COUNT, GIMFIHI_MAX_COUNT, GIMFIHI_MAX_WEIGHT,
    GIMFIHI_MIN_WEIGHT, GimfihiCandidate, GimfihiOutput, GimfihiPreset, GimfihiScorer, GismuShape,
    RafsiAvailability, RafsiAvailabilityData, RafsiCandidate, RafsiClaimKind, ResolvedSource,
    ResolvedSourceWord, all_presets, resolve_source_word,
};
use jbotci_gimfihi::{
    GimfihiError, GimfihiRequest, GimfihiSourceInput, compose_gismu, default_shapes,
    normalized_source_language, parse_collision_scope, parse_preset, parse_shape, parse_weight,
    prepare_source_word, preset_language_suggestions, validate_source_word,
};
use jbotci_interrupt::CancellationToken;
use jbotci_jvozba::{
    JvozbaInput as JvozbaSourceInput, JvozbaMode, JvozbaSegment, JvozbaSegmentKind,
    build_best_jvozba_detailed, entry_can_enter_jvozba_pane, fixed_rafsi_can_enter_jvozba_pane,
    word_can_enter_jvozba_pane,
};
use jbotci_morphology::{
    MorphologyOptions, PhonemeRenderOptions, RecoveredMorphologySegmentation, WordKey, WordLike,
    normalize_lojban_input_text,
    segment_words_with_modifiers_recovered_with_options_and_source_id_attempt,
};
use jbotci_output::{
    BracketRenderOptions, BracketSourceFragment, BracketSourceFragmentRole, BracketSourceRange,
    DefinitionPlaceMap, GlyphStyle, OutputError, ReferenceAnnotationSourceData,
    ReferenceDisplayModel, SourceSurface, TreeRenderOptions,
    format_definition_line_with_indexed_places, generated_reference_display,
    indexed_place_spans_for_definition_line, indexed_place_spans_for_notes_line,
    ipa_morphology_text, phoneme_render_options_for_orthography,
    pretty_generated_model_source_fragment_pair_with_options,
    pretty_recovered_syntax_source_fragment_pair_with_options,
};
use jbotci_phonetic::lojban_text_to_ipa;
use jbotci_search::compounds::{
    CompoundBarrier, ParsedCompoundKind, ParsedCompoundMatch, compound_cards, recognize_compounds,
};
use jbotci_search::vlacku::{
    DEFAULT_VLACKU_RESULT_COUNT, ParsedWordDictionaryMatch, VlackuCard, VlackuRequest,
    VlackuSearchOptions, WordTypeFilter, dictionary_entry_card,
    dictionary_entry_passes_vlacku_entry_filters, dictionary_entry_passes_vlacku_filters,
    dictionary_matches_for_word_likes, format_vote_display, grouped_word_type_filter_key,
    is_brivla_like, normalize_word_type_filter, run_vlacku_requests,
    vlacku_headword_has_morphology,
};
use jbotci_semantics::references::{
    GeneratedReferenceAnalysis, RawSyntaxNodeId, SelbriPlaceFrameId,
};
use jbotci_source::{IndexedSource, ScalarOffset, SourceId};
use jbotci_syntax::{
    ParseOptions, RecoveredSyntaxParse, SyntaxParseEntry, SyntaxRecoveryParse,
    SyntaxRecoveryParseData, parse_syntax_entry_with_recovery_indexed,
};
use math_core::{LatexToMathML, MathCoreConfig, MathDisplay};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub type ReferenceMarker = jbotci_gentufa::ReferenceMarker<ReferenceTooltip>;
pub type GentufaBlock = jbotci_gentufa::GentufaBlock<DictionaryTooltipCard, ReferenceTooltip>;
pub type GentufaBlocksLayout =
    jbotci_gentufa::GentufaBlocksLayout<DictionaryTooltipCard, ReferenceTooltip>;
type BareReferenceMarker = jbotci_gentufa::ReferenceMarker<()>;
type BareGentufaBlock = jbotci_gentufa::GentufaBlock<DictionaryTooltipCard, ()>;
type BareGentufaBlocksLayout = jbotci_gentufa::GentufaBlocksLayout<DictionaryTooltipCard, ()>;

#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GentufaWebViewMode {
    #[default]
    Blocks,
    Tree,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GentufaTextOutput {
    #[default]
    Groups,
    Plain,
    Mekso,
    Ipa,
}

impl GentufaTextOutput {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn query_value(self) -> &'static str {
        match self {
            Self::Groups => "groups",
            Self::Plain => "plain",
            Self::Mekso => "mekso",
            Self::Ipa => "ipa",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn tab_id(self) -> &'static str {
        match self {
            Self::Groups => "gentufa-text-tab-groups",
            Self::Plain => "gentufa-text-tab-plain",
            Self::Mekso => "gentufa-text-tab-mekso",
            Self::Ipa => "gentufa-text-tab-ipa",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn tab_title(self) -> &'static str {
        match self {
            Self::Groups => "Brackets around each grammatical group",
            Self::Plain => "Normalized text without brackets",
            Self::Mekso => "Normalized text with inline math",
            Self::Ipa => "Pronunciation",
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn tab_label(self) -> &'static str {
        match self {
            Self::Groups => "groups",
            Self::Plain => "plain",
            Self::Mekso => "mekso",
            Self::Ipa => "IPA",
        }
    }
}

pub const DEFAULT_GENTUFA_TEXT: &str = "zgadi fa lonu ro lo prenu goi ko'a cu troci lonu ko'a tarti loka ce'u xendo je cnikansa ro lo jmive kei ta'i lo racli";

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct GentufaWebOptions {
    pub dialect: Option<String>,
    pub view_mode: GentufaWebViewMode,
    // The serialized name stays `script`, so the wire format does not change.
    #[serde(rename = "script")]
    pub orthography: GentufaOrthography,
    pub show_elided: bool,
    pub show_glosses: bool,
    #[serde(default = "default_true")]
    pub show_compounds: bool,
    pub show_definitions: bool,
    pub error_context_depth: usize,
    pub phonemes: PhonemeRenderOptions,
}

impl Default for GentufaWebOptions {
    #[requires(true)]
    #[ensures(ret.view_mode == GentufaWebViewMode::Blocks)]
    #[ensures(ret.orthography == GentufaOrthography::Latin)]
    fn default() -> Self {
        Self {
            dialect: None,
            view_mode: GentufaWebViewMode::Blocks,
            orthography: GentufaOrthography::Latin,
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
            show_definitions: false,
            error_context_depth: 1,
            phonemes: PhonemeRenderOptions::default(),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GentufaWebState {
    pub text: String,
    pub dialect: Option<String>,
    pub view_mode: GentufaWebViewMode,
    #[serde(default)]
    pub output: GentufaTextOutput,
    pub show_elided: bool,
    pub show_glosses: bool,
    #[serde(default = "default_true")]
    pub show_compounds: bool,
}

impl Default for GentufaWebState {
    #[requires(true)]
    #[ensures(ret.text.is_empty())]
    #[ensures(ret.view_mode == GentufaWebViewMode::Blocks)]
    fn default() -> Self {
        Self {
            text: String::new(),
            dialect: None,
            view_mode: GentufaWebViewMode::Blocks,
            output: GentufaTextOutput::Groups,
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
        }
    }
}

#[requires(true)]
#[ensures(ret)]
fn default_true() -> bool {
    true
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct GentufaWebRequest {
    pub text: String,
    pub options: GentufaWebOptions,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
pub enum GentufaExportFormat {
    Png,
    Svg,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub struct GentufaWebExport {
    pub content_type: String,
    pub bytes: Vec<u8>,
    pub width: Option<usize>,
    pub height: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub struct GentufaWebExportRequest {
    pub state: GentufaWebState,
    pub orthography: GentufaOrthography,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "kebab-case")]
#[invariant(::Blank => true)]
#[invariant(::Success(_) => true)]
#[invariant(::Error(_) => true)]
pub enum GentufaWebResult {
    Blank,
    Success(GentufaSuccess),
    Error(GentufaError),
}

/// Pronunciation for one successful gentufa parse.
///
/// Absence is JSON null. Erasure can leave a successful parse with no
/// surviving word, and that parse has no pronunciation to show.
#[invariant(::Pronunciation(text) => !text.is_empty())]
#[invariant(::Absence => true)]
#[invariant(::Error { message } => !message.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(untagged)]
pub enum GentufaIpaText {
    Pronunciation(String),
    Absence,
    Error { message: String },
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GentufaSuccess {
    pub ipa_text: GentufaIpaText,
    pub surface_text: String,
    pub brackets_text: String,
    pub bracket_fragments: Vec<GentufaBracketFragment>,
    #[serde(default)]
    pub plain_fragments: Vec<GentufaBracketFragment>,
    #[serde(default)]
    pub mekso_presentation: Option<GentufaMeksoPresentation>,
    #[serde(default)]
    pub mekso_error: Option<String>,
    pub blocks_layout: GentufaBlocksLayout,
    pub tree_rows: Vec<GentufaTreeRow>,
    pub diagnostics: Vec<Diagnostic>,
    pub features: WebFeatureAvailability,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GentufaMeksoPresentation {
    pub runs: Vec<GentufaMeksoRun>,
}

#[invariant(::Plain { .. } => true)]
#[invariant(::Formula { linear, markdown, .. } =>
    !linear.is_empty() && markdown.len() > 2 && markdown.starts_with('$') && markdown.ends_with('$'))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum GentufaMeksoRun {
    Plain {
        fragments: Vec<GentufaBracketFragment>,
    },
    Formula {
        /// Whether plain writes a space before the words of the formula.
        space_before: bool,
        original: Vec<GentufaBracketFragment>,
        expression: jbotci_output::mekso::MeksoExpr,
        linear: String,
        /// The inline Markdown math that the CLI mekso output prints for
        /// this formula, byte for byte.
        markdown: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct GentufaError {
    pub phase: Option<DiagnosticPhase>,
    pub message: String,
    pub diagnostics: Vec<Diagnostic>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct WebFeatureAvailability {
    pub gentufa: bool,
    pub cukta: bool,
    pub vlacku: bool,
    pub glosses: bool,
    pub definitions: bool,
    pub rafsi_breakdown: bool,
}

impl Default for WebFeatureAvailability {
    #[requires(true)]
    #[ensures(ret.gentufa)]
    #[ensures(ret.cukta)]
    #[ensures(ret.vlacku)]
    fn default() -> Self {
        Self {
            gentufa: true,
            cukta: true,
            vlacku: true,
            glosses: false,
            definitions: false,
            rafsi_breakdown: false,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
#[invariant(::Text { .. } => true)]
#[invariant(::Span { .. } => true)]
pub enum GentufaBracketFragment {
    Text {
        text: String,
        #[serde(default, skip_serializing_if = "GentufaBlockRole::is_normal")]
        role: GentufaBlockRole,
    },
    Span {
        color: Option<String>,
        href: Option<String>,
        tooltip: Option<DictionaryTooltipCard>,
        children: Vec<GentufaBracketFragment>,
    },
}

#[invariant(!word.is_empty())]
#[invariant(self.word_type.as_ref().is_none_or(|word_type| !word_type.trim().is_empty()))]
#[invariant(self.word_type.is_some() == self.word_type_key.is_some())]
#[invariant(self.selmaho.is_none() || self.word_type.is_some())]
#[invariant(!self.known || self.word_type.is_some())]
#[invariant(*known || definition.is_empty())]
#[invariant(components.is_empty()
    || (!*known && word_type_key.as_deref() == Some("lujvo"))
    || decomposition.iter().any(|piece| piece.kind == VlackuCompositionPieceKind::FuivlaRafsi))]
#[invariant(*invalid_lojban_word -> (*known && ipa.is_none() && decomposition.is_empty() && components.is_empty() && !*can_add_to_jvozba))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct DictionaryTooltipCard {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_index: Option<EntryIndex>,
    pub word: String,
    #[serde(default = "default_true", skip_serializing_if = "is_true")]
    pub known: bool,
    #[serde(default)]
    pub invalid_lojban_word: bool,
    pub display_word: String,
    pub href: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_type_key: Option<String>,
    pub selmaho: Option<String>,
    pub ipa: Option<String>,
    pub similarity: Option<String>,
    pub votes: VlackuVoteDisplay,
    pub rafsi: Vec<String>,
    pub glosses: Vec<String>,
    pub definition: Vec<VlackuInline>,
    pub notes: Vec<VlackuInline>,
    pub decomposition: Vec<VlackuCompositionPiece>,
    pub can_add_to_jvozba: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub components: Vec<DictionaryTooltipComponentCard>,
}

// Component cards are leaves. A component cannot start another card stack.
#[invariant(card.components.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct DictionaryTooltipComponentCard {
    pub card: DictionaryTooltipCard,
}

#[requires(true)]
#[ensures(ret == *value)]
fn is_true(value: &bool) -> bool {
    *value
}

#[invariant(!self.username.is_empty())]
#[invariant(self.realname.as_ref().is_none_or(|realname| !realname.trim().is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuWebAuthor {
    pub username: String,
    pub realname: Option<String>,
}

#[invariant(self.card.is_some() || self.missing_word.is_some() || !self.rows.is_empty())]
#[invariant(self.missing_word.as_ref().map_or(true, |word| !word.is_empty()))]
#[invariant(self.highlighted_places.iter().all(|place| *place > 0))]
#[invariant(self.highlighted_places.iter().enumerate().all(|(index, place)| !self.highlighted_places[..index].contains(place)))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ReferenceTooltip {
    pub card: Option<DictionaryTooltipCard>,
    pub missing_word: Option<String>,
    pub highlighted_places: Vec<usize>,
    pub definition: Vec<ReferenceTooltipInline>,
    pub notes: Vec<ReferenceTooltipInline>,
    pub rows: Vec<ReferenceTooltipRow>,
}

#[invariant(!self.label.stem.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ReferenceTooltipRow {
    pub label: ReferenceLabel,
    pub target_text: String,
}

#[invariant(::Text(text) => !text.is_empty())]
#[invariant(::WordRef { label, href, .. } => !label.is_empty() && !href.is_empty())]
#[invariant(::Math(math) => !math.source.is_empty())]
#[invariant(::IndexedPlace { text, place, .. } => !text.is_empty() && *place > 0)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReferenceTooltipInline {
    Text(String),
    WordRef {
        label: String,
        href: String,
        can_add_to_jvozba: bool,
    },
    Math(VlackuMath),
    IndexedPlace {
        text: String,
        place: usize,
        highlighted: bool,
    },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct GentufaTreeRow {
    pub node_id: usize,
    pub parent_id: Option<usize>,
    pub depth: usize,
    pub label: String,
    pub color: String,
    pub guides: Vec<GentufaTreeGuide>,
    pub has_children: bool,
    pub cells: Vec<GentufaCell>,
    pub ref_markers: Vec<ReferenceMarker>,
    pub glosses: Vec<String>,
    pub definition: Option<String>,
    pub rafsi_breakdown: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct GentufaTreeGuide {
    pub color: String,
    pub line_top: bool,
    pub line_bottom: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct GentufaCell {
    pub text: String,
    pub is_word: bool,
    pub quoted: bool,
    pub tooltip: Option<String>,
    #[serde(default, skip_serializing_if = "GentufaBlockRole::is_normal")]
    pub role: GentufaBlockRole,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
#[invariant(::Dialect(_) => true)]
#[invariant(::Interrupted => true)]
pub enum GentufaWebError {
    #[error("invalid dialect definition: {0}")]
    Dialect(String),
    /// The cancellation flag stopped morphology or syntax. This is not a
    /// dialect error and not an invalid word.
    #[error("computation interrupted")]
    Interrupted,
}

/// Recovery-capable morphology and syntax analysis shared by web and editor consumers.
///
/// Syntax analysis is retained even when morphology reports errors so immutable editor
/// snapshots always have a tree-shaped analysis substrate. In that case `diagnostics`
/// intentionally contains only morphology diagnostics, matching the web facade's
/// morphology-first behavior. Otherwise diagnostics preserve phase-sensitive recovery
/// order: syntax errors, morphology diagnostics, then syntax warnings. Valid parses have
/// no syntax errors, so their morphology diagnostics precede their syntax warnings.
#[invariant(morphology.errors.is_empty() || diagnostics.len() >= morphology.errors.len())]
#[derive(Debug, Clone)]
pub struct GentufaSourceAnalysis {
    pub morphology_options: MorphologyOptions,
    pub morphology: Arc<RecoveredMorphologySegmentation>,
    pub parse: SyntaxRecoveryParse,
    pub diagnostics: Vec<Diagnostic>,
}

#[invariant(morphology.errors.is_empty() || diagnostics.len() >= morphology.errors.len())]
#[derive(Debug, Clone)]
pub struct GentufaMorphologyAnalysis {
    dialect: DialectDefinition,
    morphology_options: MorphologyOptions,
    morphology: Arc<RecoveredMorphologySegmentation>,
    diagnostics: Vec<Diagnostic>,
}

impl GentufaMorphologyAnalysis {
    /// Share segmentation with readers while syntax runs.
    #[requires(true)]
    #[ensures(Arc::ptr_eq(&ret, &self.morphology))]
    pub fn shared_morphology(&self) -> Arc<RecoveredMorphologySegmentation> {
        Arc::clone(&self.morphology)
    }

    /// Morphology errors suppress all syntax diagnostics, including warnings.
    #[requires(true)]
    #[ensures(ret == !self.morphology.errors.is_empty())]
    pub fn diagnostics_are_final(&self) -> bool {
        !self.morphology.errors.is_empty()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn morphology(&self) -> &RecoveredMorphologySegmentation {
        &self.morphology
    }

    #[requires(true)]
    #[bityzba::expensive_ensures(ret.iter().all(|diagnostic| diagnostic.phase == DiagnosticPhase::Morphology))]
    pub fn diagnostics(&self) -> &[Diagnostic] {
        &self.diagnostics
    }
}

/// Segment an indexed document.
#[requires(true)]
#[bityzba::expensive_ensures(ret.is_err() || ret.as_ref().is_ok_and(|analysis| analysis.morphology.errors.is_empty() || analysis.diagnostics.iter().all(|diagnostic| diagnostic.phase == DiagnosticPhase::Morphology)))]
pub fn analyze_gentufa_morphology_indexed(
    source: &IndexedSource<'_>,
    options: &GentufaWebOptions,
    cancellation: &CancellationToken,
) -> Result<GentufaMorphologyAnalysis, GentufaWebError> {
    let dialect = dialect_definition(options.dialect.as_deref())?;
    let source_id = Some(SourceId("<web-input>".to_owned()));
    let morphology_options = MorphologyOptions::default()
        .try_with_dialect_definition(&dialect)
        .map_err(|error| GentufaWebError::Dialect(error.to_string()))?
        .with_cancellation(cancellation);
    let morphology = segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
        source.text(),
        &morphology_options,
        source_id.clone(),
    )
    .into_data()
    .result;
    if morphology.was_interrupted() {
        return Err(GentufaWebError::Interrupted);
    }
    let mut diagnostics = morphology
        .warnings
        .iter()
        .map(|warning| {
            warning
                .to_indexed_diagnostic(source_id.clone(), source)
                .expect("morphology warning offsets belong to the parser source")
        })
        .collect::<Vec<_>>();
    diagnostics.extend(morphology.errors.iter().map(|error| {
        error
            .to_indexed_diagnostic(source_id.clone(), source)
            .expect("morphology error offsets belong to the parser source")
    }));

    Ok(new!(GentufaMorphologyAnalysis {
        dialect,
        morphology_options,
        morphology: Arc::new(morphology),
        diagnostics,
    }))
}

/// Complete syntax analysis against the same indexed document.
#[requires(true)]
#[bityzba::expensive_ensures(ret.morphology.errors.is_empty() || ret.diagnostics.iter().all(|diagnostic| diagnostic.phase == DiagnosticPhase::Morphology))]
pub fn complete_gentufa_indexed_analysis(
    source: &IndexedSource<'_>,
    options: &GentufaWebOptions,
    morphology: GentufaMorphologyAnalysis,
    cancellation: &CancellationToken,
) -> GentufaSourceAnalysis {
    let final_diagnostics = morphology.diagnostics_are_final();
    let data!(GentufaMorphologyAnalysis {
        dialect,
        morphology_options,
        morphology,
        mut diagnostics,
    }) = morphology.into_data();
    let source_id = Some(SourceId("<web-input>".to_owned()));

    let parse_options = ParseOptions::default()
        .with_dialect_definition(&dialect)
        .with_error_context_depth(options.error_context_depth)
        .with_cancellation(cancellation);
    let parse = parse_syntax_entry_with_recovery_indexed(
        SyntaxParseEntry::Text,
        &morphology.words,
        source,
        &parse_options,
    )
    .result;

    if !final_diagnostics {
        diagnostics =
            assemble_gentufa_diagnostics_for_parse(&parse, source_id, source, diagnostics);
    }

    new!(GentufaSourceAnalysis {
        morphology_options,
        morphology,
        parse,
        diagnostics,
    })
}

/// Merge parser diagnostics without losing the phase-sensitive recovery order.
///
/// A recovered parse contributes its syntax errors before `morphology_diagnostics`
/// and its syntax warnings after them. A valid parse contributes only syntax warnings,
/// after morphology diagnostics. Passing an empty morphology slice therefore produces
/// the corresponding syntax-only order.
#[bityzba::expensive_requires(morphology_diagnostics.iter().all(|diagnostic| diagnostic.phase == DiagnosticPhase::Morphology))]
#[ensures(ret.len() >= old(morphology_diagnostics.len()))]
#[bityzba::expensive_ensures(ret.iter().all(|diagnostic| matches!(diagnostic.phase, DiagnosticPhase::Morphology | DiagnosticPhase::Syntax)))]
fn assemble_gentufa_diagnostics_for_parse(
    parse: &SyntaxRecoveryParse,
    source_id: Option<SourceId>,
    source: &IndexedSource<'_>,
    mut morphology_diagnostics: Vec<Diagnostic>,
) -> Vec<Diagnostic> {
    match parse.as_data() {
        data!(SyntaxRecoveryParse::Valid { parse }) => {
            morphology_diagnostics.extend(
                parse
                    .warnings
                    .iter()
                    .map(|warning| warning.to_indexed_diagnostic(source_id.clone(), source)),
            );
            morphology_diagnostics
        }
        data!(SyntaxRecoveryParse::Recovered { parse }) => {
            let mut diagnostics = parse
                .errors
                .iter()
                .map(|error| error.to_indexed_diagnostic(source_id.clone(), source))
                .collect::<Vec<_>>();
            diagnostics.append(&mut morphology_diagnostics);
            diagnostics.extend(
                parse
                    .warnings
                    .iter()
                    .map(|warning| warning.to_indexed_diagnostic(source_id.clone(), source)),
            );
            diagnostics
        }
        data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }) => {
            morphology_diagnostics.push(
                jbotci_syntax::SyntaxError::from(*error).to_indexed_diagnostic(source_id, source),
            );
            morphology_diagnostics
        }
        // An interrupt has no syntax diagnostic. Callers match it before rendering.
        data!(SyntaxRecoveryParse::Interrupted) => morphology_diagnostics,
    }
}

/// Convert a syntax diagnostic batch against an indexed document.
///
/// The parse uses `cancellation`. The result is `Interrupted` only when that
/// flag is set.
#[requires(morphology.morphology.errors.is_empty())]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
#[bityzba::expensive_ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|diagnostics| diagnostics.iter().all(|diagnostic| diagnostic.phase == DiagnosticPhase::Syntax)))]
pub fn analyze_gentufa_indexed_syntax_diagnostics_for_words(
    entry: SyntaxParseEntry,
    source: &IndexedSource<'_>,
    options: &GentufaWebOptions,
    morphology: &GentufaMorphologyAnalysis,
    words: &[WordLike],
    cancellation: &CancellationToken,
) -> Result<Vec<Diagnostic>, jbotci_interrupt::Interrupted> {
    let source_id = Some(SourceId("<web-input>".to_owned()));
    let parse_options = ParseOptions::default()
        .with_dialect_definition(&morphology.dialect)
        .with_error_context_depth(options.error_context_depth)
        .with_cancellation(cancellation);
    let parse =
        parse_syntax_entry_with_recovery_indexed(entry, words, source, &parse_options).result;
    // This parse used `cancellation`, so the flag is set.
    if matches!(parse.as_data(), data!(SyntaxRecoveryParse::Interrupted)) {
        return Err(jbotci_interrupt::Interrupted);
    }
    Ok(assemble_gentufa_diagnostics_for_parse(
        &parse,
        source_id,
        source,
        Vec::new(),
    ))
}

/// Parse and render the indexed document without a render limit.
#[requires(true)]
#[ensures(!source.text().is_empty() || matches!(ret, GentufaWebResult::Blank))]
#[bityzba::expensive_ensures(matches!(ret, GentufaWebResult::Blank) == source.text().trim().is_empty())]
pub fn parse_gentufa_indexed_for_web(
    source: &IndexedSource<'_>,
    options: &GentufaWebOptions,
) -> GentufaWebResult {
    parse_gentufa_indexed_for_web_with_limits(source, options, None, &CancellationToken::never())
        .expect("unrestricted web rendering")
}

/// Parse and render until `cancellation` is set.
#[requires(true)]
#[ensures(true)]
pub fn parse_gentufa_for_web_with_limits(
    request: &GentufaWebRequest,
    limits: Option<jbotci_output::budget::RenderLimits>,
    cancellation: &CancellationToken,
) -> Result<GentufaWebResult, WebComputeError> {
    parse_gentufa_indexed_for_web_with_limits(
        &IndexedSource::borrowed(&request.text),
        &request.options,
        limits,
        cancellation,
    )
}

/// Parse and render the supplied document version.
#[requires(true)]
#[ensures(true)]
pub fn parse_gentufa_indexed_for_web_with_limits(
    source: &IndexedSource<'_>,
    options: &GentufaWebOptions,
    limits: Option<jbotci_output::budget::RenderLimits>,
    cancellation: &CancellationToken,
) -> Result<GentufaWebResult, WebComputeError> {
    let result = parse_gentufa_for_web_in_limits(source, options, limits, cancellation)?;
    if let Some(limits) = limits {
        jbotci_output::budget::check_json_text_budget(&result, limits.text)
            .map_err(|_| WebComputeError::output_limit())?;
    }
    Ok(result)
}
/// Why web syntax preparation stopped before a renderable analysis.
#[invariant(::Interrupted => true)]
#[invariant(::Failed(_) => true)]
#[derive(Debug)]
enum GentufaSyntaxStop {
    Interrupted,
    Failed(GentufaError),
}

#[requires(true)]
#[ensures(!source.text().is_empty() || matches!(&ret, Ok(None)))]
#[bityzba::expensive_ensures(matches!(&ret, Ok(None)) == source.text().trim().is_empty())]
fn gentufa_syntax_for_web(
    source: &IndexedSource<'_>,
    options: &GentufaWebOptions,
    cancellation: &CancellationToken,
) -> Result<Option<GentufaSourceAnalysis>, GentufaSyntaxStop> {
    if source.text().trim().is_empty() {
        return Ok(None);
    }

    let morphology = match analyze_gentufa_morphology_indexed(source, options, cancellation) {
        Ok(morphology) => morphology,
        Err(GentufaWebError::Interrupted) => return Err(GentufaSyntaxStop::Interrupted),
        Err(error) => {
            return Err(GentufaSyntaxStop::Failed(GentufaError {
                phase: None,
                message: error.to_string(),
                diagnostics: Vec::new(),
            }));
        }
    };
    if let Some(message) = morphology
        .morphology
        .errors
        .first()
        .map(ToString::to_string)
    {
        let data!(GentufaMorphologyAnalysis { diagnostics, .. }) = morphology.into_data();
        return Err(GentufaSyntaxStop::Failed(GentufaError {
            phase: Some(DiagnosticPhase::Morphology),
            message,
            diagnostics,
        }));
    }

    Ok(Some(complete_gentufa_indexed_analysis(
        source,
        options,
        morphology,
        cancellation,
    )))
}

#[requires(true)]
#[ensures(true)]
fn parse_gentufa_for_web_in_limits(
    indexed_source: &IndexedSource<'_>,
    options: &GentufaWebOptions,
    limits: Option<jbotci_output::budget::RenderLimits>,
    cancellation: &CancellationToken,
) -> Result<GentufaWebResult, WebComputeError> {
    let source = indexed_source.text();
    let analysis = match gentufa_syntax_for_web(indexed_source, options, cancellation) {
        Ok(Some(analysis)) => analysis,
        Ok(None) => return Ok(GentufaWebResult::Blank),
        Err(GentufaSyntaxStop::Interrupted) => return Err(WebComputeError::interrupted()),
        Err(GentufaSyntaxStop::Failed(error)) => return Ok(GentufaWebResult::Error(error)),
    };

    let data!(GentufaSourceAnalysis {
        morphology_options,
        morphology,
        parse,
        diagnostics,
    }) = analysis.into_data();
    let words = Arc::unwrap_or_clone(morphology).into_data().words;
    let (generated_model, features) = match parse.into_data() {
        data!(SyntaxRecoveryParse::Valid { parse }) => {
            let p = parse.into_data();
            (p.parse_tree, p.features)
        }
        data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }) => {
            return Ok(GentufaWebResult::Error(GentufaError {
                phase: Some(DiagnosticPhase::Syntax),
                message: error.to_string(),
                diagnostics,
            }));
        }
        data!(SyntaxRecoveryParse::Interrupted) => {
            return Err(WebComputeError::interrupted());
        }
        data!(SyntaxRecoveryParse::Recovered { parse }) => {
            return recovered_gentufa_success_for_web(
                source,
                &words,
                &morphology_options,
                &parse,
                diagnostics,
                options,
                limits,
                cancellation,
            );
        }
    };
    valid_gentufa_result_for_web(
        source,
        &words,
        &morphology_options,
        generated_model,
        features,
        diagnostics,
        options,
        limits,
        cancellation,
    )
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|result| !matches!(result, GentufaWebResult::Blank)) || ret.is_err())]
fn valid_gentufa_result_for_web(
    source: &str,
    words: &[WordLike],
    morphology_options: &MorphologyOptions,
    generated_model: Box<jbotci_syntax::generated_model::TextSyntax>,
    features: jbotci_dialect::DialectFeatureSet,
    diagnostics: Vec<Diagnostic>,
    options: &GentufaWebOptions,
    limits: Option<jbotci_output::budget::RenderLimits>,
    cancellation: &CancellationToken,
) -> Result<GentufaWebResult, WebComputeError> {
    let render_options = gentufa_render_options(options);
    // One surface serves the whole text and every tooltip target, so both
    // follow the same rule when the display segmentation fails.
    let surface = SourceSurface::new_or_latin(
        source,
        render_options.orthography,
        morphology_options,
        render_options.phonemes,
    )
    .map_err(|_| WebComputeError::interrupted())?;
    let surface_text = surface.render();
    let projection = match generated_model_gentufa_blocks_projection(
        &generated_model,
        features,
        &surface,
        words,
        &gentufa_blocks_projection_options(&render_options),
        cancellation,
    ) {
        Ok(projection) => projection,
        Err(error) => {
            if matches!(error, jbotci_output::OutputError::Interrupted) {
                return Err(WebComputeError::interrupted());
            }
            return Ok(GentufaWebResult::Error(GentufaError {
                phase: Some(DiagnosticPhase::Syntax),
                message: error.to_string(),
                diagnostics,
            }));
        }
    };
    let bracket_options = bracket_render_options(&render_options);
    let brackets_text = match jbotci_output::pretty_generated_model_brackets_with_limit(
        &generated_model,
        source,
        bracket_options,
        limits.map(|limits| limits.text).unwrap_or_else(|| {
            jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit")
        }),
        cancellation,
    ) {
        Ok(text) => text,
        Err(error) => {
            if let Some(web_error) = web_compute_error_for_output(&error) {
                return Err(web_error);
            }
            return Ok(GentufaWebResult::Error(GentufaError {
                phase: Some(DiagnosticPhase::Syntax),
                message: error.to_string(),
                diagnostics,
            }));
        }
    };
    let (bracket_source_fragments, plain_source_fragments) =
        match pretty_generated_model_source_fragment_pair_with_options(
            &generated_model,
            source,
            bracket_options,
        ) {
            Ok(fragments) => fragments,
            Err(error) => {
                return Ok(GentufaWebResult::Error(GentufaError {
                    phase: Some(DiagnosticPhase::Syntax),
                    message: error.to_string(),
                    diagnostics,
                }));
            }
        };
    let bracket_fragments = gentufa_bracket_fragments_from_source(
        &bracket_source_fragments,
        &projection.bare,
        &projection.annotations,
    );
    let plain_fragments = gentufa_bracket_fragments_from_source(
        &plain_source_fragments,
        &projection.bare,
        &projection.annotations,
    );
    let (mekso_presentation, mekso_error) = match jbotci_output::mekso::project_mekso(
        &generated_model,
        source,
        bracket_options,
        mekso_text_limit(limits),
        cancellation,
    ) {
        Ok(document) => match gentufa_mekso_presentation_from_document(
            document,
            &projection.bare,
            &projection.annotations,
            mekso_text_limit(limits),
        ) {
            Ok(presentation) => (Some(presentation), None),
            Err(error) => (None, Some(error.to_string())),
        },
        Err(error @ jbotci_output::OutputError::Interrupted) => {
            return Err(web_compute_error_for_output(&error)
                .expect("interrupted output converts to a web compute error"));
        }
        Err(error) => (None, Some(error.to_string())),
    };
    let tree_rows = generated_model_tree_rows_from_blocks(&projection.bare);
    let features = web_feature_availability_for_annotations(&projection.annotations);
    let blocks_layout = projection.into_blocks_layout();
    let ipa_text = render_ipa_for_web_with_limits(words, source, limits)?;

    Ok(GentufaWebResult::Success(GentufaSuccess {
        ipa_text,
        surface_text,
        brackets_text,
        bracket_fragments,
        plain_fragments,
        mekso_presentation,
        mekso_error,
        blocks_layout,
        tree_rows,
        diagnostics,
        features,
    }))
}

#[requires(!parse.errors.is_empty())]
#[requires(diagnostics.len() >= parse.errors.len())]
#[ensures(ret.as_ref().is_ok_and(|result| !matches!(result, GentufaWebResult::Blank)) || ret.is_err())]
fn recovered_gentufa_success_for_web(
    source: &str,
    words: &[WordLike],
    morphology_options: &MorphologyOptions,
    parse: &RecoveredSyntaxParse,
    diagnostics: Vec<Diagnostic>,
    options: &GentufaWebOptions,
    limits: Option<jbotci_output::budget::RenderLimits>,
    cancellation: &CancellationToken,
) -> Result<GentufaWebResult, WebComputeError> {
    let render_options = gentufa_render_options(options);
    let surface_text = SourceSurface::new_or_latin(
        source,
        render_options.orthography,
        morphology_options,
        render_options.phonemes,
    )
    .map_err(|_| WebComputeError::interrupted())?
    .render();
    let bracket_options = bracket_render_options(&render_options);
    let brackets_text = match jbotci_output::pretty_recovered_syntax_brackets_with_limit(
        parse,
        source,
        bracket_options,
        limits.map(|limits| limits.text).unwrap_or_else(|| {
            jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit")
        }),
        cancellation,
    ) {
        Ok(text) => text,
        Err(error) => {
            if let Some(web_error) = web_compute_error_for_output(&error) {
                return Err(web_error);
            }
            return Ok(GentufaWebResult::Error(GentufaError {
                phase: Some(DiagnosticPhase::Syntax),
                message: error.to_string(),
                diagnostics,
            }));
        }
    };
    let projection = recovered_gentufa_blocks_projection(
        parse,
        source,
        words,
        &gentufa_blocks_projection_options(&render_options),
    );
    let (bracket_fragments, plain_fragments) =
        match pretty_recovered_syntax_source_fragment_pair_with_options(
            parse,
            source,
            bracket_options,
        ) {
            Ok((brackets, plain)) => (
                gentufa_bracket_fragments_from_source(
                    &brackets,
                    &projection.bare,
                    &projection.annotations,
                ),
                gentufa_bracket_fragments_from_source(
                    &plain,
                    &projection.bare,
                    &projection.annotations,
                ),
            ),
            Err(error) => {
                return Ok(GentufaWebResult::Error(GentufaError {
                    phase: Some(DiagnosticPhase::Syntax),
                    message: error.to_string(),
                    diagnostics,
                }));
            }
        };
    let (mekso_presentation, mekso_error) = match jbotci_output::mekso::project_recovered_mekso(
        parse,
        source,
        bracket_options,
        mekso_text_limit(limits),
        cancellation,
    ) {
        Ok(document) => match gentufa_mekso_presentation_from_document(
            document,
            &projection.bare,
            &projection.annotations,
            mekso_text_limit(limits),
        ) {
            Ok(presentation) => (Some(presentation), None),
            Err(error) => (None, Some(error.to_string())),
        },
        Err(error @ jbotci_output::OutputError::Interrupted) => {
            return Err(web_compute_error_for_output(&error)
                .expect("interrupted output converts to a web compute error"));
        }
        Err(error) => (None, Some(error.to_string())),
    };
    let tree_rows = generated_model_tree_rows_from_blocks(&projection.bare);
    let features = web_feature_availability_for_annotations(&projection.annotations);
    let blocks_layout = projection.into_blocks_layout();
    let ipa_text = render_ipa_for_web_with_limits(words, source, limits)?;

    Ok(GentufaWebResult::Success(GentufaSuccess {
        ipa_text,
        surface_text,
        brackets_text,
        bracket_fragments,
        plain_fragments,
        mekso_presentation,
        mekso_error,
        blocks_layout,
        tree_rows,
        diagnostics,
        features,
    }))
}

/// Resolved controls for the dictionary-backed blocks projection that every
/// surface (browser, server export, CLI, MCP, Discord) renders from.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GentufaBlocksProjectionOptions {
    pub blocks: GentufaBlockOptions,
    pub show_compounds: bool,
}

/// One parse projected into annotated block layouts.
///
/// `bare` keeps every word as its own leaf and is what tree rows and bracket
/// fragments derive from. `coalesced` merges dictionary-attested compounds into
/// single leaves and exists only when compound recognition was requested and at
/// least one compound was applied, so choosing it over `bare` never re-renders an
/// identical layout. `annotations` are the ordinary word and elided-terminator
/// dictionary annotations shared by both layouts.
#[expensive_invariant(
    bare.blocks.iter().all(|block| block.compound_kind.is_none()),
    "the bare layout never coalesces compounds"
)]
#[expensive_invariant(
    coalesced.as_ref().is_none_or(|layout| layout.blocks.iter().any(|block| block.compound_kind.is_some())),
    "a coalesced layout exists only when it contains an applied compound leaf"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GentufaBlocksProjection {
    pub annotations: Vec<GentufaBlockAnnotation<DictionaryTooltipCard>>,
    pub bare: GentufaBlocksLayout,
    pub coalesced: Option<GentufaBlocksLayout>,
}

impl GentufaBlocksProjection {
    /// The layout to render: the coalesced one when compounds were applied,
    /// otherwise the bare one.
    #[requires(true)]
    #[expensive_ensures(ret.blocks.iter().any(|block| block.compound_kind.is_some()) == old(self.coalesced.is_some()))]
    pub fn into_blocks_layout(self) -> GentufaBlocksLayout {
        let data!(GentufaBlocksProjection {
            bare,
            coalesced,
            ..
        }) = self.into_data();
        coalesced.unwrap_or(bare)
    }
}

/// The projection options with the phoneme options of the view's
/// orthography. Every word of a block view gets them before it is written:
/// the leaves, the compounds, the Latin reference model, the modal rows and
/// the tooltip targets.
#[requires(true)]
#[ensures(ret.blocks.orthography == options.blocks.orthography)]
#[ensures(ret.blocks.phonemes == phoneme_render_options_for_orthography(options.blocks.orthography, options.blocks.phonemes))]
#[ensures(ret.show_compounds == options.show_compounds)]
fn view_projection_options(
    options: &GentufaBlocksProjectionOptions,
) -> GentufaBlocksProjectionOptions {
    GentufaBlocksProjectionOptions {
        blocks: GentufaBlockOptions {
            phonemes: phoneme_render_options_for_orthography(
                options.blocks.orthography,
                options.blocks.phonemes,
            ),
            ..options.blocks
        },
        show_compounds: options.show_compounds,
    }
}

#[requires(true)]
#[ensures(ret.blocks.orthography == options.orthography)]
#[ensures(ret.show_compounds == options.show_compounds)]
fn gentufa_blocks_projection_options(
    options: &GentufaWebOptions,
) -> GentufaBlocksProjectionOptions {
    GentufaBlocksProjectionOptions {
        blocks: GentufaBlockOptions {
            orthography: options.orthography,
            show_elided: options.show_elided,
            phonemes: options.phonemes,
        },
        show_compounds: options.show_compounds,
    }
}

/// Reference tooltips resolve against the word texts the block view shows, so
/// the reference model is built from the same phoneme and elision settings as
/// the blocks. `show_spans`, `color`, and `indent` only affect the text renderer
/// and are fixed here so no surface can drift from another.
#[requires(true)]
#[ensures(ret.show_refs && !ret.show_spans && ret.show_elided == options.show_elided)]
fn gentufa_blocks_reference_options(options: &GentufaBlockOptions) -> TreeRenderOptions {
    TreeRenderOptions {
        color: false,
        indent: jbotci_output::Indentation::default(),
        phonemes: options.phonemes,
        glyphs: GlyphStyle::Unicode,
        show_spans: false,
        features: Default::default(),
        show_refs: true,
        place_notation: jbotci_output::PlaceNotation::Display,
        decompose_lujvo: false,
        show_elided: options.show_elided,
        // The reference model keeps Latin word texts in every orthography.
        orthography: GentufaOrthography::Latin,
    }
}

#[requires(surface.orthography() == options.blocks.orthography || surface.orthography() == GentufaOrthography::Latin)]
#[ensures(ret.as_ref().is_ok_and(|projection| options.show_compounds || projection.coalesced.is_none()) || ret.is_err())]
pub fn generated_model_gentufa_blocks_projection(
    syntax: &jbotci_syntax::generated_model::TextSyntax,
    features: jbotci_dialect::DialectFeatureSet,
    surface: &SourceSurface<'_>,
    words: &[WordLike],
    options: &GentufaBlocksProjectionOptions,
    cancellation: &CancellationToken,
) -> Result<GentufaBlocksProjection, OutputError> {
    let options = &view_projection_options(options);
    let source = surface.source();
    let reference_display = generated_reference_display(
        syntax,
        source,
        TreeRenderOptions {
            features,
            ..gentufa_blocks_reference_options(&options.blocks)
        },
        &|stem, kind| reference_stem_spelling(stem, kind, options.blocks.orthography),
        cancellation,
    )?;
    let syntax_index = Some(&reference_display.analysis.syntax_index);
    let references = Some(&reference_display.references);
    Ok(gentufa_blocks_projection_with(
        source,
        words,
        options,
        |annotations| {
            generated_syntax_blocks_layout_with_references(
                syntax,
                source,
                syntax_index,
                references,
                annotations,
                &options.blocks,
            )
        },
        |specs| {
            generated_model_blocks_layout_with_compounds::<DictionaryTooltipCard>(
                syntax,
                source,
                syntax_index,
                references,
                &[],
                &options.blocks,
                specs,
            )
        },
        |layout, annotations| {
            attach_generated_reference_tooltips_to_blocks_layout(
                layout,
                &reference_display.analysis,
                surface,
                &reference_display.references,
                "",
                annotations,
            )
        },
    ))
}

/// Dictionary-backed blocks projection of a recovered parse. Error regions act
/// as compound barriers and no place-structure references are shown.
#[requires(!parse.errors.is_empty())]
#[ensures(options.show_compounds || ret.coalesced.is_none())]
pub fn recovered_gentufa_blocks_projection(
    parse: &RecoveredSyntaxParse,
    source: &str,
    words: &[WordLike],
    options: &GentufaBlocksProjectionOptions,
) -> GentufaBlocksProjection {
    let options = &view_projection_options(options);
    gentufa_blocks_projection_with(
        source,
        words,
        options,
        |annotations| {
            recovered_generated_model_blocks_layout(
                parse.parse_tree.as_ref(),
                source,
                parse.errors.len(),
                annotations,
                &options.blocks,
            )
        },
        |specs| {
            recovered_generated_model_blocks_layout_with_compounds::<DictionaryTooltipCard>(
                parse.parse_tree.as_ref(),
                source,
                parse.errors.len(),
                &[],
                &options.blocks,
                specs,
            )
        },
        |layout, annotations| attach_empty_reference_tooltips_to_blocks_layout(layout, annotations),
    )
}

/// Shared body of both projections. Only the layout builders and the tooltip
/// attachment depend on the parse kind; the dictionary side (word and elided
/// annotations, recovery barriers, exact compound recognition, specs,
/// coalescing, and suppression of annotations absorbed by an applied compound)
/// is identical for valid and recovered parses.
#[requires(true)]
#[ensures(options.show_compounds || ret.coalesced.is_none())]
fn gentufa_blocks_projection_with(
    source: &str,
    words: &[WordLike],
    options: &GentufaBlocksProjectionOptions,
    bare_layout: impl FnOnce(
        &[GentufaBlockAnnotation<DictionaryTooltipCard>],
    ) -> BareGentufaBlocksLayout,
    compound_layout: impl FnOnce(&[GentufaCompoundSpec]) -> GentufaCompoundLayout<DictionaryTooltipCard>,
    attach_tooltips: impl Fn(
        BareGentufaBlocksLayout,
        &[GentufaBlockAnnotation<DictionaryTooltipCard>],
    ) -> GentufaBlocksLayout,
) -> GentufaBlocksProjection {
    let word_annotations =
        dictionary_annotations_for_words(jbotci_dictionary_data::english(), words, "");
    let bare = bare_layout(&[]);
    let mut annotations = word_annotations.clone();
    annotations.extend(dictionary_annotations_for_elided_blocks(&bare.blocks, ""));
    let coalesced = options
        .show_compounds
        .then(|| {
            let matches = compounds_for_projection(source, words, &bare);
            if matches.is_empty() {
                return None;
            }
            let specs = compound_specs(&matches, &bare);
            let projection = compound_layout(&specs).into_data();
            if projection.applied.is_empty() {
                return None;
            }
            let mut compound_annotations =
                compound_projection_annotations(&word_annotations, &matches, &projection.applied);
            compound_annotations.extend(dictionary_annotations_for_elided_blocks(
                &projection.layout.blocks,
                "",
            ));
            Some(attach_tooltips(projection.layout, &compound_annotations))
        })
        .flatten();
    let bare = attach_tooltips(bare, &annotations);
    new!(GentufaBlocksProjection {
        annotations,
        bare,
        coalesced,
    })
}

/// The word key of a block whose dictionary card is attached. Later readers use
/// the key of a normal word. The key of an elided word served only to find its
/// card, so the final layout does not carry it.
#[requires(true)]
#[ensures(role.is_elided() -> ret.is_none())]
fn attached_block_word_key(word_key: Option<WordKey>, role: GentufaBlockRole) -> Option<WordKey> {
    word_key.filter(|_| !role.is_elided())
}

#[requires(true)]
#[ensures(ret.max_col == old(layout.max_col))]
#[expensive_ensures(ret.blocks.iter().all(|block| block.ref_markers.is_empty()))]
fn attach_empty_reference_tooltips_to_blocks_layout(
    layout: BareGentufaBlocksLayout,
    dictionary_annotations: &[GentufaBlockAnnotation<DictionaryTooltipCard>],
) -> GentufaBlocksLayout {
    let layout = layout.into_data();
    let recipients = block_annotation_recipients(&layout.blocks, dictionary_annotations);
    new!(GentufaBlocksLayout {
        blocks: layout
            .blocks
            .into_iter()
            .zip(recipients)
            .map(|(block, annotation)| {
                attach_empty_reference_tooltips_to_block(block, annotation)
            })
            .collect(),
        max_col: layout.max_col,
        max_row: layout.max_row,
    })
}

#[requires(true)]
#[ensures(ret.ref_markers.is_empty())]
#[ensures(ret.role.is_error() -> ret.tooltip.is_none())]
fn attach_empty_reference_tooltips_to_block(
    block: BareGentufaBlock,
    dictionary_annotation: Option<&GentufaBlockAnnotation<DictionaryTooltipCard>>,
) -> GentufaBlock {
    let block = block.into_data();
    new!(GentufaBlock {
        compound_kind: block.compound_kind,
        block_id: block.block_id,
        parent_block_id: block.parent_block_id,
        node_ids: block.node_ids,
        label: block.label,
        is_leaf: block.is_leaf,
        role: block.role,
        error_index: block.error_index,
        token_kind: block.token_kind,
        word_key: attached_block_word_key(block.word_key, block.role),
        ref_markers: Vec::new(),
        span: block.span,
        node_types: block.node_types,
        ancestors: block.ancestors,
        col: block.col,
        col_span: block.col_span,
        row: block.row,
        row_span: block.row_span,
        color: block.color,
        raw_text: block.raw_text,
        display_text: block.display_text,
        glosses: if block.role.is_error() {
            Vec::new()
        } else {
            merge_block_glosses(block.glosses, dictionary_annotation)
        },
        definition: if block.role.is_error() {
            None
        } else {
            block.definition.or_else(|| {
                dictionary_annotation.and_then(|annotation| annotation.definition.clone())
            })
        },
        tooltip: if block.role.is_error() {
            None
        } else {
            block
                .tooltip
                .or_else(|| dictionary_annotation.and_then(|annotation| annotation.tooltip.clone()))
        },
    })
}

/// The tree view's rows: one per block, in preorder over the block
/// hierarchy with siblings in source order. Siblings occupy disjoint column
/// ranges, so column order is source order; the depth is the number of
/// ancestors, and `guides` carries one ancestor colour per level.
#[requires(true)]
#[ensures(ret.len() == layout.blocks.len())]
fn generated_model_tree_rows_from_blocks(layout: &GentufaBlocksLayout) -> Vec<GentufaTreeRow> {
    let mut children: BTreeMap<&str, Vec<&GentufaBlock>> = BTreeMap::new();
    let mut roots = Vec::new();
    for block in &layout.blocks {
        match &block.parent_block_id {
            Some(parent_id) => children.entry(parent_id.as_str()).or_default().push(block),
            None => roots.push(block),
        }
    }
    let source_order = |left: &&GentufaBlock, right: &&GentufaBlock| {
        (left.col, left.block_id.as_str()).cmp(&(right.col, right.block_id.as_str()))
    };
    roots.sort_by(source_order);
    for siblings in children.values_mut() {
        siblings.sort_by(source_order);
    }
    let mut rows = Vec::with_capacity(layout.blocks.len());
    let mut pending = roots
        .into_iter()
        .rev()
        .map(|block| (block, Vec::new(), None))
        .collect::<Vec<(&GentufaBlock, Vec<GentufaTreeGuide>, Option<usize>)>>();
    while let Some((block, guides, parent_id)) = pending.pop() {
        let node_id = block_id_number(&block.block_id);
        let block_children = children
            .get(block.block_id.as_str())
            .map(Vec::as_slice)
            .unwrap_or_default();
        let mut child_guides = guides.clone();
        child_guides.push(GentufaTreeGuide {
            color: block.color.clone(),
            line_top: true,
            line_bottom: true,
        });
        for child in block_children.iter().rev() {
            pending.push((child, child_guides.clone(), Some(node_id)));
        }
        rows.push(GentufaTreeRow {
            node_id,
            parent_id,
            depth: guides.len(),
            label: if block.role.is_error() {
                "Error".to_owned()
            } else {
                block.label.clone()
            },
            color: block.color.clone(),
            guides,
            has_children: !block_children.is_empty(),
            cells: vec![GentufaCell {
                text: block.display_text.clone(),
                is_word: block.is_leaf,
                quoted: false,
                tooltip: None,
                role: block.role,
            }],
            ref_markers: block.ref_markers.clone(),
            glosses: block.glosses.clone(),
            definition: block.definition.clone(),
            rafsi_breakdown: rafsi_breakdown_for_block(block),
        });
    }
    rows
}

#[requires(block_id.strip_prefix('n').is_some_and(|suffix| suffix.parse::<usize>().is_ok()))]
#[ensures(true)]
fn block_id_number(block_id: &str) -> usize {
    block_id
        .strip_prefix('n')
        .and_then(|suffix| suffix.parse::<usize>().ok())
        .expect("block_id_number precondition requires an `n<usize>` block ID")
}

#[requires(true)]
#[ensures(true)]
fn rafsi_breakdown_for_block(block: &GentufaBlock) -> Vec<String> {
    block
        .tooltip
        .as_ref()
        .map(|tooltip| {
            tooltip
                .decomposition
                .iter()
                .map(|piece| piece.display_surface.clone())
                .collect()
        })
        .unwrap_or_default()
}

#[requires(true)]
#[ensures(ret.max_col == old(layout.max_col))]
fn attach_generated_reference_tooltips_to_blocks_layout(
    layout: BareGentufaBlocksLayout,
    analysis: &GeneratedReferenceAnalysis<'_>,
    surface: &SourceSurface<'_>,
    references: &ReferenceDisplayModel,
    base_path: &str,
    dictionary_annotations: &[GentufaBlockAnnotation<DictionaryTooltipCard>],
) -> GentufaBlocksLayout {
    let layout = layout.into_data();
    let recipients = block_annotation_recipients(&layout.blocks, dictionary_annotations);
    new!(GentufaBlocksLayout {
        blocks: layout
            .blocks
            .into_iter()
            .zip(recipients)
            .map(|(block, annotation)| {
                attach_generated_reference_tooltips_to_block(
                    block, analysis, surface, references, base_path, annotation,
                )
            })
            .collect(),
        max_col: layout.max_col,
        max_row: layout.max_row,
    })
}

#[requires(true)]
#[ensures(true)]
fn attach_generated_reference_tooltips_to_block(
    block: BareGentufaBlock,
    analysis: &GeneratedReferenceAnalysis<'_>,
    surface: &SourceSurface<'_>,
    references: &ReferenceDisplayModel,
    base_path: &str,
    dictionary_annotation: Option<&GentufaBlockAnnotation<DictionaryTooltipCard>>,
) -> GentufaBlock {
    let block = block.into_data();
    new!(GentufaBlock {
        compound_kind: block.compound_kind,
        block_id: block.block_id,
        parent_block_id: block.parent_block_id,
        node_ids: block.node_ids,
        label: block.label,
        is_leaf: block.is_leaf,
        role: block.role,
        error_index: block.error_index,
        token_kind: block.token_kind,
        word_key: attached_block_word_key(block.word_key, block.role),
        ref_markers: attach_generated_reference_tooltips_to_markers(
            block.ref_markers,
            analysis,
            surface,
            references,
            base_path,
        ),
        span: block.span,
        node_types: block.node_types,
        ancestors: block.ancestors,
        col: block.col,
        col_span: block.col_span,
        row: block.row,
        row_span: block.row_span,
        color: block.color,
        raw_text: block.raw_text,
        display_text: block.display_text,
        glosses: merge_block_glosses(block.glosses, dictionary_annotation),
        definition: block
            .definition
            .or_else(|| dictionary_annotation.and_then(|annotation| annotation.definition.clone())),
        tooltip: block
            .tooltip
            .or_else(|| dictionary_annotation.and_then(|annotation| annotation.tooltip.clone())),
    })
}

#[requires(true)]
#[ensures(ret.len() == old(markers.len()))]
fn attach_generated_reference_tooltips_to_markers(
    markers: Vec<BareReferenceMarker>,
    analysis: &GeneratedReferenceAnalysis<'_>,
    surface: &SourceSurface<'_>,
    references: &ReferenceDisplayModel,
    base_path: &str,
) -> Vec<ReferenceMarker> {
    markers
        .into_iter()
        .map(|marker| {
            let tooltip = generated_reference_tooltip_for_marker(
                &marker, analysis, surface, references, base_path,
            );
            generated_reference_marker_with_tooltip(marker, tooltip)
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn generated_reference_marker_with_tooltip(
    marker: BareReferenceMarker,
    tooltip: Option<ReferenceTooltip>,
) -> ReferenceMarker {
    let jbotci_gentufa::ReferenceMarker {
        role,
        kind,
        label,
        sources,
        tooltip: _,
    } = marker;
    ReferenceMarker {
        role,
        kind,
        label,
        sources,
        tooltip,
    }
}

/// The card of a marker, from all the records that the marker carries. The
/// target of a discourse edge has no card.
#[requires(true)]
#[expensive_ensures(ret.as_ref().is_none_or(|tooltip| tooltip.rows.iter().enumerate().all(|(index, row)| !tooltip.rows[..index].contains(row))), "a card does not repeat a row")]
fn generated_reference_tooltip_for_marker(
    marker: &BareReferenceMarker,
    analysis: &GeneratedReferenceAnalysis<'_>,
    surface: &SourceSurface<'_>,
    references: &ReferenceDisplayModel,
    base_path: &str,
) -> Option<ReferenceTooltip> {
    let mut mixed = false;
    // All the records of a marker have one source node, so they have one word.
    let mut word = None;
    let mut slots = Vec::new();
    let mut rows = Vec::new();
    let mut push_row = |label, target| {
        let row = new!(ReferenceTooltipRow {
            label,
            target_text: generated_reference_target_text_for_node(analysis, target, surface),
        });
        if !rows.contains(&row) {
            rows.push(row);
        }
    };
    for marker_source in &marker.sources {
        match (marker.role, marker_source.as_data()) {
            (
                ReferenceMarkerRole::Referent,
                data!(ReferenceMarkerSource::PlaceAssignment { lookup_word, .. }),
            ) => {
                word = Some(lookup_word);
                if let Some(ReferenceSlotLabel::Numbered(n)) = marker.label.slot {
                    slots.push(usize::from(n));
                }
            }
            (
                ReferenceMarkerRole::Reference,
                data!(ReferenceMarkerSource::PlaceFrame {
                    frame,
                    lookup_word,
                    ..
                }),
            ) => {
                word = Some(lookup_word);
                let assignment_ids = analysis
                    .place_analysis
                    .assignments_for_frame(SelbriPlaceFrameId(*frame));
                for assignment_id in assignment_ids {
                    let Some(assignment) = analysis.place_analysis.assignment(*assignment_id)
                    else {
                        continue;
                    };
                    for annotation in references.incoming(assignment.sumti.0) {
                        let data!(ReferenceAnnotationSource::PlaceAssignment {
                            assignment: id,
                            lookup_word: origin,
                            ..
                        }) = annotation.source.as_data()
                        else {
                            continue;
                        };
                        if id != assignment_id {
                            continue;
                        }
                        mixed |= origin != lookup_word;
                        let label = reference_label_from_output(&annotation.name);
                        if let Some(ReferenceSlotLabel::Numbered(n)) = label.slot {
                            slots.push(usize::from(n));
                        }
                        push_row(label, assignment.sumti.0);
                    }
                }
            }
            (
                ReferenceMarkerRole::Reference,
                data!(ReferenceMarkerSource::DiscourseEdge {
                    target_node,
                    lookup_word,
                    ..
                }),
            ) => {
                word = Some(lookup_word);
                push_row(marker.label.clone(), RawSyntaxNodeId(*target_node));
            }
            _ => {}
        }
    }
    if mixed && !rows.is_empty() {
        return Some(new!(ReferenceTooltip {
            card: None,
            missing_word: None,
            highlighted_places: Vec::new(),
            definition: Vec::new(),
            notes: Vec::new(),
            rows
        }));
    }
    Some(reference_tooltip_for_lookup_word(
        base_path, word?, slots, rows,
    ))
}

/// The source text of `node` in the orthography of the view. Latin keeps
/// the raw source text, with the spacing of the user.
#[requires(true)]
#[ensures(true)]
fn generated_reference_target_text_for_node(
    analysis: &GeneratedReferenceAnalysis<'_>,
    node: RawSyntaxNodeId,
    surface: &SourceSurface<'_>,
) -> String {
    analysis
        .syntax_index
        .metadata(node)
        .and_then(|metadata| {
            let first = metadata.first_source_span.as_ref()?;
            let last = metadata.last_source_span.as_ref()?;
            surface.render_range(first.byte_start, last.byte_end)
        })
        .unwrap_or_default()
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub(crate) fn dialect_definition(
    source: Option<&str>,
) -> Result<DialectDefinition, GentufaWebError> {
    match source.map(str::trim).filter(|source| !source.is_empty()) {
        Some(source) => parse_dialect_definition(source)
            .map_err(|error| GentufaWebError::Dialect(error.to_string())),
        None => Ok(DialectDefinition::default()),
    }
}

#[requires(true)]
#[ensures(ret.orthography == options.orthography)]
#[ensures(ret.phonemes == options.phonemes)]
#[ensures(ret.show_elided == options.show_elided)]
fn bracket_render_options(options: &GentufaWebOptions) -> BracketRenderOptions {
    BracketRenderOptions {
        color: false,
        phonemes: options.phonemes,
        orthography: options.orthography,
        glyphs: GlyphStyle::Unicode,
        decompose_lujvo: false,
        insert_hair_space: true,
        show_elided: options.show_elided,
    }
}

#[requires(true)]
#[ensures(ret.orthography == options.orthography)]
#[ensures(ret.phonemes == phoneme_render_options_for_orthography(options.orthography, options.phonemes))]
fn gentufa_render_options(options: &GentufaWebOptions) -> GentufaWebOptions {
    GentufaWebOptions {
        phonemes: phoneme_render_options_for_orthography(options.orthography, options.phonemes),
        ..options.clone()
    }
}

#[requires(true)]
#[ensures(true)]
fn tooltip_definition_text(card: &DictionaryTooltipCard) -> Option<String> {
    let text = inline_plain_text(&card.definition);
    (!text.trim().is_empty()).then_some(text)
}

#[requires(true)]
#[ensures(true)]
fn merge_block_glosses(
    glosses: Vec<String>,
    annotation: Option<&GentufaBlockAnnotation<DictionaryTooltipCard>>,
) -> Vec<String> {
    if glosses.is_empty() {
        annotation
            .map(|annotation| annotation.glosses.clone())
            .unwrap_or_default()
    } else {
        glosses
    }
}

#[requires(true)]
#[ensures(ret.gentufa)]
fn web_feature_availability_for_annotations(
    annotations: &[GentufaBlockAnnotation<DictionaryTooltipCard>],
) -> WebFeatureAvailability {
    let mut features = WebFeatureAvailability::default();
    features.glosses = annotations
        .iter()
        .any(|annotation| !annotation.glosses.is_empty());
    features.definitions = annotations
        .iter()
        .any(|annotation| annotation.definition.is_some());
    features.rafsi_breakdown = annotations.iter().any(|annotation| {
        annotation
            .tooltip
            .as_ref()
            .is_some_and(|card| !card.rafsi.is_empty() || !card.decomposition.is_empty())
    });
    features
}

#[requires(true)]
#[ensures(true)]
fn inline_plain_text(inlines: &[VlackuInline]) -> String {
    let mut output = String::new();
    for inline in inlines {
        append_inline_plain_text(inline, &mut output);
    }
    output
}

#[requires(true)]
#[ensures(true)]
fn append_inline_plain_text(inline: &VlackuInline, output: &mut String) {
    match inline.as_data() {
        data!(VlackuInline::Text(text)) => output.push_str(text),
        data!(VlackuInline::WordRef { label, .. }) => output.push_str(label),
        data!(VlackuInline::Math(math)) => output.push_str(&math.source),
    }
}

pub const VLACKU_WEB_DEFAULT_COUNT: usize = DEFAULT_VLACKU_RESULT_COUNT;
pub const VLACKU_WEB_MAX_COUNT: usize = 2048;
pub const GIMFIHI_WEB_DEFAULT_COUNT: usize = GIMFIHI_DEFAULT_COUNT;
pub const GIMFIHI_WEB_MAX_COUNT: usize = GIMFIHI_MAX_COUNT;

pub const CUKTA_WEB_DEFAULT_COUNT: usize = DEFAULT_CUKTA_WEB_RESULT_COUNT;
pub const CUKTA_WEB_MAX_COUNT: usize = MAX_CUKTA_RESULT_COUNT;

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|json| !json.is_empty()) || ret.is_err())]
pub fn embedding_worker_corpus_json() -> Result<String, WebComputeError> {
    embedding_input_corpus_json().map_err(|error| WebComputeError::embedding(error))
}

#[requires(!request_json.is_empty())]
#[ensures(ret.as_ref().is_ok_and(|json| !json.is_empty()) || ret.is_err())]
pub fn run_web_compute_request_json(request_json: &str) -> Result<String, WebComputeError> {
    let request = serde_json::from_str::<WebComputeRequest>(request_json)
        .map_err(|error| WebComputeError::json(error))?;
    let response = run_web_compute_request(request)?;
    serde_json::to_string(&response).map_err(|error| WebComputeError::json(error))
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.as_ref().err().is_none_or(|error| !error.to_string().is_empty()))]
pub fn run_web_compute_request(
    request: WebComputeRequest,
) -> Result<WebComputeResponse, WebComputeError> {
    match request {
        WebComputeRequest::GentufaPage {
            base_path,
            state,
            request,
        } => {
            let source = IndexedSource::borrowed(&request.text);
            let cancellation = CancellationToken::never();
            let result = parse_gentufa_indexed_for_web_with_limits(
                &source,
                &request.options,
                None,
                &cancellation,
            )?;
            let meta = build_gentufa_page_meta_for_source(
                &base_path,
                &normalize_gentufa_state(&state),
                &result,
                &source,
                None,
                &cancellation,
            )?;
            Ok(WebComputeResponse::GentufaPage { result, meta })
        }
        WebComputeRequest::CuktaPage { base_path, state } => {
            let page = build_cukta_web_page(&base_path, &state);
            let meta = build_route_page_meta(&base_path, &WebRoute::Cukta(state));
            Ok(WebComputeResponse::CuktaPage { page, meta })
        }
        WebComputeRequest::CuktaSemanticPage {
            base_path,
            state,
            hits,
            message,
            loading,
        } => {
            let page = build_cukta_semantic_web_page_with_loading(
                &base_path, &state, &hits, message, loading,
            );
            let meta = build_route_page_meta(&base_path, &WebRoute::Cukta(state));
            Ok(WebComputeResponse::CuktaPage { page, meta })
        }
        WebComputeRequest::VlackuPage { base_path, state } => {
            let result = build_vlacku_web_result(&state);
            let meta = build_vlacku_page_meta_from_result(&base_path, &result);
            Ok(WebComputeResponse::VlackuPage { result, meta })
        }
        WebComputeRequest::VlackuSemanticPage {
            base_path,
            state,
            hits,
            message,
            loading,
        } => {
            let result =
                build_vlacku_semantic_web_result_with_loading(&state, &hits, message, loading);
            let meta = build_vlacku_page_meta_from_result(&base_path, &result);
            Ok(WebComputeResponse::VlackuPage { result, meta })
        }
        WebComputeRequest::GimfihiPage { base_path, state } => {
            let result = build_gimfihi_web_result(&state);
            let meta = match &result.output {
                Some(output) => build_gimfihi_page_meta_from_output(&base_path, &state, output),
                None => build_route_page_meta(&base_path, &WebRoute::Gimfihi(state)),
            };
            Ok(WebComputeResponse::GimfihiPage { result, meta })
        }
        WebComputeRequest::EmbeddingCorpusJson => Ok(WebComputeResponse::EmbeddingCorpusJson {
            json: embedding_worker_corpus_json()?,
        }),
        WebComputeRequest::GentufaBlocksSvg {
            layout,
            show_glosses,
            orthography,
        } => {
            let export = render_gentufa_blocks_web_export(
                &layout,
                show_glosses,
                orthography,
                GentufaExportFormat::Svg,
            )?;
            let svg =
                String::from_utf8(export.bytes).map_err(|error| WebComputeError::export(error))?;
            Ok(WebComputeResponse::GentufaBlocksSvg { svg })
        }
        WebComputeRequest::GentufaBlocksPng {
            layout,
            show_glosses,
            orthography,
        } => {
            let export = render_gentufa_blocks_web_export(
                &layout,
                show_glosses,
                orthography,
                GentufaExportFormat::Png,
            )?;
            let bytes = export.bytes;
            Ok(WebComputeResponse::GentufaBlocksPng { bytes })
        }
    }
}

#[invariant(::Meaning => true)]
#[invariant(::Word => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CuktaWebMode {
    Meaning,
    Word,
}

impl Default for CuktaWebMode {
    #[requires(true)]
    #[ensures(ret == CuktaWebMode::Meaning)]
    fn default() -> Self {
        Self::Meaning
    }
}

impl From<CuktaWebMode> for CuktaSearchMode {
    #[requires(true)]
    #[ensures(true)]
    fn from(value: CuktaWebMode) -> Self {
        match value {
            CuktaWebMode::Meaning => Self::Meaning,
            CuktaWebMode::Word => Self::Word,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CuktaSearchTarget {
    Section,
    Paragraph,
    Example,
}

impl CuktaSearchTarget {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Section => "section",
            Self::Paragraph => "paragraph",
            Self::Example => "example",
        }
    }
}

#[invariant(::Section { .. } => true)]
#[invariant(::Index => true)]
#[invariant(::Search(_) => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CuktaWebView {
    Section { reference: String },
    Index,
    Search(CuktaWebSearchState),
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaWebState {
    pub view: CuktaWebView,
}

impl Default for CuktaWebState {
    #[requires(true)]
    #[ensures(matches!(ret.view, CuktaWebView::Section { .. }))]
    fn default() -> Self {
        Self {
            view: CuktaWebView::Section {
                reference: DEFAULT_CUKTA_SECTION_ID.to_owned(),
            },
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaWebSearchState {
    pub mode: CuktaWebMode,
    pub query: String,
    pub count: usize,
    pub targets: Vec<CuktaSearchTarget>,
}

impl Default for CuktaWebSearchState {
    #[requires(true)]
    #[ensures(ret.count == CUKTA_WEB_DEFAULT_COUNT)]
    fn default() -> Self {
        Self {
            mode: CuktaWebMode::Meaning,
            query: String::new(),
            count: CUKTA_WEB_DEFAULT_COUNT,
            targets: default_cukta_target_values(),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaTocNode {
    pub node_id: String,
    pub number_label: Option<String>,
    pub label: String,
    pub href: String,
    pub active: bool,
    pub section_id: Option<String>,
    pub current: bool,
    pub children: Vec<CuktaTocNode>,
}

/// The heading of a section page: the number that the book prints for the
/// section, when it has one, and the title as the book marks it up. The
/// title keeps a cited form's role, language and dictionary link, so the
/// page draws it in the reader's script.
#[invariant(!title_inlines.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaSectionHeading {
    pub number: Option<jbotci_cll::CllSectionNumber>,
    pub title_inlines: Vec<jbotci_cll::CllInline>,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaSectionLink {
    pub label: String,
    pub href: String,
}

/// One line of the index page.
#[invariant(anchor_id.as_ref().is_none_or(|id| !id.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaIndexEntry {
    /// The id that a `see` entry links to, on the entry it links to.
    pub anchor_id: Option<String>,
    pub path: CllIndexPath,
    pub target: CuktaIndexTarget,
}

/// Where an index entry sends the reader.
#[invariant(
    ::References { references } => !references.is_empty(),
    "a located entry names at least one section, and every indexed section resolves"
)]
#[invariant(::See { href, .. } => href.as_ref().is_none_or(|href| href.starts_with('#')))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CuktaIndexTarget {
    /// The sections that the entry indexes.
    References { references: Vec<CuktaSectionLink> },
    /// Another entry, with the in-page link to it.
    See {
        path: CllIndexPath,
        href: Option<String>,
    },
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaModeOption {
    pub value: String,
    pub label: String,
    pub selected: bool,
    pub disabled: bool,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaTargetOption {
    pub value: String,
    pub label: String,
    pub selected: bool,
}

/// One rendered search hit. `kind` stays the typed chunk kind rather than a
/// display string so the card can carry `CllSearchChunk`'s guarantee that only
/// a paragraph projection has a paragraph designation — otherwise a
/// deserialized card could claim to be a rule-status section.
#[invariant(
    role.is_none() || *kind == CllSearchChunkKind::Paragraph,
    "only a paragraph projection carries a paragraph's designation"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaSearchResultCard {
    pub rank: usize,
    pub similarity_label: Option<String>,
    pub kind: CllSearchChunkKind,
    /// The designation of the paragraph this hit was projected from, so the
    /// reader sets a rule-status note off in search results the same way it
    /// does when the note's own section is read.
    pub role: Option<CllParagraphRole>,
    pub label: String,
    pub href: String,
    pub section_label: String,
    pub preview: String,
}

impl CuktaSearchResultCard {
    /// Whether this hit is one of the edition's rule-status notes.
    #[requires(true)]
    #[ensures(ret -> self.kind == CllSearchChunkKind::Paragraph)]
    pub fn is_status_note(&self) -> bool {
        self.role
            .as_ref()
            .is_some_and(CllParagraphRole::is_status_note)
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaSemanticSearchHit {
    pub chunk_index: usize,
    pub score: f32,
}

#[invariant(::Section { .. } => true)]
#[invariant(::Index { .. } => true)]
#[invariant(::Search { .. } => true)]
#[invariant(::MissingSection => true)]
#[invariant(::Loading { .. } => true)]
#[invariant(::Error { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum CuktaPageKind {
    Section {
        section_heading: CuktaSectionHeading,
        section_parse_href: Option<String>,
        chapter_title: Option<String>,
        previous_section: Option<CuktaSectionLink>,
        next_section: Option<CuktaSectionLink>,
        chapter_prelude_blocks: Vec<CllBlock>,
        blocks: Vec<CllBlock>,
    },
    Index {
        entries: Vec<CuktaIndexEntry>,
    },
    Search {
        state: CuktaWebSearchState,
        mode_options: Vec<CuktaModeOption>,
        target_options: Vec<CuktaTargetOption>,
        results: Vec<CuktaSearchResultCard>,
        message: Option<String>,
        has_more: bool,
        load_more_href: Option<String>,
    },
    MissingSection,
    Loading {
        message: String,
    },
    Error {
        message: String,
    },
}

/// One complete cukta page. A reader draws it without the book: `references`
/// holds the examples and the link hrefs that the page takes from it.
#[invariant(
    matches!(page_kind, CuktaPageKind::Section { .. } | CuktaPageKind::Index { .. }) || references.is_empty(),
    "only a section and the index show text of the book"
)]
#[invariant(
    !matches!(page_kind, CuktaPageKind::MissingSection) || current_section_id.is_none(),
    "a missing section page has no current section ID"
)]
#[expensive_invariant(
    cukta_page_reference_names(references.examples(), page_kind).names_exactly(references),
    "the references are exactly the examples and the link targets that the page names"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct CuktaPageData {
    pub toc: Vec<CuktaTocNode>,
    pub current_section_id: Option<String>,
    pub page_kind: CuktaPageKind,
    #[serde(default)]
    pub references: CllPageReferences,
}

impl CuktaPageData {
    /// A page of `site`, with the references that `page_kind` needs. If the
    /// book does not hold one of them, this is an error.
    #[requires(true)]
    #[ensures(true)]
    pub fn from_site(
        site: &jbotci_cll::CllSite,
        toc: Vec<CuktaTocNode>,
        current_section_id: Option<String>,
        page_kind: CuktaPageKind,
    ) -> Result<Self, CllError> {
        let references =
            cukta_page_reference_names(&site.examples_by_id, &page_kind).resolve(site)?;
        Ok(new!(CuktaPageData {
            toc: toc,
            current_section_id: current_section_id,
            page_kind: page_kind,
            references: references,
        }))
    }

    /// A page that shows only an error message.
    #[requires(true)]
    #[ensures(matches!(ret.page_kind, CuktaPageKind::Error { .. }))]
    pub fn message(toc: Vec<CuktaTocNode>, message: String) -> Self {
        new!(CuktaPageData {
            toc: toc,
            current_section_id: None,
            page_kind: CuktaPageKind::Error { message },
            references: CllPageReferences::default(),
        })
    }
}

/// Collects what `page_kind` names in the book. It reads every part of the
/// page that shows text of the book: the heading, the chapter prelude and the
/// blocks of a section, and the terms of the index. A search card holds plain
/// text and its own href.
#[requires(true)]
#[ensures(true)]
fn cukta_page_reference_names<'a>(
    examples: &'a BTreeMap<String, CllExample>,
    page_kind: &CuktaPageKind,
) -> CllPageReferenceCollector<'a> {
    let mut names = CllPageReferenceCollector::new(examples);
    match page_kind {
        CuktaPageKind::Section {
            section_heading,
            chapter_prelude_blocks,
            blocks,
            ..
        } => {
            names.add_inlines(&section_heading.title_inlines);
            names.add_blocks(chapter_prelude_blocks);
            names.add_blocks(blocks);
        }
        CuktaPageKind::Index { entries } => {
            for entry in entries {
                let see_path = match entry.target.as_data() {
                    data!(CuktaIndexTarget::See { path, .. }) => Some(path),
                    data!(CuktaIndexTarget::References { .. }) => None,
                };
                for path in std::iter::once(&entry.path).chain(see_path) {
                    for term in &path.terms {
                        names.add_inlines(&term.inlines);
                    }
                }
            }
        }
        CuktaPageKind::Search { .. }
        | CuktaPageKind::MissingSection
        | CuktaPageKind::Loading { .. }
        | CuktaPageKind::Error { .. } => {}
    }
    names
}

#[invariant(::Word => true)]
#[invariant(::Rafsi => true)]
#[invariant(::Sound => true)]
#[invariant(::Meaning => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VlackuWebMode {
    Word,
    Rafsi,
    Sound,
    Meaning,
}

impl Default for VlackuWebMode {
    #[requires(true)]
    #[ensures(ret == VlackuWebMode::Word)]
    fn default() -> Self {
        Self::Word
    }
}

pub const VLACKU_MIN_VOTES_LOWEST: i32 = -10;
pub const VLACKU_MIN_VOTES_HIGHEST: i32 = 20;
pub const VLACKU_WEB_DEFAULT_MIN_VOTES: i32 = 1;

/// The minimum vote count, or no vote filter.
#[invariant(::Any => true)]
#[invariant(::AtLeast { votes } => (VLACKU_MIN_VOTES_LOWEST..=VLACKU_MIN_VOTES_HIGHEST).contains(votes))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VlackuVoteFilter {
    Any,
    AtLeast { votes: i32 },
}

impl Default for VlackuVoteFilter {
    #[requires(true)]
    #[ensures(ret.as_search_min_votes() == Some(VLACKU_WEB_DEFAULT_MIN_VOTES))]
    fn default() -> Self {
        new!(VlackuVoteFilter::AtLeast {
            votes: VLACKU_WEB_DEFAULT_MIN_VOTES
        })
    }
}

impl VlackuVoteFilter {
    #[requires(true)]
    #[ensures(ret.is_none_or(|votes| (VLACKU_MIN_VOTES_LOWEST..=VLACKU_MIN_VOTES_HIGHEST).contains(&votes)))]
    pub fn as_search_min_votes(self) -> Option<i32> {
        match self.into_data() {
            data!(VlackuVoteFilter::Any) => None,
            data!(VlackuVoteFilter::AtLeast { votes }) => Some(votes),
        }
    }

    #[requires(true)]
    #[ensures(ret.as_search_min_votes().unwrap_or(VLACKU_MIN_VOTES_LOWEST - 1) >= self.as_search_min_votes().unwrap_or(VLACKU_MIN_VOTES_LOWEST - 1))]
    pub fn step_up(self) -> Self {
        self.step_by(1)
    }

    #[requires(true)]
    #[ensures(ret.as_search_min_votes().unwrap_or(VLACKU_MIN_VOTES_LOWEST - 1) <= self.as_search_min_votes().unwrap_or(VLACKU_MIN_VOTES_LOWEST - 1))]
    pub fn step_down(self) -> Self {
        self.step_by(-1)
    }

    #[requires(true)]
    #[ensures(steps == 0 -> ret == self)]
    pub fn step_by(self, steps: i32) -> Self {
        let stop = self
            .as_search_min_votes()
            .unwrap_or(VLACKU_MIN_VOTES_LOWEST - 1)
            .saturating_add(steps)
            .clamp(VLACKU_MIN_VOTES_LOWEST - 1, VLACKU_MIN_VOTES_HIGHEST);
        if stop < VLACKU_MIN_VOTES_LOWEST {
            new!(VlackuVoteFilter::Any)
        } else {
            new!(VlackuVoteFilter::AtLeast { votes: stop })
        }
    }

    /// URL input is clamped before it enters the typed state.
    #[requires(true)]
    #[ensures(value == "any" -> ret.as_search_min_votes().is_none())]
    fn from_url_value(value: &str) -> Self {
        if value == "any" {
            return new!(VlackuVoteFilter::Any);
        }
        let digits = value.strip_prefix(['+', '-']).unwrap_or(value);
        if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
            return Self::default();
        }
        let votes = value
            .parse::<i32>()
            .map(|votes| votes.clamp(VLACKU_MIN_VOTES_LOWEST, VLACKU_MIN_VOTES_HIGHEST))
            .unwrap_or(if value.starts_with('-') {
                VLACKU_MIN_VOTES_LOWEST
            } else {
                VLACKU_MIN_VOTES_HIGHEST
            });
        new!(VlackuVoteFilter::AtLeast { votes })
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuWebState {
    #[serde(default)]
    pub min_votes: VlackuVoteFilter,
    pub mode: VlackuWebMode,
    pub query: String,
    pub count: usize,
    pub word_types: Vec<String>,
}

impl Default for VlackuWebState {
    #[requires(true)]
    #[ensures(ret.mode == VlackuWebMode::Word)]
    #[ensures(ret.count == VLACKU_WEB_DEFAULT_COUNT)]
    fn default() -> Self {
        Self {
            min_votes: VlackuVoteFilter::default(),
            mode: VlackuWebMode::Word,
            query: String::new(),
            count: VLACKU_WEB_DEFAULT_COUNT,
            word_types: Vec::new(),
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GimfihiWebSource {
    pub language: String,
    pub weight: Option<String>,
    pub word: String,
}

/// Which field of one gimfi'i source row failed the Generate check.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GimfihiSourceField {
    Language,
    Weight,
    Word,
}

/// The first problem in one source row. Duplicate languages and preset
/// membership stay on the whole request.
#[invariant(!message.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GimfihiSourceRowError {
    pub field: GimfihiSourceField,
    pub message: String,
}

/// Presentation-only IPA rendering state for one live gimfi'i source-word input.
#[invariant(rendered_ipa.as_ref().is_none_or(|ipa| !ipa.trim().is_empty() && !ipa.starts_with('[') && !ipa.ends_with(']')))]
#[invariant(error.as_ref().is_none_or(|error| !error.trim().is_empty()))]
#[invariant(rendered_ipa.is_none() || error.is_none())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GimfihiSourceWordPreview {
    pub rendered_ipa: Option<String>,
    pub error: Option<String>,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GimfihiWebState {
    pub preset: Option<GimfihiPreset>,
    #[serde(default)]
    pub scorer: GimfihiScorer,
    pub sources: Vec<GimfihiWebSource>,
    pub shapes: Vec<GismuShape>,
    pub all_letters: bool,
    pub check_collisions: CollisionScope,
    pub show_collisions: bool,
    pub require_free_short_rafsi: bool,
    pub count: usize,
    pub highlight: Option<String>,
}

impl Default for GimfihiWebState {
    #[requires(true)]
    #[ensures(ret.preset == Some(GimfihiPreset::Data1995))]
    #[ensures(ret.scorer == GimfihiScorer::Classic)]
    #[ensures(ret.count == GIMFIHI_WEB_DEFAULT_COUNT)]
    fn default() -> Self {
        let preset = GimfihiPreset::Data1995;
        Self {
            preset: Some(preset),
            scorer: GimfihiScorer::Classic,
            sources: gimfihi_sources_for_preset(preset),
            shapes: default_shapes(),
            all_letters: false,
            check_collisions: CollisionScope::All,
            show_collisions: false,
            require_free_short_rafsi: false,
            count: GIMFIHI_WEB_DEFAULT_COUNT,
            highlight: None,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GimfihiPresetOption {
    pub value: String,
    pub label: String,
    pub selected: bool,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GimfihiWebResult {
    pub state: GimfihiWebState,
    pub output: Option<GimfihiOutput>,
    pub preset_options: Vec<GimfihiPresetOption>,
    pub language_suggestions: Vec<String>,
    pub errors: Vec<String>,
}

#[invariant(::Gentufa(_) => true)]
#[invariant(::Cukta(_) => true)]
#[invariant(::Vlacku(_) => true)]
#[invariant(::Gimfihi(_) => true)]
#[invariant(::Settings => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum WebRoute {
    Gentufa(GentufaWebState),
    Cukta(CuktaWebState),
    Vlacku(VlackuWebState),
    Gimfihi(GimfihiWebState),
    Settings,
}

/// Whether the address contains text that search engines must not index.
#[requires(true)]
#[ensures(true)]
pub fn route_noindex(route: &WebRoute) -> bool {
    match route {
        WebRoute::Gentufa(state) => !state.text.is_empty(),
        WebRoute::Cukta(state) => match &state.view {
            CuktaWebView::Search(search) => !search.query.is_empty(),
            CuktaWebView::Section { .. } | CuktaWebView::Index => false,
        },
        WebRoute::Vlacku(state) => {
            !state.query.is_empty()
                && (state.mode != VlackuWebMode::Word
                    || jbotci_search::vlacku::vlacku_exact_query_is_pattern(&state.query)
                    || jbotci_dictionary::LookupKey::from_typed(&state.query)
                        .ok()
                        .and_then(|key| jbotci_dictionary_data::english().lookup_word_index(&key))
                        .is_none())
        }
        WebRoute::Gimfihi(state) => {
            state.sources.iter().any(|source| !source.word.is_empty())
                || state
                    .highlight
                    .as_ref()
                    .is_some_and(|word| !word.is_empty())
        }
        WebRoute::Settings => false,
    }
}

impl Default for WebRoute {
    #[requires(true)]
    #[ensures(matches!(ret, WebRoute::Vlacku(_)))]
    fn default() -> Self {
        WebRoute::Vlacku(VlackuWebState::default())
    }
}

#[invariant(!self.href.is_empty())]
#[invariant(self.width > 0)]
#[invariant(self.height > 0)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct SocialImage {
    pub href: String,
    pub width: usize,
    pub height: usize,
}

#[invariant(!self.title.is_empty())]
#[invariant(!self.description.is_empty())]
#[invariant(self.canonical_url.starts_with('/'))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PageMeta {
    pub title: String,
    pub description: String,
    pub canonical_url: String,
    pub image: Option<SocialImage>,
}

#[invariant(!self.title.is_empty())]
#[invariant(!self.description.is_empty())]
#[invariant(self.canonical_url.starts_with('/'))]
#[invariant(self.manifest_href.starts_with('/'))]
#[invariant(self.icon_href.starts_with('/'))]
#[invariant(self.apple_touch_icon_href.starts_with('/'))]
#[invariant(!self.twitter_card.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct PageHead {
    pub title: String,
    pub description: String,
    pub canonical_url: String,
    pub manifest_href: String,
    pub icon_href: String,
    pub apple_touch_icon_href: String,
    pub light_theme_color: String,
    pub dark_theme_color: String,
    pub twitter_card: String,
    pub image: Option<SocialImage>,
}

pub const FAVICON_ASSET_PATH: &str = "/assets/icons/jbotci-icon-192.png";
pub const APPLE_TOUCH_ICON_ASSET_PATH: &str = "/assets/icons/apple-touch-icon.png";
pub const MANIFEST_ASSET_PATH: &str = "/assets/manifest.webmanifest";
/// The attribute that marks each tag of the page metadata in the document
/// head. The server writes the first set of these tags, and the page writes
/// each later one. A writer finds the tags to replace by this mark, so a tag
/// without it would stay in the head with the metadata of an old page.
pub const PAGE_HEAD_MARK_ATTRIBUTE: &str = "data-jbotci-meta";
pub const META_BLOCK_START: &str = "<!-- jbotci-meta-start -->";
pub const META_BLOCK_END: &str = "<!-- jbotci-meta-end -->";

#[invariant(!*hidden_by_vote_filter || (cards.is_empty() && state.min_votes.as_search_min_votes().is_some()))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuWebResult {
    #[serde(default)]
    pub hidden_by_vote_filter: bool,
    pub state: VlackuWebState,
    pub cards: Vec<VlackuWebCard>,
    pub word_type_options: Vec<VlackuWordTypeOption>,
    pub dictionary_info: Option<VlackuDictionaryInfo>,
    pub has_more: bool,
    pub message: Option<String>,
    pub errors: Vec<String>,
}

/// Entry IDs that the ranker can admit, with a second set for the empty-result notice.
#[invariant(eligible.len() <= without_vote_filter.len())]
#[expensive_invariant(eligible.is_subset(without_vote_filter))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct VlackuSemanticEligibility {
    pub eligible: BTreeSet<usize>,
    pub without_vote_filter: BTreeSet<usize>,
}

#[requires(true)]
#[ensures(ret.eligible.len() <= ret.without_vote_filter.len())]
pub fn vlacku_semantic_entry_eligibility(state: &VlackuWebState) -> VlackuSemanticEligibility {
    let state = normalize_vlacku_state(state);
    let options = VlackuSearchOptions::default().with_data(data! {
        word_types: vlacku_search_word_type_filters(&state.word_types),
        min_votes: state.min_votes.as_search_min_votes(),
    });
    let unfiltered = options.clone().with_data(data! { min_votes: None });
    let mut eligible = BTreeSet::new();
    let mut without_vote_filter = BTreeSet::new();
    for (index, entry) in jbotci_dictionary_data::english()
        .entries()
        .iter()
        .enumerate()
    {
        if dictionary_entry_passes_vlacku_entry_filters(entry, &unfiltered) {
            without_vote_filter.insert(index);
            if dictionary_entry_passes_vlacku_entry_filters(entry, &options) {
                eligible.insert(index);
            }
        }
    }
    new!(VlackuSemanticEligibility {
        eligible,
        without_vote_filter
    })
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuSemanticSearchHit {
    pub entry_index: usize,
    pub score: f32,
}

#[invariant(::GentufaPage { .. } => true)]
#[invariant(::CuktaPage { .. } => true)]
#[invariant(::CuktaSemanticPage { .. } => true)]
#[invariant(::VlackuPage { .. } => true)]
#[invariant(::VlackuSemanticPage { .. } => true)]
#[invariant(::GimfihiPage { .. } => true)]
#[invariant(::EmbeddingCorpusJson => true)]
#[invariant(::GentufaBlocksSvg { .. } => true)]
#[invariant(::GentufaBlocksPng { .. } => true)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum WebComputeRequest {
    GentufaPage {
        base_path: String,
        state: GentufaWebState,
        request: GentufaWebRequest,
    },
    CuktaPage {
        base_path: String,
        state: CuktaWebState,
    },
    CuktaSemanticPage {
        base_path: String,
        state: CuktaWebState,
        hits: Vec<CuktaSemanticSearchHit>,
        message: Option<String>,
        loading: bool,
    },
    VlackuPage {
        base_path: String,
        state: VlackuWebState,
    },
    VlackuSemanticPage {
        base_path: String,
        state: VlackuWebState,
        hits: Vec<VlackuSemanticSearchHit>,
        message: Option<String>,
        loading: bool,
    },
    GimfihiPage {
        base_path: String,
        state: GimfihiWebState,
    },
    EmbeddingCorpusJson,
    GentufaBlocksSvg {
        layout: GentufaBlocksLayout,
        show_glosses: bool,
        // The serialized name stays `script`, so the wire format does not change.
        #[serde(rename = "script")]
        orthography: GentufaOrthography,
    },
    GentufaBlocksPng {
        layout: GentufaBlocksLayout,
        show_glosses: bool,
        // The serialized name stays `script`, so the wire format does not change.
        #[serde(rename = "script")]
        orthography: GentufaOrthography,
    },
}

#[invariant(::GentufaPage { .. } => true)]
#[invariant(::CuktaPage { .. } => true)]
#[invariant(::VlackuPage { .. } => true)]
#[invariant(::GimfihiPage { .. } => true)]
#[invariant(::EmbeddingCorpusJson { .. } => true)]
#[invariant(::GentufaBlocksSvg { .. } => true)]
#[invariant(::GentufaBlocksPng { .. } => true)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "kebab-case")]
pub enum WebComputeResponse {
    GentufaPage {
        result: GentufaWebResult,
        meta: PageMeta,
    },
    CuktaPage {
        page: CuktaPageData,
        meta: PageMeta,
    },
    VlackuPage {
        result: VlackuWebResult,
        meta: PageMeta,
    },
    GimfihiPage {
        result: GimfihiWebResult,
        meta: PageMeta,
    },
    EmbeddingCorpusJson {
        json: String,
    },
    GentufaBlocksSvg {
        svg: String,
    },
    GentufaBlocksPng {
        bytes: Vec<u8>,
    },
}

/// Which budget or stop produced a web compute failure.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WebComputeFailure {
    OutputLimit,
    Interrupted,
    Other,
}

#[invariant(!message.is_empty())]
#[invariant(diagram_limit.is_none() || matches!(kind, WebComputeFailure::OutputLimit))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct WebComputeError {
    kind: WebComputeFailure,
    diagram_limit: Option<jbotci_gentufa::GentufaLimit>,
    message: String,
}

impl WebComputeError {
    #[requires(true)]
    #[ensures(ret == matches!(self.kind, WebComputeFailure::OutputLimit))]
    pub fn is_output_limit(&self) -> bool {
        matches!(self.kind, WebComputeFailure::OutputLimit)
    }

    /// The computation stopped because its cancellation flag was set.
    ///
    /// This is a deadline, not a user error and not an output-limit failure.
    #[requires(true)]
    #[ensures(ret == matches!(self.kind, WebComputeFailure::Interrupted))]
    pub fn is_interrupted(&self) -> bool {
        matches!(self.kind, WebComputeFailure::Interrupted)
    }

    #[requires(true)]
    #[ensures(matches!(ret.kind, WebComputeFailure::OutputLimit))]
    fn output_limit() -> Self {
        new!(WebComputeError {
            message: "The generated output exceeds the server limit.".to_owned(),
            kind: WebComputeFailure::OutputLimit,
            diagram_limit: None,
        })
    }
}

#[requires(true)]
#[ensures(matches!(error, OutputError::Limit { .. }) == ret.as_ref().is_some_and(|web_error| web_error.is_output_limit()))]
#[ensures(matches!(error, OutputError::Interrupted) == ret.as_ref().is_some_and(|web_error| web_error.is_interrupted()))]
fn web_compute_error_for_output(error: &OutputError) -> Option<WebComputeError> {
    match error {
        OutputError::Limit { .. } => Some(WebComputeError::output_limit()),
        OutputError::Interrupted => Some(WebComputeError::interrupted()),
        _ => None,
    }
}

impl WebComputeError {
    #[requires(true)]
    #[ensures(matches!(ret.kind, WebComputeFailure::Interrupted) && ret.diagram_limit.is_none())]
    fn interrupted() -> Self {
        new!(WebComputeError {
            message: "computation interrupted".to_owned(),
            kind: WebComputeFailure::Interrupted,
            diagram_limit: None,
        })
    }
    #[requires(true)]
    #[ensures(true)]
    fn from_export(error: jbotci_gentufa::GentufaExportError) -> Self {
        match error {
            jbotci_gentufa::GentufaExportError::Limit(limit) => {
                Self::output_limit().with_data(data! { diagram_limit: Some(limit) })
            }
            jbotci_gentufa::GentufaExportError::Interrupted => Self::interrupted(),
            error => Self::export(error),
        }
    }
    #[requires(true)]
    #[ensures(true)]
    pub fn diagram_limit(&self) -> Option<jbotci_gentufa::GentufaLimit> {
        self.diagram_limit
    }

    #[requires(true)]
    #[ensures(!ret.message.is_empty())]
    fn json(error: impl fmt::Display) -> Self {
        Self::from_message(format!("web compute JSON error: {error}"))
    }

    #[requires(true)]
    #[ensures(!ret.message.is_empty())]
    fn export(error: impl fmt::Display) -> Self {
        Self::from_message(format!("gentufa export failed: {error}"))
    }

    #[requires(true)]
    #[ensures(!ret.message.is_empty())]
    fn embedding(error: impl fmt::Display) -> Self {
        Self::from_message(format!("embedding input export failed: {error}"))
    }

    #[requires(!message.is_empty())]
    #[ensures(!ret.message.is_empty())]
    fn from_message(message: String) -> Self {
        new!(WebComputeError {
            message,
            kind: WebComputeFailure::Other,
            diagram_limit: None,
        })
    }
}

impl fmt::Display for WebComputeError {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for WebComputeError {}

#[invariant(self.word_type.as_ref().is_none_or(|word_type| !word_type.trim().is_empty()))]
#[invariant(self.word_type.is_some() == self.word_type_key.is_some())]
#[invariant(self.selmaho.is_none() || self.word_type.is_some())]
#[invariant(*invalid_lojban_word -> (ipa.is_none() && decomposition.is_empty() && !matches!(votes, VlackuVoteDisplay::Unknown) && !*can_add_to_jvozba))]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuWebCard {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_index: Option<EntryIndex>,
    pub rank: usize,
    pub word: String,
    pub display_word: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_type: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_type_key: Option<String>,
    #[serde(default)]
    pub invalid_lojban_word: bool,
    pub selmaho: Option<String>,
    pub author: Option<VlackuWebAuthor>,
    pub ipa: Option<String>,
    pub similarity: Option<f32>,
    pub votes: VlackuVoteDisplay,
    pub rafsi: Vec<String>,
    pub glosses: Vec<String>,
    #[serde(default)]
    pub definition_source: String,
    pub definition: Vec<VlackuInline>,
    pub notes: Vec<VlackuInline>,
    #[serde(default)]
    pub etymology: Vec<VlackuInline>,
    pub decomposition: Vec<VlackuCompositionPiece>,
    pub can_add_to_jvozba: bool,
}

#[invariant(::Hidden => true)]
#[invariant(::Known(_) => true)]
#[invariant(::Unknown => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VlackuVoteDisplay {
    Hidden,
    Known(String),
    Unknown,
}

#[invariant(::Text(text) => !text.is_empty())]
#[invariant(::WordRef { label, href, .. } => !label.is_empty() && !href.is_empty())]
#[invariant(::Math(math) => !math.source.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VlackuInline {
    Text(String),
    WordRef {
        label: String,
        href: String,
        can_add_to_jvozba: bool,
    },
    Math(VlackuMath),
}

#[invariant(!self.source.is_empty())]
#[invariant(self.markup.starts_with("<math") && self.markup.ends_with("</math>"))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuMath {
    pub source: String,
    pub markup: String,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuCompositionPiece {
    pub kind: VlackuCompositionPieceKind,
    pub surface: String,
    pub display_surface: String,
    pub sources: Vec<VlackuCompositionSource>,
}

impl VlackuCompositionPiece {
    /// The sources that the page shows with their own label, in display
    /// order.
    ///
    /// The renderer and page find both read this rule, so the page find
    /// index has one entry for each label on the page. A fu'ivla rafsi piece
    /// shows every source next to its surface, also when the source has the
    /// same spelling (`spageti` in `spageti'ykukte`). An ordinary rafsi piece
    /// shows its first source, and only when the source differs from the
    /// surface: a rafsi that is a whole word is one combined label. A hyphen
    /// shows no source.
    #[requires(true)]
    #[ensures(ret.len() <= self.sources.len())]
    #[ensures(self.kind == VlackuCompositionPieceKind::FuivlaRafsi -> ret.len() == self.sources.len())]
    #[ensures(self.kind != VlackuCompositionPieceKind::FuivlaRafsi -> ret.iter().all(|source| !source.is_surface) && ret.len() <= 1)]
    pub fn separately_shown_sources(&self) -> &[VlackuCompositionSource] {
        match self.kind {
            VlackuCompositionPieceKind::FuivlaRafsi => &self.sources,
            VlackuCompositionPieceKind::Rafsi => match self.sources.first() {
                Some(source) if !source.is_surface => &self.sources[..1],
                _ => &[],
            },
            VlackuCompositionPieceKind::Hyphen => &[],
        }
    }
}

#[invariant(!word.is_empty() && !href.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuCompositionSource {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_index: Option<EntryIndex>,
    pub word: String,
    pub href: String,
    pub is_surface: bool,
}

pub use jbotci_search::vlacku::VlackuCompositionKind as VlackuCompositionPieceKind;

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuWordTypeOption {
    pub value: String,
    pub label: String,
    pub section: VlackuWordTypeSection,
    pub count: usize,
    pub selected: bool,
    pub indeterminate: bool,
}

#[invariant(!self.value.is_empty() && !self.label.is_empty() && self.count > 0)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct VlackuWordTypeOptionTemplate {
    value: String,
    label: String,
    section: VlackuWordTypeSection,
    count: usize,
}

#[invariant(::Cmavo => true)]
#[invariant(::Cmevla => true)]
#[invariant(::Brivla => true)]
#[invariant(::Other => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VlackuWordTypeSection {
    Cmavo,
    Cmevla,
    Brivla,
    Other,
}

static VLACKU_WORD_TYPE_OPTION_TEMPLATES: jbotci_process_table::ProcessTable<
    Vec<VlackuWordTypeOptionTemplate>,
> = jbotci_process_table::ProcessTable::new(|| {
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for entry in jbotci_dictionary_data::english().entries() {
        let key = dictionary_option_key(entry);
        *counts.entry(key).or_default() += 1;
    }
    let brivla_count = vlacku_brivla_child_filter_values()
        .iter()
        .filter_map(|value| counts.get(*value))
        .copied()
        .sum::<usize>();
    if brivla_count > 0 {
        counts.insert("brivla".to_owned(), brivla_count);
    }
    let mut templates = counts
        .into_iter()
        .filter(|(value, _)| is_visible_word_type_filter(value))
        .map(|(value, count)| {
            new!(VlackuWordTypeOptionTemplate {
                label: word_type_label(&value),
                section: word_type_section(&value),
                value,
                count,
            })
        })
        .collect::<Vec<_>>();
    templates.sort_by(|left, right| {
        word_type_order_key(left.section, &left.value)
            .cmp(&word_type_order_key(right.section, &right.value))
    });
    templates
});

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuDictionaryInfo {
    pub lensisku_created_at: String,
    pub lensisku_created_date: String,
    pub count_tree: Vec<VlackuDictionaryCountNode>,
    pub total_count: usize,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuDictionaryCountNode {
    pub label: String,
    pub count: usize,
    pub children: Vec<VlackuDictionaryCountNode>,
}

#[invariant(::Lujvo => true)]
#[invariant(::Cmevla => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VlackuJvozbaMode {
    Lujvo,
    Cmevla,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuJvozbaItem {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub entry_index: Option<EntryIndex>,
    pub kind: VlackuJvozbaItemKind,
    pub value: String,
    pub source: Option<String>,
    pub indent_level: usize,
}

#[invariant(::Word => true)]
#[invariant(::FixedRafsi => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VlackuJvozbaItemKind {
    Word,
    FixedRafsi,
}

#[invariant(::Empty => true)]
#[invariant(::NeedsMore => true)]
#[invariant(::Success { .. } => true)]
#[invariant(::Error { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "status")]
pub enum VlackuJvozbaOutput {
    Empty,
    NeedsMore,
    Success {
        word: String,
        segments: Vec<VlackuJvozbaSegment>,
    },
    Error {
        message: String,
    },
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct VlackuJvozbaSegment {
    pub kind: VlackuJvozbaSegmentKind,
    pub text: String,
    pub tone: VlackuJvozbaSegmentTone,
}

#[invariant(::Rafsi => true)]
#[invariant(::Hyphen => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VlackuJvozbaSegmentKind {
    Rafsi,
    Hyphen,
}

#[invariant(::RafsiA => true)]
#[invariant(::RafsiB => true)]
#[invariant(::Hyphen => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum VlackuJvozbaSegmentTone {
    RafsiA,
    RafsiB,
    Hyphen,
}

#[requires(true)]
#[ensures(true)]
pub fn build_vlacku_web_result(state: &VlackuWebState) -> VlackuWebResult {
    build_vlacku_web_result_with_dictionary(state, jbotci_dictionary_data::english())
}

#[requires(true)]
#[ensures(true)]
fn build_vlacku_web_result_with_dictionary(
    state: &VlackuWebState,
    dictionary: &jbotci_dictionary::Dictionary<'_>,
) -> VlackuWebResult {
    let normalized_state = normalize_vlacku_state(state);
    let word_type_options = dictionary_word_type_options(&normalized_state.word_types);
    if normalized_state.query.is_empty() {
        return new!(VlackuWebResult {
            hidden_by_vote_filter: false,
            state: normalized_state,
            cards: Vec::new(),
            word_type_options,
            dictionary_info: Some(build_vlacku_dictionary_info()),
            has_more: false,
            message: None,
            errors: Vec::new(),
        });
    }
    if normalized_state.mode == VlackuWebMode::Meaning {
        return new!(VlackuWebResult {
            hidden_by_vote_filter: false,
            state: normalized_state,
            cards: Vec::new(),
            word_type_options,
            dictionary_info: None,
            has_more: false,
            message: Some("Meaning search is not available yet.".to_owned()),
            errors: Vec::new(),
        });
    }

    let request = match normalized_state.mode {
        VlackuWebMode::Word => VlackuRequest::valsi(&normalized_state.query),
        VlackuWebMode::Rafsi => VlackuRequest::rafsi(&normalized_state.query),
        VlackuWebMode::Sound => VlackuRequest::sound(&normalized_state.query),
        VlackuWebMode::Meaning => unreachable!("meaning mode returned above"),
    };
    let fetch_count = normalized_state
        .count
        .saturating_add(1)
        .min(VLACKU_WEB_MAX_COUNT);
    let output = run_vlacku_requests(
        dictionary,
        std::slice::from_ref(&request),
        &VlackuSearchOptions::default().with_data(data! {
            count: fetch_count,
            word_types: vlacku_search_word_type_filters(&normalized_state.word_types),
            min_votes: normalized_state.min_votes.as_search_min_votes(),
            decompose_lujvo: true,
        }),
    )
    .expect("a caller with no deadline holds a token that stays clear");
    // The search reports whether the vote filter hid every result, so a
    // second lookup with the filter off is unnecessary. Each lookup parses
    // its query once either way.
    let hidden_by_vote_filter = output.cards.is_empty()
        && output.outcome != jbotci_search::vlacku::VlackuOutcome::Invalid
        && normalized_state.min_votes.as_search_min_votes().is_some()
        && output.vote_filter_hid_results;
    let has_more = output.cards.len() > normalized_state.count;
    let cards = output
        .cards
        .into_iter()
        .take(normalized_state.count)
        .enumerate()
        .map(|(index, card)| web_card_from_search_card(index + 1, card))
        .collect::<Vec<_>>();
    let message = if cards.is_empty()
        && !hidden_by_vote_filter
        && output.outcome != jbotci_search::vlacku::VlackuOutcome::Invalid
    {
        Some("No matches found.".to_owned())
    } else {
        None
    };

    new!(VlackuWebResult {
        hidden_by_vote_filter,
        state: normalized_state,
        cards,
        word_type_options,
        dictionary_info: None,
        has_more,
        message,
        errors: output.diagnostics,
    })
}

#[requires(true)]
#[ensures(true)]
pub fn build_gimfihi_web_result(state: &GimfihiWebState) -> GimfihiWebResult {
    let normalized = normalize_gimfihi_state(state);
    let request = gimfihi_request_from_web_state(&normalized);
    let (output, errors) = match request {
        Ok(request) => match compose_gismu(
            jbotci_dictionary_data::english(),
            &request,
            &jbotci_interrupt::CancellationToken::never(),
        ) {
            Ok(output) => (Some(output), Vec::new()),
            // IPA diagnostics are tied to one editable source row and are
            // rendered there from the same resolver. Keeping them out of the
            // global list avoids reporting the same problem twice.
            Err(GimfihiError::InvalidIpa { .. }) => (None, Vec::new()),
            Err(error) => (None, vec![error.to_string()]),
        },
        Err(error) => (None, vec![error]),
    };
    GimfihiWebResult {
        preset_options: gimfihi_preset_options(normalized.preset),
        language_suggestions: preset_language_suggestions(),
        state: normalized,
        output,
        errors,
    }
}

/// Render a plain Lojban draft as IPA without generating or scoring candidates.
/// Bracketed IPA needs no redundant preview, but its resolution errors remain
/// visible. Invalid partial Lojban is silent while the user is typing.
#[requires(true)]
#[ensures(ret.rendered_ipa.is_none() || ret.error.is_none())]
pub fn gimfihi_source_word_preview(word: &str) -> GimfihiSourceWordPreview {
    match resolve_source_word(word) {
        Ok(resolved) if resolved.word.is_empty() || resolved.ipa.is_some() => {
            new!(GimfihiSourceWordPreview {
                rendered_ipa: None,
                error: None,
            })
        }
        Ok(resolved) => new!(GimfihiSourceWordPreview {
            rendered_ipa: lojban_text_to_ipa(&resolved.word, &CancellationToken::never()).ok(),
            error: None,
        }),
        Err(error) => new!(GimfihiSourceWordPreview {
            rendered_ipa: None,
            error: Some(error.to_string()),
        }),
    }
}

#[requires(true)]
#[ensures(true)]
fn gimfihi_request_from_web_state(state: &GimfihiWebState) -> Result<GimfihiRequest, String> {
    let sources = state
        .sources
        .iter()
        .map(|source| {
            gimfihi_source_input_from_web_source(source, state.preset)
                .map_err(|error| error.into_data().message)
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok(GimfihiRequest {
        scorer: state.scorer,
        phonetic_parameters: Default::default(),
        preset: state.preset,
        sources,
        shapes: state.shapes.clone(),
        all_letters: state.all_letters,
        check_collisions: state.check_collisions,
        show_collisions: state.show_collisions,
        require_free_short_rafsi: state.require_free_short_rafsi,
        skip: 0,
        count: state.count.clamp(1, GIMFIHI_WEB_MAX_COUNT),
        highlight: state.highlight.clone(),
    })
}

/// The first colon ends the language in a web link.
#[requires(true)]
#[ensures(ret.as_ref().ok().is_none_or(|code| !code.contains(':')))]
pub fn gimfihi_web_language(value: &str) -> Result<String, GimfihiError> {
    let language = normalized_source_language(value)?;
    if language.contains(':') {
        Err(GimfihiError::InvalidSourceLanguage { language })
    } else {
        Ok(language)
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|value| !value.is_empty()))]
fn gimfihi_web_source_weight_text(source: &GimfihiWebSource) -> Option<&str> {
    source
        .weight
        .as_deref()
        .map(str::trim)
        .filter(|value| !value.is_empty())
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|weight| weight.is_none()==gimfihi_web_source_weight_text(source).is_none()) || ret.is_err())]
fn gimfihi_explicit_weight(source: &GimfihiWebSource) -> Result<Option<u16>, GimfihiError> {
    gimfihi_web_source_weight_text(source)
        .map(parse_weight)
        .transpose()
}

/// Copy only an inherited value. Leave explicit text and missing custom values alone.
#[requires(true)]
#[ensures(ret.is_none_or(|weight| (GIMFIHI_MIN_WEIGHT..=GIMFIHI_MAX_WEIGHT).contains(&weight)))]
pub fn gimfihi_inherited_weight(
    source: &GimfihiWebSource,
    preset: Option<GimfihiPreset>,
) -> Option<u16> {
    if gimfihi_web_source_weight_text(source).is_some() {
        return None;
    }
    preset?.source_weight(&gimfihi_web_language(&source.language).ok()?)
}

/// An invalid explicit weight never inherits a preset value.
#[requires(true)]
#[ensures(ret.as_ref().ok().copied().flatten().is_none_or(|weight| (GIMFIHI_MIN_WEIGHT..=GIMFIHI_MAX_WEIGHT).contains(&weight)))]
pub fn gimfihi_effective_weight(
    source: &GimfihiWebSource,
    preset: Option<GimfihiPreset>,
) -> Result<Option<u16>, GimfihiError> {
    Ok(gimfihi_explicit_weight(source)?.or_else(|| gimfihi_inherited_weight(source, preset)))
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|input|preset.is_some() || input.explicit_weight.is_some()) || ret.is_err())]
fn gimfihi_source_input_from_web_source(
    source: &GimfihiWebSource,
    preset: Option<GimfihiPreset>,
) -> Result<GimfihiSourceInput, GimfihiSourceRowError> {
    let language = gimfihi_web_language(&source.language)
        .map_err(|error| gimfihi_source_row_error(GimfihiSourceField::Language, &error))?;
    let explicit_weight = gimfihi_explicit_weight(source)
        .map_err(|error| gimfihi_source_row_error(GimfihiSourceField::Weight, &error))?;
    if explicit_weight.is_none() && preset.is_none() {
        return Err(gimfihi_source_row_error(
            GimfihiSourceField::Weight,
            &GimfihiError::MissingExplicitWeight { language },
        ));
    }
    Ok(GimfihiSourceInput::from_fields(
        &language,
        &source.word,
        explicit_weight,
    ))
}

/// Check the word last. Keep the original IPA for the full request.
#[requires(true)]
#[ensures(ret.as_ref().err().is_none_or(|error| !error.message.is_empty()))]
pub fn check_gimfihi_source_row(
    source: &GimfihiWebSource,
    preset: Option<GimfihiPreset>,
) -> Result<(), GimfihiSourceRowError> {
    let input = gimfihi_source_input_from_web_source(source, preset)?;
    let prepared = match prepare_source_word(&input) {
        Ok(prepared) => prepared,
        Err(error) => return Err(gimfihi_source_row_error(GimfihiSourceField::Word, &error)),
    };
    if let Err(error) = validate_source_word(&prepared) {
        return Err(gimfihi_source_row_error(GimfihiSourceField::Word, &error));
    }
    Ok(())
}

#[requires(true)]
#[ensures(!ret.message.is_empty())]
fn gimfihi_source_row_error(
    field: GimfihiSourceField,
    error: &GimfihiError,
) -> GimfihiSourceRowError {
    new!(GimfihiSourceRowError {
        field,
        message: error.to_string(),
    })
}

#[requires(true)]
#[ensures(true)]
fn gimfihi_preset_options(selected: Option<GimfihiPreset>) -> Vec<GimfihiPresetOption> {
    jbotci_gimfihi::all_presets()
        .iter()
        .map(|preset| GimfihiPresetOption {
            value: preset.as_str().to_owned(),
            label: preset.as_str().to_owned(),
            selected: selected == Some(*preset),
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
pub fn build_vlacku_semantic_web_result_with_loading(
    state: &VlackuWebState,
    hits: &[VlackuSemanticSearchHit],
    message: Option<String>,
    loading: bool,
) -> VlackuWebResult {
    let normalized_state = normalize_vlacku_state(state);
    let word_type_options = dictionary_word_type_options(&normalized_state.word_types);
    if normalized_state.query.is_empty() {
        return new!(VlackuWebResult {
            hidden_by_vote_filter: false,
            state: normalized_state,
            cards: Vec::new(),
            word_type_options,
            dictionary_info: Some(build_vlacku_dictionary_info()),
            has_more: false,
            message: None,
            errors: Vec::new(),
        });
    }
    if let Some(message) = message {
        return new!(VlackuWebResult {
            hidden_by_vote_filter: false,
            state: normalized_state,
            cards: Vec::new(),
            word_type_options,
            dictionary_info: None,
            has_more: false,
            message: Some(message),
            errors: Vec::new(),
        });
    }
    if loading {
        return new!(VlackuWebResult {
            hidden_by_vote_filter: false,
            state: normalized_state,
            cards: Vec::new(),
            word_type_options,
            dictionary_info: None,
            has_more: false,
            message,
            errors: Vec::new(),
        });
    }

    let fetch_count = normalized_state
        .count
        .saturating_add(1)
        .min(VLACKU_WEB_MAX_COUNT);
    let dictionary = jbotci_dictionary_data::english();
    let options = VlackuSearchOptions::default().with_data(data! {
        count: fetch_count,
        word_types: vlacku_search_word_type_filters(&normalized_state.word_types),
            min_votes: normalized_state.min_votes.as_search_min_votes(),
        decompose_lujvo: true,
    });
    let filtered = hits
        .iter()
        .filter_map(|hit| {
            dictionary
                .entries()
                .get(hit.entry_index)
                .map(|entry| (hit.score, entry))
        })
        .filter(|(score, entry)| {
            dictionary_entry_passes_vlacku_filters(entry, &options, Some(*score), true)
        })
        .take(fetch_count)
        .map(|(score, entry)| dictionary_entry_card(dictionary, entry, Some(score), true))
        .collect::<Vec<_>>();
    let hidden_by_vote_filter =
        filtered.is_empty() && normalized_state.min_votes.as_search_min_votes().is_some() && {
            let unfiltered_options = options.with_data(data! { min_votes: None });
            hits.iter()
                .filter_map(|hit| {
                    dictionary
                        .entries()
                        .get(hit.entry_index)
                        .map(|entry| (hit.score, entry))
                })
                .any(|(score, entry)| {
                    dictionary_entry_passes_vlacku_filters(
                        entry,
                        &unfiltered_options,
                        Some(score),
                        true,
                    )
                })
        };
    let has_more = filtered.len() > normalized_state.count;
    let cards = filtered
        .into_iter()
        .take(normalized_state.count)
        .enumerate()
        .map(|(index, card)| web_card_from_search_card(index + 1, card))
        .collect::<Vec<_>>();
    let message = if cards.is_empty() {
        Some("No matches found.".to_owned())
    } else {
        None
    };

    new!(VlackuWebResult {
        hidden_by_vote_filter,
        state: normalized_state,
        cards,
        word_type_options,
        dictionary_info: None,
        has_more,
        message,
        errors: Vec::new(),
    })
}

#[requires(!reference.trim().is_empty())]
#[ensures(true)]
fn lookup_cukta_section<'a>(
    site: &'a jbotci_cll::CllSite,
    reference: &str,
) -> Option<&'a CllSection> {
    let section_id = cll_resolve_section_reference(site, reference)?;
    cll_lookup_section(site, &section_id)
}

#[requires(true)]
#[ensures(true)]
pub fn build_cukta_web_page(base_path: &str, state: &CuktaWebState) -> CuktaPageData {
    let normalized_state = normalize_cukta_state(state);
    let site = match embedded_cll_site() {
        Ok(site) => site,
        Err(error) => return CuktaPageData::message(Vec::new(), error.to_string()),
    };
    let (current_section_id, page_kind) = match normalized_state.view {
        CuktaWebView::Section { reference } => {
            if let Some(section) = lookup_cukta_section(site, &reference) {
                (
                    Some(section.section_id.clone()),
                    CuktaPageKind::Section {
                        section_heading: new!(CuktaSectionHeading {
                            number: section.number,
                            title_inlines: section.title_inlines.clone(),
                        }),
                        section_parse_href: chrestomathy_section_parse_href(site, section),
                        chapter_title: cll_section_chapter_title(site, &section.section_id),
                        previous_section: cll_previous_section_id(site, &section.section_id)
                            .and_then(|section_id| {
                                build_cukta_section_link(site, base_path, section_id)
                            }),
                        next_section: cll_next_section_id(site, &section.section_id).and_then(
                            |section_id| build_cukta_section_link(site, base_path, section_id),
                        ),
                        chapter_prelude_blocks: cll_section_prelude_blocks(site, section).to_vec(),
                        blocks: section.blocks.clone(),
                    },
                )
            } else {
                (None, CuktaPageKind::MissingSection)
            }
        }
        CuktaWebView::Index => (
            None,
            CuktaPageKind::Index {
                entries: build_cukta_index_entries(site, base_path),
            },
        ),
        CuktaWebView::Search(search_state) => {
            let output = cukta_search(
                site,
                search_state.mode.into(),
                &search_state.query,
                CuktaSearchWindow::first(search_state.count),
                cukta_target_filter(&search_state.targets),
            );
            let results = output
                .matches
                .into_iter()
                .map(|item| {
                    new!(CuktaSearchResultCard {
                        rank: item.rank,
                        similarity_label: item
                            .similarity
                            .map(|similarity| format!("{:.0}%", similarity * 100.0)),
                        kind: item.chunk.kind,
                        role: item.chunk.role.clone(),
                        label: item.chunk.label.clone(),
                        href: cukta_chunk_href(base_path, &item.chunk),
                        section_label: cll_numbered_title(
                            item.chunk.section_number.as_deref(),
                            &item.chunk.section_title,
                        ),
                        preview: truncate_preview(&item.chunk.text, 420),
                    })
                })
                .collect::<Vec<_>>();
            let has_more = output.has_more;
            (
                None,
                CuktaPageKind::Search {
                    state: search_state.clone(),
                    mode_options: cukta_mode_options(search_state.mode),
                    target_options: cukta_target_options(&search_state.targets),
                    results,
                    message: output.message,
                    has_more,
                    load_more_href: if has_more {
                        let mut next = search_state;
                        next.count = next.count.saturating_mul(2).clamp(1, CUKTA_WEB_MAX_COUNT);
                        Some(cukta_web_url(
                            base_path,
                            &CuktaWebState {
                                view: CuktaWebView::Search(next),
                            },
                        ))
                    } else {
                        None
                    },
                },
            )
        }
    };
    let toc = build_cukta_toc(site, base_path, current_section_id.as_deref());
    CuktaPageData::from_site(site, toc, current_section_id, page_kind).unwrap_or_else(|error| {
        CuktaPageData::message(build_cukta_toc(site, base_path, None), error.to_string())
    })
}

#[requires(true)]
#[ensures(true)]
pub fn build_cukta_semantic_web_page_with_loading(
    base_path: &str,
    state: &CuktaWebState,
    hits: &[CuktaSemanticSearchHit],
    message: Option<String>,
    loading: bool,
) -> CuktaPageData {
    let normalized_state = normalize_cukta_state(state);
    let search_state = match normalized_state.view.clone() {
        CuktaWebView::Search(search_state) => search_state,
        _ => return build_cukta_web_page(base_path, &normalized_state),
    };
    let site = match embedded_cll_site() {
        Ok(site) => site,
        Err(error) => return CuktaPageData::message(Vec::new(), error.to_string()),
    };
    let targets = cukta_target_filter(&search_state.targets);
    let chunks = cll_search_all_chunks(site);
    let mut results = Vec::new();
    if message.is_none() && !search_state.query.trim().is_empty() {
        for hit in hits {
            let Some(chunk) = chunks.get(hit.chunk_index) else {
                continue;
            };
            if !cukta_chunk_allowed(chunk.kind, targets) {
                continue;
            }
            results.push(new!(CuktaSearchResultCard {
                rank: results.len() + 1,
                similarity_label: Some(format!("{:.0}%", hit.score * 100.0)),
                kind: chunk.kind,
                role: chunk.role.clone(),
                label: chunk.label.clone(),
                href: cukta_chunk_href(base_path, chunk),
                section_label: cll_numbered_title(
                    chunk.section_number.as_deref(),
                    &chunk.section_title,
                ),
                preview: truncate_preview(&chunk.text, 420),
            }));
            if results.len() > search_state.count {
                break;
            }
        }
    }
    let has_more = results.len() > search_state.count;
    results.truncate(search_state.count);
    let message = message.or_else(|| {
        (!loading && results.is_empty() && !search_state.query.trim().is_empty())
            .then(|| "No matches found.".to_owned())
    });
    new!(CuktaPageData {
        toc: build_cukta_toc(site, base_path, None),
        current_section_id: None,
        page_kind: CuktaPageKind::Search {
            state: search_state.clone(),
            mode_options: cukta_mode_options(search_state.mode),
            target_options: cukta_target_options(&search_state.targets),
            results,
            message,
            has_more,
            load_more_href: if has_more {
                let mut next = search_state;
                next.count = next.count.saturating_mul(2).clamp(1, CUKTA_WEB_MAX_COUNT);
                Some(cukta_web_url(
                    base_path,
                    &CuktaWebState {
                        view: CuktaWebView::Search(next),
                    },
                ))
            } else {
                None
            },
        },
        references: CllPageReferences::default(),
    })
}

#[requires(true)]
#[ensures(true)]
pub fn parse_web_route(path: &str, query: &str) -> WebRoute {
    let logical = path.trim_start_matches('/').trim_end_matches('/');
    if logical.is_empty() {
        WebRoute::default()
    } else if logical == "settings" {
        WebRoute::Settings
    } else if logical == "cukta" || logical.starts_with("cukta/") {
        WebRoute::Cukta(parse_cukta_web_route(path, query))
    } else if logical == "vlacku" || logical.starts_with("vlacku/") {
        WebRoute::Vlacku(parse_vlacku_web_route(path, query))
    } else if is_gimfihi_route_logical(logical) {
        WebRoute::Gimfihi(parse_gimfihi_web_route(path, query))
    } else if logical == "gentufa" || logical.starts_with("gentufa/") {
        WebRoute::Gentufa(parse_gentufa_web_route(path, query))
    } else {
        WebRoute::default()
    }
}

#[requires(true)]
#[ensures(ret.starts_with(base_path) || base_path.is_empty())]
pub fn web_route_url(base_path: &str, route: &WebRoute) -> String {
    match route {
        WebRoute::Gentufa(state) => gentufa_web_url(base_path, state),
        WebRoute::Cukta(state) => cukta_web_url(base_path, state),
        WebRoute::Vlacku(state) => vlacku_web_url(base_path, state),
        WebRoute::Gimfihi(state) => gimfihi_web_url(base_path, state),
        WebRoute::Settings => prefixed_web_path(base_path, "/settings"),
    }
}

/// Page metadata for a UI thread that waits for the compute worker.
///
/// It never reads the book: the first read imports the whole book, and that
/// blocks the page (#1491). The metadata of a CLL section names no section
/// until the worker returns the finished metadata next to the page.
#[requires(true)]
#[ensures(ret.image.is_none(), "only the finished metadata of a chapter names an image")]
pub fn build_provisional_page_meta(base_path: &str, route: &WebRoute) -> PageMeta {
    match route {
        WebRoute::Cukta(state) => build_cukta_provisional_page_meta(base_path, state),
        WebRoute::Gentufa(_) | WebRoute::Gimfihi(_) | WebRoute::Vlacku(_) | WebRoute::Settings => {
            build_route_page_meta(base_path, route)
        }
    }
}

/// Page metadata that follows from the route and the embedded book.
///
/// Gentufa metadata is derived from a parse, gimfi'i metadata from a generation
/// run, and the vlacku description from a dictionary search. None of that work
/// belongs on a UI thread, and none of it is needed there: the compute worker
/// returns the finished metadata next to the result it already computed, so the
/// UI renders [`build_provisional_page_meta`] and adopts the worker's once it
/// lands. Callers that can afford to run the parser, the generator and the
/// search inline - server-side rendering on a blocking task - use
/// [`blocking::build_computed_page_meta`] instead.
///
/// The metadata of a CLL section is finished here. It reads the embedded book,
/// so only the worker and the server can call this for a cukta route.
#[requires(true)]
#[ensures(
    matches!(route, WebRoute::Gentufa(_) | WebRoute::Gimfihi(_) | WebRoute::Vlacku(_))
        -> ret.image.is_none(),
    "only cukta metadata carries an image that the route alone can name"
)]
#[ensures(
    !matches!(route, WebRoute::Gentufa(state) if ret.title != gentufa_page_meta_title(state)),
    "the gentufa title restates the submitted text and so is final before any parse"
)]
pub fn build_route_page_meta(base_path: &str, route: &WebRoute) -> PageMeta {
    match route {
        WebRoute::Gentufa(state) => build_gentufa_provisional_page_meta(base_path, state),
        WebRoute::Gimfihi(state) => build_gimfihi_provisional_page_meta(base_path, state),
        WebRoute::Vlacku(state) => build_vlacku_provisional_page_meta(base_path, state),
        WebRoute::Cukta(state) => build_cukta_page_meta(base_path, state),
        WebRoute::Settings => build_settings_page_meta(base_path),
    }
}

#[requires(true)]
#[ensures(ret.image.is_none())]
fn build_settings_page_meta(base_path: &str) -> PageMeta {
    page_meta(
        "Settings".to_owned(),
        "Browser-facing jbotci display and parser preferences.".to_owned(),
        web_route_url(base_path, &WebRoute::Settings),
        None,
    )
}

/// Page metadata builders that run the gentufa parser, the gimfi'i generator
/// and the dictionary search inline, so that a caller holding nothing but a
/// route still gets the metadata a result would have produced.
///
/// The module is unavailable on wasm32: in the browser this work belongs to the
/// compute worker, which builds its metadata from the result it already has,
/// and a UI thread that ran a deep parse here is exactly the stall issue #913
/// is about. Everything here therefore needs a caller that can block - the
/// server's metadata task, or a native test.
#[cfg(not(target_arch = "wasm32"))]
pub mod blocking {
    use super::*;

    #[requires(true)]
    #[ensures(true)]
    pub fn build_computed_page_meta_with_limits(
        base_path: &str,
        route: &WebRoute,
        render: jbotci_output::budget::RenderLimits,
        diagram: jbotci_gentufa::GentufaRenderLimits,
        cancellation: &CancellationToken,
    ) -> Result<PageMeta, WebComputeError> {
        if let WebRoute::Gentufa(state) = route {
            let state = normalize_gentufa_state(state);
            let options = GentufaWebOptions {
                dialect: state.dialect.clone(),
                view_mode: state.view_mode,
                orthography: GentufaOrthography::Latin,
                show_elided: state.show_elided,
                show_glosses: state.show_glosses,
                show_compounds: state.show_compounds,
                show_definitions: false,
                error_context_depth: 1,
                phonemes: PhonemeRenderOptions::default(),
            };
            let source = IndexedSource::borrowed(&state.text);
            let result = parse_gentufa_indexed_for_web_with_limits(
                &source,
                &options,
                Some(render),
                cancellation,
            )?;
            return build_gentufa_page_meta_for_source(
                base_path,
                &state,
                &result,
                &source,
                Some(diagram),
                cancellation,
            );
        }
        Ok(build_computed_page_meta(base_path, route))
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn build_computed_page_meta(base_path: &str, route: &WebRoute) -> PageMeta {
        match route {
            WebRoute::Gentufa(state) => build_gentufa_page_meta(base_path, state),
            WebRoute::Gimfihi(state) => build_gimfihi_page_meta(base_path, state),
            WebRoute::Vlacku(state) => build_vlacku_exact_page_meta(base_path, state),
            // Cukta and settings metadata follows from the route alone, so
            // there is nothing left for a computed pass to add.
            WebRoute::Cukta(_) | WebRoute::Settings => build_route_page_meta(base_path, route),
        }
    }

    #[requires(true)]
    #[ensures(ret.image.is_none())]
    fn build_vlacku_exact_page_meta(base_path: &str, state: &VlackuWebState) -> PageMeta {
        let state = normalize_vlacku_state(state);
        let exact_description = vlacku_exact_metadata_description(&state);
        build_vlacku_page_meta_with_description(base_path, &state, exact_description)
    }

    #[requires(true)]
    #[ensures(true)]
    fn vlacku_exact_metadata_description(state: &VlackuWebState) -> Option<String> {
        let query = state.query.as_str();
        if query.is_empty() {
            return None;
        }
        let request = match state.mode {
            VlackuWebMode::Word => VlackuRequest::valsi(query),
            VlackuWebMode::Rafsi => VlackuRequest::rafsi(query),
            VlackuWebMode::Meaning | VlackuWebMode::Sound => return None,
        };
        let output = run_vlacku_requests(
            jbotci_dictionary_data::english(),
            &[request],
            &VlackuSearchOptions::default().with_data(data! {
                count: 1,
                word_types: vlacku_search_word_type_filters(&state.word_types),
                min_votes: state.min_votes.as_search_min_votes(),
                decompose_lujvo: true,
            }),
        )
        .expect("a caller with no deadline holds a token that stays clear");
        output
            .cards
            .first()
            .and_then(|card| vlacku_definition_metadata_description(&card.definition))
    }

    #[requires(true)]
    #[ensures(true)]
    fn build_gentufa_page_meta(base_path: &str, state: &GentufaWebState) -> PageMeta {
        let state = normalize_gentufa_state(state);
        let options = GentufaWebOptions {
            dialect: state.dialect.clone(),
            view_mode: state.view_mode,
            orthography: GentufaOrthography::Latin,
            show_elided: state.show_elided,
            show_glosses: state.show_glosses,
            show_compounds: state.show_compounds,
            show_definitions: false,
            error_context_depth: 1,
            phonemes: PhonemeRenderOptions::default(),
        };
        let source = IndexedSource::borrowed(&state.text);
        let cancellation = CancellationToken::never();
        let result = parse_gentufa_indexed_for_web(&source, &options);
        build_gentufa_page_meta_for_source(base_path, &state, &result, &source, None, &cancellation)
            .expect("unrestricted metadata rendering")
    }

    #[requires(true)]
    #[ensures(true)]
    fn build_gimfihi_page_meta(base_path: &str, state: &GimfihiWebState) -> PageMeta {
        match &build_gimfihi_web_result(state).output {
            Some(output) => build_gimfihi_page_meta_from_output(base_path, state, output),
            None => build_gimfihi_provisional_page_meta(base_path, state),
        }
    }
}

#[requires(true)]
#[ensures(!ret.title.is_empty())]
pub fn build_page_head(meta: &PageMeta) -> PageHead {
    let asset_base = base_path_from_canonical(&meta.canonical_url);
    new!(PageHead {
        title: meta.title.clone(),
        description: meta.description.clone(),
        canonical_url: meta.canonical_url.clone(),
        manifest_href: prefixed_web_path(&asset_base, MANIFEST_ASSET_PATH),
        icon_href: prefixed_web_path(&asset_base, FAVICON_ASSET_PATH),
        apple_touch_icon_href: prefixed_web_path(&asset_base, APPLE_TOUCH_ICON_ASSET_PATH),
        light_theme_color: "#f6f1e8".to_owned(),
        dark_theme_color: "#090705".to_owned(),
        twitter_card: if meta.image.is_some() {
            "summary_large_image".to_owned()
        } else {
            "summary".to_owned()
        },
        image: meta.image.clone(),
    })
}

#[requires(true)]
#[ensures(ret.contains(META_BLOCK_START))]
pub fn render_page_head_metadata_block(
    origin: Option<&str>,
    meta: &PageMeta,
    include_title: bool,
) -> String {
    render_page_head_metadata_block_with_limit(
        origin,
        meta,
        include_title,
        jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    )
    .expect("unrestricted metadata rendering")
}

#[requires(true)]
#[ensures(true)]
pub fn render_page_head_metadata_block_in_scope(
    origin: Option<&str>,
    meta: &PageMeta,
    include_title: bool,
    scope: &jbotci_output::budget::TextScope,
) -> String {
    let head = build_page_head(meta);
    let canonical_url = absolute_page_head_url(origin, &head.canonical_url, &scope);
    let mut lines = scope.buffer_with("\n");
    {
        lines.push_str(&(META_BLOCK_START.to_owned()));
        lines.push('\n');
    };
    if include_title {
        {
            lines.push_str(
                &(scope.format(format_args!(
                    "<title>{}</title>",
                    escape_html_text_in_scope(&head.title, &scope)
                ))),
            );
            lines.push('\n');
        };
    }
    {
        lines.push_str(&(meta_tag("application-name", "jbotci", &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(meta_tag("apple-mobile-web-app-capable", "yes", &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(meta_tag("apple-mobile-web-app-title", "jbotci", &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(meta_tag("mobile-web-app-capable", "yes", &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(
            &(meta_tag_with_extra(
                "theme-color",
                &head.light_theme_color,
                " media=\"(prefers-color-scheme: light)\"",
                &scope,
            )),
        );
        lines.push('\n');
    };
    {
        lines.push_str(
            &(meta_tag_with_extra(
                "theme-color",
                &head.dark_theme_color,
                " media=\"(prefers-color-scheme: dark)\"",
                &scope,
            )),
        );
        lines.push('\n');
    };
    {
        lines.push_str(&(link_tag("manifest", &head.manifest_href, &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(link_tag("icon", &head.icon_href, &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(link_tag("shortcut icon", &head.icon_href, &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(link_tag("apple-touch-icon", &head.apple_touch_icon_href, &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(meta_tag("description", &head.description, &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(link_tag("canonical", &canonical_url, &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(property_meta_tag("og:title", &head.title, &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(property_meta_tag("og:description", &head.description, &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(property_meta_tag("og:type", "website", &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(property_meta_tag("og:url", &canonical_url, &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(meta_tag("twitter:title", &head.title, &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(meta_tag("twitter:description", &head.description, &scope)));
        lines.push('\n');
    };
    {
        lines.push_str(&(meta_tag("twitter:card", &head.twitter_card, &scope)));
        lines.push('\n');
    };
    if let Some(image) = &head.image {
        let image_url = absolute_page_head_url(origin, &image.href, &scope);
        {
            lines.push_str(&(property_meta_tag("og:image", &image_url, &scope)));
            lines.push('\n');
        };
        {
            lines.push_str(&(meta_tag("twitter:image", &image_url, &scope)));
            lines.push('\n');
        };
        {
            lines
                .push_str(&(property_meta_tag("og:image:width", &image.width.to_string(), &scope)));
            lines.push('\n');
        };
        {
            lines.push_str(
                &(property_meta_tag("og:image:height", &image.height.to_string(), &scope)),
            );
            lines.push('\n');
        };
    }
    {
        lines.push_str(&(META_BLOCK_END.to_owned()));
        lines.push('\n');
    };
    lines.into_piece()
}

#[requires(!title.is_empty())]
#[requires(!description.is_empty())]
#[requires(canonical_url.starts_with('/'))]
#[ensures(!ret.title.is_empty())]
fn page_meta(
    title: String,
    description: String,
    canonical_url: String,
    image: Option<SocialImage>,
) -> PageMeta {
    new!(PageMeta {
        title,
        description,
        canonical_url,
        image,
    })
}

#[requires(!href.is_empty())]
#[requires(width > 0)]
#[requires(height > 0)]
#[ensures(!ret.href.is_empty())]
fn social_image(href: String, width: usize, height: usize) -> SocialImage {
    new!(SocialImage {
        href,
        width,
        height,
    })
}

#[requires(true)]
#[ensures(ret.title == "jbotci gentufa blocks")]
fn gentufa_svg_export_options(
    show_glosses: bool,
    orthography: GentufaOrthography,
) -> jbotci_gentufa::GentufaSvgOptions {
    jbotci_gentufa::GentufaSvgOptions {
        show_glosses,
        orthography,
        title: "jbotci gentufa blocks".to_owned(),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn gentufa_export_content_type(format: GentufaExportFormat) -> &'static str {
    match format {
        GentufaExportFormat::Png => "image/png",
        GentufaExportFormat::Svg => "image/svg+xml; charset=utf-8",
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn gentufa_export_extension(format: GentufaExportFormat) -> &'static str {
    match format {
        GentufaExportFormat::Png => "png",
        GentufaExportFormat::Svg => "svg",
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|export| !export.bytes.is_empty()) || ret.is_err())]
pub fn render_gentufa_blocks_web_export(
    layout: &GentufaBlocksLayout,
    show_glosses: bool,
    orthography: GentufaOrthography,
    format: GentufaExportFormat,
) -> Result<GentufaWebExport, WebComputeError> {
    render_gentufa_blocks_web_export_with_limits(
        layout,
        show_glosses,
        orthography,
        format,
        None,
        &jbotci_interrupt::CancellationToken::never(),
    )
}

#[requires(true)]
#[ensures(true)]
pub fn render_gentufa_blocks_web_export_with_limits(
    layout: &GentufaBlocksLayout,
    show_glosses: bool,
    orthography: GentufaOrthography,
    format: GentufaExportFormat,
    limits: Option<jbotci_gentufa::GentufaRenderLimits>,
    cancellation: &CancellationToken,
) -> Result<GentufaWebExport, WebComputeError> {
    if cancellation.is_cancelled_entry() {
        return Err(WebComputeError::interrupted());
    }
    match format {
        GentufaExportFormat::Svg => {
            let options = gentufa_svg_export_options(show_glosses, orthography);
            let fonts = jbotci_gentufa::EmbeddedGentufaFonts::get();
            let svg = match limits {
                Some(limits) => jbotci_gentufa::render_gentufa_blocks_svg_with_limits(
                    layout,
                    &options,
                    fonts,
                    limits,
                    cancellation,
                ),
                None => jbotci_gentufa::render_gentufa_blocks_svg(layout, &options, fonts),
            }
            .map_err(WebComputeError::from_export)?;
            let dimensions = svg_dimensions(&svg);
            Ok(GentufaWebExport {
                content_type: gentufa_export_content_type(format).to_owned(),
                bytes: svg.into_bytes(),
                width: dimensions.map(|(width, _)| width),
                height: dimensions.map(|(_, height)| height),
            })
        }
        GentufaExportFormat::Png => {
            let options = jbotci_gentufa::GentufaPngOptions::default()
                .with_data(data! { svg: gentufa_svg_export_options(show_glosses, orthography) });
            let fonts = jbotci_gentufa::EmbeddedGentufaFonts::get();
            let bytes = match limits {
                Some(limits) => jbotci_gentufa::render_gentufa_blocks_png_with_limits(
                    layout,
                    &options,
                    fonts,
                    limits,
                    cancellation,
                ),
                None => jbotci_gentufa::render_gentufa_blocks_png(layout, &options, fonts),
            }
            .map_err(WebComputeError::from_export)?;
            let dimensions = png_dimensions(&bytes);
            Ok(GentufaWebExport {
                content_type: gentufa_export_content_type(format).to_owned(),
                bytes,
                width: dimensions.map(|(width, _)| width),
                height: dimensions.map(|(_, height)| height),
            })
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub fn render_gentufa_state_web_export_with_limits(
    state: &GentufaWebState,
    orthography: GentufaOrthography,
    format: GentufaExportFormat,
    render_limits: Option<jbotci_output::budget::RenderLimits>,
    diagram_limits: Option<jbotci_gentufa::GentufaRenderLimits>,
    cancellation: &CancellationToken,
) -> Result<GentufaWebExport, WebComputeError> {
    let state = normalize_gentufa_state(state);
    if state.text.is_empty() {
        return Err(WebComputeError::export(
            "gentufa export requires input text".to_owned(),
        ));
    }
    let options = GentufaWebOptions {
        dialect: state.dialect.clone(),
        view_mode: GentufaWebViewMode::Blocks,
        orthography,
        show_elided: state.show_elided,
        show_glosses: state.show_glosses,
        show_compounds: state.show_compounds,
        show_definitions: false,
        error_context_depth: 1,
        phonemes: PhonemeRenderOptions::default(),
    };
    let source = IndexedSource::borrowed(&state.text);
    let analysis = match gentufa_syntax_for_web(&source, &options, cancellation) {
        Ok(Some(analysis)) => analysis,
        Ok(None) => {
            return Err(WebComputeError::export(
                "gentufa export requires input text",
            ));
        }
        Err(GentufaSyntaxStop::Interrupted) => return Err(WebComputeError::interrupted()),
        Err(GentufaSyntaxStop::Failed(error)) => {
            return Err(gentufa_export_parse_error(&error, &source, render_limits));
        }
    };
    let data!(GentufaSourceAnalysis {
        morphology_options,
        morphology,
        parse,
        diagnostics,
    }) = analysis.into_data();
    let options = gentufa_blocks_projection_options(&options);
    let projection = match parse.as_data() {
        data!(SyntaxRecoveryParse::Valid { parse }) => SourceSurface::new_or_latin(
            &state.text,
            options.blocks.orthography,
            &morphology_options,
            options.blocks.phonemes,
        )
        .map_err(|_| jbotci_output::OutputError::Interrupted)
        .and_then(|surface| {
            generated_model_gentufa_blocks_projection(
                &parse.parse_tree,
                parse.features,
                &surface,
                &morphology.words,
                &options,
                cancellation,
            )
        }),
        data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }) => {
            Err(jbotci_output::OutputError::Recovery(error.to_string()))
        }
        data!(SyntaxRecoveryParse::Interrupted) => Err(jbotci_output::OutputError::Interrupted),
        data!(SyntaxRecoveryParse::Recovered { parse }) => Ok(recovered_gentufa_blocks_projection(
            parse,
            &state.text,
            &morphology.words,
            &options,
        )),
    }
    .map_err(|error| {
        if matches!(error, jbotci_output::OutputError::Interrupted) {
            return WebComputeError::interrupted();
        }
        gentufa_export_parse_error(
            &GentufaError {
                phase: Some(DiagnosticPhase::Syntax),
                message: error.to_string(),
                diagnostics,
            },
            &source,
            render_limits,
        )
    })?;
    render_gentufa_blocks_web_export_with_limits(
        &projection.into_blocks_layout(),
        state.show_glosses,
        orthography,
        format,
        diagram_limits,
        cancellation,
    )
}

#[requires(true)]
#[ensures(true)]
fn gentufa_export_parse_error(
    error: &GentufaError,
    source: &IndexedSource<'_>,
    limits: Option<jbotci_output::budget::RenderLimits>,
) -> WebComputeError {
    let limit = limits.map(|limits| limits.text).unwrap_or_else(|| {
        jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit")
    });
    let scope = jbotci_output::budget::TextScope::new(limit);
    let description = gentufa_error_metadata_description_in_scope(error, source, &scope);
    let message = scope.format(format_args!("gentufa export failed: {description}"));
    match scope.finish(message) {
        Ok(message) => WebComputeError::from_message(message),
        Err(_) => WebComputeError::output_limit(),
    }
}

#[requires(true)]
#[ensures(ret.starts_with(base_path) || base_path.is_empty())]
pub fn gentufa_export_url(
    base_path: &str,
    state: &GentufaWebState,
    format: GentufaExportFormat,
    orthography: GentufaOrthography,
) -> String {
    let state = normalize_gentufa_state(state);
    let mut pairs = Vec::new();
    if !state.text.is_empty() {
        pairs.push(("text".to_owned(), state.text.clone()));
    }
    if let Some(dialect) = state.dialect.as_ref() {
        pairs.push(("dialect".to_owned(), dialect.clone()));
    }
    if state.show_glosses {
        pairs.push(("glosses".to_owned(), "true".to_owned()));
    }
    if state.show_elided {
        pairs.push(("elided".to_owned(), "true".to_owned()));
    }
    if !state.show_compounds {
        pairs.push(("compounds".to_owned(), "false".to_owned()));
    }
    if orthography != GentufaOrthography::Latin {
        pairs.push((
            "script".to_owned(),
            gentufa_orthography_query_value(orthography).to_owned(),
        ));
    }
    let path = prefixed_web_path(
        base_path,
        &format!("/gentufa.{}", gentufa_export_extension(format)),
    );
    if pairs.is_empty() {
        path
    } else {
        format!(
            "{path}?{}",
            pairs
                .iter()
                .map(|(key, value)| format!("{key}={}", percent_encode(value)))
                .collect::<Vec<_>>()
                .join("&")
        )
    }
}

#[requires(true)]
#[ensures(true)]
pub fn parse_gentufa_web_export_request(query: &str) -> GentufaWebExportRequest {
    let mut state = parse_gentufa_web_route("/gentufa", query);
    let mut orthography = GentufaOrthography::Latin;
    for (key, value) in parse_query_pairs(query) {
        match key.as_str() {
            "script" | "orthography" => {
                if let Some(parsed) = parse_gentufa_orthography_query_value(&value) {
                    orthography = parsed;
                }
            }
            _ => {}
        }
    }
    state.view_mode = GentufaWebViewMode::Blocks;
    GentufaWebExportRequest { state, orthography }
}

#[requires(true)]
#[ensures(true)]
fn svg_dimensions(svg: &str) -> Option<(usize, usize)> {
    let document = roxmltree::Document::parse(svg).ok()?;
    let root = document.root_element();
    let width = root.attribute("width")?.parse::<f32>().ok()?;
    let height = root.attribute("height")?.parse::<f32>().ok()?;
    positive_ceil_dimensions(width, height)
}

#[requires(true)]
#[ensures(true)]
fn png_dimensions(bytes: &[u8]) -> Option<(usize, usize)> {
    if bytes.len() < 24 || !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return None;
    }
    let width = u32::from_be_bytes(bytes[16..20].try_into().ok()?);
    let height = u32::from_be_bytes(bytes[20..24].try_into().ok()?);
    if width == 0 || height == 0 {
        return None;
    }
    Some((width as usize, height as usize))
}

#[requires(width.is_finite() && height.is_finite())]
#[ensures(ret.is_none_or(|(width, height)| width > 0 && height > 0))]
fn positive_ceil_dimensions(width: f32, height: f32) -> Option<(usize, usize)> {
    if width <= 0.0 || height <= 0.0 {
        return None;
    }
    Some((width.ceil() as usize, height.ceil() as usize))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn gentufa_orthography_query_value(orthography: GentufaOrthography) -> &'static str {
    match orthography {
        GentufaOrthography::Latin => "latin",
        GentufaOrthography::Cyrillic => "cyrillic",
        GentufaOrthography::Zbalermorna => "zbalermorna",
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_gentufa_orthography_query_value(value: &str) -> Option<GentufaOrthography> {
    match value.trim().to_ascii_lowercase().as_str() {
        "latin" => Some(GentufaOrthography::Latin),
        "cyrillic" => Some(GentufaOrthography::Cyrillic),
        "zbalermorna" | "zbal" => Some(GentufaOrthography::Zbalermorna),
        _ => None,
    }
}

/// Gentufa metadata for a route whose text has not been parsed yet: the title
/// is already final, while the description and the social image stay at the
/// values a blank parse would produce until
/// [`build_gentufa_page_meta_from_result`] receives a real result.
#[requires(true)]
#[ensures(ret.title == gentufa_page_meta_title(state))]
#[ensures(ret.image.is_none())]
fn build_gentufa_provisional_page_meta(base_path: &str, state: &GentufaWebState) -> PageMeta {
    let state = normalize_gentufa_state(state);
    page_meta(
        gentufa_page_meta_title(&state),
        GENTUFA_DEFAULT_METADATA_DESCRIPTION.to_owned(),
        gentufa_web_url(base_path, &state),
        None,
    )
}

/// The gentufa page title restates the submitted text, so it needs no parse and
/// does not change once one has run.
#[requires(true)]
#[ensures(!ret.is_empty())]
fn gentufa_page_meta_title(state: &GentufaWebState) -> String {
    let text = state.text.trim();
    if text.is_empty() {
        "jbotci gentufa".to_owned()
    } else {
        format!("{text} - jbotci gentufa")
    }
}

const GENTUFA_DEFAULT_METADATA_DESCRIPTION: &str =
    "Parse Lojban text into bracketed blocks, table rows, and reference arrows.";

/// Gentufa metadata carrying what a parse contributes: the bracket preview or
/// the leading diagnostic as the description, and a social image for a
/// successful parse.
///
/// A result may describe text the route does not carry: the default gentufa
/// view parses [`DEFAULT_GENTUFA_TEXT`] so the page is not blank, while the URL
/// stays bare and the route state holds no text at all. Metadata describes the
/// route, so that sample contributes nothing here - its bracket preview would
/// describe text no reader submitted, and its social image would be a
/// `gentufa.png` naming no text, which the export endpoint rejects. An empty
/// route text therefore yields exactly what a blank parse does.
///
/// A successful parse whose bracket preview is empty is the same kind of page.
/// Erasure can leave nothing to quote and nothing to draw, so the description
/// and the image stay provisional.
#[requires(true)]
#[ensures(ret.title == gentufa_page_meta_title(state))]
#[ensures(
    state.text.trim().is_empty() -> ret.image.is_none(),
    "a route with no text names no image to export"
)]
#[ensures(
    state.text.trim().is_empty() -> ret.description == GENTUFA_DEFAULT_METADATA_DESCRIPTION,
    "a route with no text is described by the blank page, not by a parse of other text"
)]
#[expensive_ensures(
    !matches!(
        result,
        GentufaWebResult::Success(success)
            if truncate_preview(&success.brackets_text, 160).is_empty()
    ) || (ret.description == GENTUFA_DEFAULT_METADATA_DESCRIPTION && ret.image.is_none())
)]
pub fn build_gentufa_page_meta_from_result(
    base_path: &str,
    state: &GentufaWebState,
    result: &GentufaWebResult,
    source: &IndexedSource<'_>,
) -> PageMeta {
    build_gentufa_page_meta_for_source(
        base_path,
        &normalize_gentufa_state(state),
        result,
        source,
        None,
        &CancellationToken::never(),
    )
    .expect("unrestricted metadata rendering")
}

#[requires(true)]
#[ensures(true)]
fn build_gentufa_page_meta_for_source(
    base_path: &str,
    state: &GentufaWebState,
    result: &GentufaWebResult,
    source: &IndexedSource<'_>,
    limits: Option<jbotci_gentufa::GentufaRenderLimits>,
    cancellation: &CancellationToken,
) -> Result<PageMeta, WebComputeError> {
    if state.text.is_empty() {
        return Ok(build_gentufa_provisional_page_meta(base_path, state));
    }
    let title = gentufa_page_meta_title(state);
    let (description, image) = match result {
        GentufaWebResult::Blank => (GENTUFA_DEFAULT_METADATA_DESCRIPTION.to_owned(), None),
        GentufaWebResult::Success(success) => {
            let preview = truncate_preview(&success.brackets_text, 160);
            // An empty preview has nothing to quote and nothing to draw.
            // Return the provisional page before any image export.
            if preview.is_empty() {
                return Ok(build_gentufa_provisional_page_meta(base_path, state));
            }
            let image = gentufa_social_image_from_success_with_limits(
                base_path,
                state,
                success,
                limits,
                cancellation,
            )?;
            (preview, image)
        }
        GentufaWebResult::Error(error) => (gentufa_error_metadata_description(error, source), None),
    };
    Ok(page_meta(
        title,
        description,
        gentufa_web_url(base_path, state),
        image,
    ))
}

#[requires(true)]
#[ensures(true)]
fn gentufa_social_image_from_success_with_limits(
    base_path: &str,
    state: &GentufaWebState,
    success: &GentufaSuccess,
    limits: Option<jbotci_gentufa::GentufaRenderLimits>,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<Option<SocialImage>, WebComputeError> {
    let export = render_gentufa_blocks_web_export_with_limits(
        &success.blocks_layout,
        state.show_glosses,
        GentufaOrthography::Latin,
        GentufaExportFormat::Svg,
        limits,
        cancellation,
    );
    let export = match export {
        Ok(export) => export,
        Err(_) if limits.is_none() => return Ok(None),
        Err(error) => return Err(error),
    };
    let (Some(svg_width), Some(svg_height)) = (export.width, export.height) else {
        return Ok(None);
    };
    let width = (svg_width as f32 * DEFAULT_GENTUFA_PNG_SCALE).ceil() as usize;
    let height = (svg_height as f32 * DEFAULT_GENTUFA_PNG_SCALE).ceil() as usize;
    Ok(Some(social_image(
        gentufa_export_url(
            base_path,
            state,
            GentufaExportFormat::Png,
            GentufaOrthography::Latin,
        ),
        width,
        height,
    )))
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn gentufa_error_metadata_description(error: &GentufaError, source: &IndexedSource<'_>) -> String {
    let scope = jbotci_output::budget::TextScope::new(
        jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit"),
    );
    scope
        .finish(gentufa_error_metadata_description_in_scope(
            error, source, &scope,
        ))
        .expect("unrestricted metadata description")
}

#[requires(true)]
#[ensures(ret.len() <= scope.limit().get())]
fn gentufa_error_metadata_description_in_scope(
    error: &GentufaError,
    source: &IndexedSource<'_>,
    scope: &jbotci_output::budget::TextScope,
) -> String {
    let Some(diagnostic) = error_metadata_diagnostic(&error.diagnostics) else {
        return scope.copy(&error.message);
    };
    let location = source.lf_location(ScalarOffset(diagnostic.primary_label().span.char_start));
    let mut output = scope.buffer_with(&scope.format(format_args!(
        "{} {} {}:{}:\n{}",
        diagnostic_severity_metadata_text(diagnostic.severity),
        diagnostic.code,
        location.line,
        location.column,
        diagnostic.message,
    )));
    for label in diagnostic.labels.iter().filter(|label| !label.primary) {
        output.push('\n');
        output.push_str(&label.message);
    }
    for note in &diagnostic.notes {
        if !diagnostic_plain_note_is_hidden(note) {
            output.push('\n');
            output.push_str(note);
        }
    }
    for note in &diagnostic.styled_notes {
        if !diagnostic_styled_note_is_hidden(note) {
            let note_text = scope.join(
                note.segments.iter().map(|segment| segment.text.as_str()),
                "",
            );
            if !note_text.trim().is_empty() {
                output.push('\n');
                output.push_str(&note_text);
            }
        }
    }
    output.into_piece()
}

#[requires(true)]
#[ensures(true)]
fn error_metadata_diagnostic(diagnostics: &[Diagnostic]) -> Option<&Diagnostic> {
    diagnostics
        .iter()
        .find(|diagnostic| diagnostic.severity == DiagnosticSeverity::Error)
        .or_else(|| diagnostics.last())
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn diagnostic_severity_metadata_text(severity: DiagnosticSeverity) -> &'static str {
    match severity {
        DiagnosticSeverity::Error => "error",
        DiagnosticSeverity::Warning => "warning",
        DiagnosticSeverity::Advice => "advice",
    }
}

#[requires(true)]
#[ensures(true)]
fn diagnostic_plain_note_is_hidden(text: &str) -> bool {
    text.trim_start().starts_with("expected one of:")
}

#[requires(true)]
#[ensures(matches!(note.mode, DiagnosticNoteMode::Summary) && diagnostic_text_segments_text(&note.segments).trim_start().starts_with("expected one of:") -> ret)]
fn diagnostic_styled_note_is_hidden(note: &jbotci_diagnostics::DiagnosticStyledNote) -> bool {
    matches!(note.mode, DiagnosticNoteMode::Summary)
        && diagnostic_text_segments_text(&note.segments)
            .trim_start()
            .starts_with("expected one of:")
}

/// Cukta metadata that follows from the route alone, without the book. For the
/// index and a search it is final. For a section it stands until the finished
/// metadata arrives.
#[requires(true)]
#[ensures(ret.image.is_none())]
fn build_cukta_provisional_page_meta(base_path: &str, state: &CuktaWebState) -> PageMeta {
    let state = normalize_cukta_state(state);
    let canonical_url = cukta_web_url(base_path, &state);
    match &state.view {
        CuktaWebView::Index => page_meta(
            "jbotci CLL - CLL index".to_owned(),
            "Browse indexed CLL terms and jump directly into the embedded book.".to_owned(),
            canonical_url,
            None,
        ),
        CuktaWebView::Search(search) => {
            let query = search.query.trim();
            page_meta(
                if query.is_empty() {
                    "jbotci CLL - CLL search".to_owned()
                } else {
                    format!("{query} - jbotci CLL")
                },
                if query.is_empty() {
                    "Search sections, paragraphs, and examples across the embedded CLL.".to_owned()
                } else {
                    format!("Searching cukta for “{query}”.")
                },
                canonical_url,
                None,
            )
        }
        CuktaWebView::Section { .. } => page_meta(
            "jbotci CLL".to_owned(),
            "The requested section of The Contemporary Lojban Language.".to_owned(),
            canonical_url,
            None,
        ),
    }
}

/// The finished cukta metadata. For a section it reads the embedded book.
#[requires(true)]
#[ensures(true)]
fn build_cukta_page_meta(base_path: &str, state: &CuktaWebState) -> PageMeta {
    let state = normalize_cukta_state(state);
    let CuktaWebView::Section { reference } = &state.view else {
        return build_cukta_provisional_page_meta(base_path, &state);
    };
    let canonical_url = cukta_web_url(base_path, &state);
    let site = match embedded_cll_site() {
        Ok(site) => site,
        Err(error) => {
            return page_meta(
                "jbotci CLL - missing section".to_owned(),
                format!("The requested CLL section was not found: {error}."),
                canonical_url,
                None,
            );
        }
    };
    let Some(section) = lookup_cukta_section(site, reference) else {
        return page_meta(
            "jbotci CLL - missing section".to_owned(),
            "The requested CLL section was not found.".to_owned(),
            canonical_url,
            None,
        );
    };
    page_meta(
        format!(
            "{} - {}",
            site.metadata.edition.title,
            cll_section_chapter_display_title(site, section)
        ),
        format!("Section {}", format_section_display_title(section)),
        canonical_url,
        cukta_section_social_image(base_path, site, section),
    )
}

/// Vlacku metadata for a route whose search has not run yet. The description
/// restates the query and the search mode; the leading definition of the top
/// match, which only a search can supply, arrives with
/// [`build_vlacku_page_meta_from_result`].
#[requires(true)]
#[ensures(ret.image.is_none())]
fn build_vlacku_provisional_page_meta(base_path: &str, state: &VlackuWebState) -> PageMeta {
    build_vlacku_page_meta_with_description(base_path, state, None)
}

/// Vlacku metadata carrying the leading definition of the top match, taken from
/// a search the caller has already run.
#[requires(true)]
#[ensures(ret.image.is_none())]
pub fn build_vlacku_page_meta_from_result(base_path: &str, result: &VlackuWebResult) -> PageMeta {
    build_vlacku_page_meta_with_description(
        base_path,
        &result.state,
        vlacku_result_metadata_description(result),
    )
}

/// Only an exact lookup names the one entry the reader asked for: a sound
/// search ranks approximations and a meaning search carries no dictionary cards
/// at all, so neither describes its page by a first card.
#[requires(true)]
#[ensures(true)]
fn vlacku_result_metadata_description(result: &VlackuWebResult) -> Option<String> {
    match result.state.mode {
        VlackuWebMode::Word | VlackuWebMode::Rafsi => {}
        VlackuWebMode::Meaning | VlackuWebMode::Sound => return None,
    }
    vlacku_definition_metadata_description(&result.cards.first()?.definition_source)
}

/// `exact_description` describes the top match where the caller knows it;
/// without it the query and the search mode are the whole description.
#[requires(true)]
#[ensures(ret.image.is_none())]
fn build_vlacku_page_meta_with_description(
    base_path: &str,
    state: &VlackuWebState,
    exact_description: Option<String>,
) -> PageMeta {
    let state = normalize_vlacku_state(state);
    let query = state.query.as_str();
    page_meta(
        if query.is_empty() {
            "jbotci vlacku".to_owned()
        } else {
            format!("{query} - jbotci vlacku")
        },
        if query.is_empty() {
            "Browse the embedded dictionary and Lensisku import metadata.".to_owned()
        } else if let Some(description) = exact_description {
            description
        } else {
            match state.mode {
                VlackuWebMode::Meaning => format!("Meaning search for “{query}”."),
                VlackuWebMode::Word => format!("Exact lookup for “{query}”."),
                VlackuWebMode::Rafsi => format!("Rafsi search for “{query}”."),
                VlackuWebMode::Sound => format!("Sound search for “{query}”."),
            }
        },
        vlacku_web_url(base_path, &state),
        None,
    )
}

/// Gimfi'i metadata for a route whose candidates have not been generated yet.
/// The winning candidate is what a generation run contributes to the title and
/// the description, so both stay at their defaults until
/// [`build_gimfihi_page_meta_from_output`] receives real output.
#[requires(true)]
#[ensures(ret.image.is_none())]
fn build_gimfihi_provisional_page_meta(base_path: &str, state: &GimfihiWebState) -> PageMeta {
    page_meta(
        "jbotci gimfi'i".to_owned(),
        gimfihi_default_metadata_description(state.scorer),
        gimfihi_web_url(base_path, state),
        None,
    )
}

#[requires(true)]
#[ensures(!ret.title.is_empty())]
pub fn build_gimfihi_page_meta_from_output(
    base_path: &str,
    state: &GimfihiWebState,
    output: &GimfihiOutput,
) -> PageMeta {
    let Some(candidate) = output.highlighted_word.as_ref().or(output.winner.as_ref()) else {
        return build_gimfihi_provisional_page_meta(base_path, state);
    };
    page_meta(
        format!("{candidate} - jbotci gimfi'i"),
        gimfihi_metadata_description(candidate, &output.resolved_sources, state.scorer),
        gimfihi_web_url(base_path, state),
        None,
    )
}

#[requires(!candidate.is_empty())]
#[ensures(ret.starts_with(candidate))]
fn gimfihi_metadata_description(
    candidate: &str,
    sources: &[ResolvedSource],
    scorer: GimfihiScorer,
) -> String {
    let sources = sources
        .iter()
        .map(|source| match &source.ipa {
            Some(ipa) => format!("{}:[{ipa}] ×{}", source.language, source.weight),
            None => format!("{}:{} ×{}", source.language, source.word, source.weight),
        })
        .collect::<Vec<_>>()
        .join(" + ");
    let description = format!("{candidate} = {sources}");
    match scorer {
        GimfihiScorer::Classic => description,
        GimfihiScorer::Phonetic => format!("{description} (phonetic scoring)"),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn gimfihi_default_metadata_description(scorer: GimfihiScorer) -> String {
    match scorer {
        GimfihiScorer::Classic => {
            "Compose candidate gismu from Lojbanized source words.".to_owned()
        }
        GimfihiScorer::Phonetic => {
            "Compose candidate gismu from Lojbanized source words using phonetic scoring."
                .to_owned()
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn vlacku_definition_metadata_description(definition_source: &str) -> Option<String> {
    let place_map = DefinitionPlaceMap::from_definition(definition_source);
    let definition = definition_source
        .lines()
        .map(str::trim)
        .find(|line| !line.is_empty())?;
    let formatted =
        format_definition_line_with_indexed_places(definition, &place_map, GlyphStyle::Unicode);
    let visible = inline_plain_text(&parse_vlacku_inline_text(
        jbotci_dictionary_data::english(),
        &formatted,
    ));
    Some(truncate_preview(visible.trim(), 300)).filter(|description| !description.is_empty())
}

#[requires(true)]
#[ensures(true)]
fn cukta_section_social_image(
    base_path: &str,
    site: &jbotci_cll::CllSite,
    section: &jbotci_cll::CllSection,
) -> Option<SocialImage> {
    let chapter = site
        .chapters
        .iter()
        .find(|chapter| chapter.chapter_id == section.chapter_id)?;
    if !chapter
        .root_section_ids
        .first()
        .is_some_and(|first_section_id| first_section_id == &section.section_id)
    {
        return None;
    }
    first_social_image_from_blocks(base_path, site, &chapter.prelude_blocks)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn cll_section_chapter_display_title(
    site: &jbotci_cll::CllSite,
    section: &jbotci_cll::CllSection,
) -> String {
    let chapter_title = cll_section_chapter_title(site, &section.section_id);
    // Appendices are designated by title alone, so their page title is the
    // appendix title with no "Chapter N" prefix to attach it to.
    match (section.division.chapter_number(), chapter_title) {
        (Some(number), Some(chapter_title)) => format!("Chapter {number}. {chapter_title}"),
        (Some(number), None) => format!("Chapter {number}"),
        (None, Some(chapter_title)) => chapter_title,
        (None, None) => section.title.clone(),
    }
}

#[requires(true)]
#[ensures(true)]
fn first_social_image_from_blocks(
    base_path: &str,
    site: &jbotci_cll::CllSite,
    blocks: &[CllBlock],
) -> Option<SocialImage> {
    for block in blocks {
        match block {
            CllBlock::Media { src, .. } => return social_image_for_cll_media(base_path, src),
            CllBlock::List { items, .. } => {
                for item in items {
                    if let Some(image) = first_social_image_from_blocks(base_path, site, item) {
                        return Some(image);
                    }
                }
            }
            CllBlock::Example { example_id } => {
                let Some(example) = jbotci_cll::cll_lookup_example(site, example_id) else {
                    continue;
                };
                if let Some(image) =
                    first_social_image_from_blocks(base_path, site, &example.blocks)
                {
                    return Some(image);
                }
            }
            CllBlock::Table {
                header_rows,
                body_rows,
                ..
            } => {
                for cell in header_rows.iter().chain(body_rows.iter()).flatten() {
                    if let Some(image) =
                        first_social_image_from_blocks(base_path, site, &cell.blocks)
                    {
                        return Some(image);
                    }
                }
            }
            CllBlock::VariableList { entries, .. } => {
                for entry in entries {
                    if let Some(image) =
                        first_social_image_from_blocks(base_path, site, &entry.blocks)
                    {
                        return Some(image);
                    }
                }
            }
            CllBlock::BlockQuote { blocks, .. } | CllBlock::Rule { body: blocks, .. } => {
                if let Some(image) = first_social_image_from_blocks(base_path, site, blocks) {
                    return Some(image);
                }
            }
            _ => {}
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn social_image_for_cll_media(base_path: &str, src: &str) -> Option<SocialImage> {
    let file_name = src
        .trim_start_matches("assets/media/")
        .trim_start_matches("media/")
        .trim_start_matches("assets/cll/media/")
        .trim_start_matches("cll/media/");
    let (width, height) = cll_media_dimensions(file_name)?;
    Some(social_image(
        prefixed_web_path(base_path, &format!("/assets/cll/media/{file_name}")),
        width,
        height,
    ))
}

#[requires(true)]
#[ensures(true)]
fn cll_media_dimensions(file_name: &str) -> Option<(usize, usize)> {
    match file_name {
        "chapter-2-diagram.svg.png" => Some((1200, 576)),
        "chapter-about.png" => Some((1388, 1202)),
        "chapter-abstractions.png" => Some((966, 947)),
        "chapter-anaphoric-cmavo.png" => Some((1450, 1155)),
        "chapter-attitudinals.png" => Some((791, 1152)),
        "chapter-catalogue.png" => Some((791, 728)),
        "chapter-connectives.png" => Some((1001, 769)),
        "chapter-grammars.png" => Some((704, 1169)),
        "chapter-letterals.png" => Some((1407, 596)),
        "chapter-lujvo.png" => Some((1472, 1380)),
        "chapter-mekso.png" => Some((1266, 1180)),
        "chapter-morphology.png" => Some((1402, 1514)),
        "chapter-negation.png" => Some((1428, 1305)),
        "chapter-phonology.png" => Some((755, 1326)),
        "chapter-quantifiers.png" => Some((1150, 1144)),
        "chapter-relative-clauses.png" => Some((1150, 997)),
        "chapter-selbri.png" => Some((1086, 1176)),
        "chapter-structure.png" => Some((707, 1234)),
        "chapter-sumti.png" => Some((1256, 1163)),
        "chapter-sumti-tcita.png" => Some((1036, 1092)),
        "chapter-tenses.png" => Some((1327, 1173)),
        "chapter-tour.png" => Some((1314, 1390)),
        "logo.png" => Some((200, 133)),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
pub fn normalize_gentufa_state(state: &GentufaWebState) -> GentufaWebState {
    GentufaWebState {
        text: state.text.trim().to_owned(),
        dialect: state
            .dialect
            .as_deref()
            .map(str::trim)
            .filter(|dialect| !dialect.is_empty())
            .map(str::to_owned),
        view_mode: state.view_mode,
        output: state.output,
        show_elided: state.show_elided,
        show_glosses: state.show_glosses,
        show_compounds: state.show_compounds,
    }
}

/// Reads the route's state exactly as the URL carries it. Text the reader
/// typed (source text, dialect) is preserved verbatim, including surrounding
/// whitespace and an explicitly empty optional field, so a link opens on the
/// state it was made from. Canonicalizing that text for analysis, search or
/// page metadata is [`normalize_gentufa_state`]'s job, applied where the
/// value is used rather than where it is transported.
#[requires(true)]
#[ensures(true)]
pub fn parse_gentufa_web_route(_path: &str, query: &str) -> GentufaWebState {
    let mut state = GentufaWebState::default();
    let mut legacy_ipa = false;
    let mut explicit_output = false;
    for (key, value) in parse_query_pairs(query) {
        match key.as_str() {
            "text" => state.text = value,
            "dialect" => state.dialect = Some(value),
            "view" => {
                let value = value.trim();
                if value.eq_ignore_ascii_case("ipa") {
                    legacy_ipa = true;
                } else if let Some(view_mode) = parse_gentufa_view_mode(value) {
                    state.view_mode = view_mode;
                    legacy_ipa = false;
                }
            }
            "output" => {
                if let Some(output) = parse_gentufa_text_output(&value) {
                    state.output = output;
                    explicit_output = true;
                }
            }
            "glosses" => state.show_glosses = parse_query_bool(&value, false),
            "elided" => state.show_elided = parse_query_bool(&value, false),
            "compounds" => state.show_compounds = parse_query_bool(&value, true),
            _ => {}
        }
    }
    if legacy_ipa && !explicit_output {
        state.view_mode = GentufaWebViewMode::Blocks;
        state.output = GentufaTextOutput::Ipa;
    }
    state
}

#[requires(true)]
#[ensures(ret.starts_with(base_path) || base_path.is_empty())]
pub fn gentufa_web_url(base_path: &str, state: &GentufaWebState) -> String {
    let mut pairs = Vec::new();
    if !state.text.is_empty() {
        pairs.push(("text".to_owned(), state.text.clone()));
    }
    if let Some(dialect) = state.dialect.as_ref() {
        pairs.push(("dialect".to_owned(), dialect.clone()));
    }
    if state.view_mode != GentufaWebViewMode::Blocks {
        pairs.push((
            "view".to_owned(),
            gentufa_view_mode_query_value(state.view_mode).to_owned(),
        ));
    }
    if state.output != GentufaTextOutput::Groups {
        pairs.push(("output".to_owned(), state.output.query_value().to_owned()));
    }
    if state.show_glosses {
        pairs.push(("glosses".to_owned(), "true".to_owned()));
    }
    if state.show_elided {
        pairs.push(("elided".to_owned(), "true".to_owned()));
    }
    if !state.show_compounds {
        pairs.push(("compounds".to_owned(), "false".to_owned()));
    }
    let path = prefixed_web_path(base_path, "/gentufa");
    if pairs.is_empty() {
        path
    } else {
        format!(
            "{path}?{}",
            pairs
                .iter()
                .map(|(key, value)| format!("{key}={}", percent_encode(value)))
                .collect::<Vec<_>>()
                .join("&")
        )
    }
}

#[requires(true)]
#[ensures(true)]
pub fn normalize_cukta_state(state: &CuktaWebState) -> CuktaWebState {
    match &state.view {
        CuktaWebView::Section { reference } => CuktaWebState {
            view: CuktaWebView::Section {
                reference: if reference.trim().is_empty() {
                    DEFAULT_CUKTA_SECTION_ID.to_owned()
                } else {
                    reference.trim().to_owned()
                },
            },
        },
        CuktaWebView::Index => CuktaWebState {
            view: CuktaWebView::Index,
        },
        CuktaWebView::Search(search) => CuktaWebState {
            view: CuktaWebView::Search(CuktaWebSearchState {
                mode: search.mode,
                query: normalize_cukta_search_query(search.mode, &search.query),
                count: search.count.clamp(1, CUKTA_WEB_MAX_COUNT),
                targets: normalize_cukta_targets(&search.targets),
            }),
        },
    }
}

/// Reads the route's state exactly as the URL carries it; see
/// [`parse_gentufa_web_route`] for why transport preserves and
/// [`normalize_cukta_state`] canonicalizes.
#[requires(true)]
#[ensures(true)]
pub fn parse_cukta_web_route(path: &str, query: &str) -> CuktaWebState {
    let logical = path.trim_start_matches('/').trim_end_matches('/');
    let mut state = if logical == "cukta" || logical.is_empty() {
        CuktaWebState::default()
    } else if logical == "cukta/index" {
        CuktaWebState {
            view: CuktaWebView::Index,
        }
    } else if logical == "cukta/search" {
        CuktaWebState {
            view: CuktaWebView::Search(CuktaWebSearchState::default()),
        }
    } else if let Some(reference) = logical.strip_prefix("cukta/section/") {
        CuktaWebState {
            view: CuktaWebView::Section {
                reference: percent_decode(reference),
            },
        }
    } else {
        CuktaWebState::default()
    };
    if let CuktaWebView::Search(search) = &mut state.view {
        let mut target_seen = false;
        for (key, value) in parse_query_pairs(query) {
            match key.as_str() {
                "mode" => {
                    if let Some(mode) = parse_cukta_mode(&value) {
                        search.mode = mode;
                    }
                }
                "q" | "query" => search.query = value,
                "count" => {
                    if let Ok(count) = value.parse::<usize>() {
                        search.count = count;
                    }
                }
                "target" | "searchFor" | "search-for" => {
                    if !target_seen {
                        search.targets.clear();
                        target_seen = true;
                    }
                    search
                        .targets
                        .extend(parse_cukta_target_query_values(&value));
                }
                _ => {}
            }
        }
    }
    state
}

#[requires(true)]
#[ensures(ret.starts_with(base_path) || base_path.is_empty())]
pub fn cukta_web_url(base_path: &str, state: &CuktaWebState) -> String {
    let prefix = base_path.trim_end_matches('/');
    match state.view.clone() {
        CuktaWebView::Section { reference } => {
            // A section route names a section: a state with no reference has
            // no URL shape of its own and uses the book's entry section.
            let reference = if reference.trim().is_empty() {
                DEFAULT_CUKTA_SECTION_ID.to_owned()
            } else {
                reference
            };
            format!("{prefix}/cukta/section/{}", percent_encode(&reference))
        }
        CuktaWebView::Index => format!("{prefix}/cukta/index"),
        CuktaWebView::Search(search) => {
            let mut pairs = Vec::new();
            if search.mode != CuktaWebMode::Meaning {
                pairs.push((
                    "mode".to_owned(),
                    cukta_mode_query_value(search.mode).to_owned(),
                ));
            }
            if !search.query.is_empty() {
                pairs.push(("q".to_owned(), search.query.clone()));
            }
            if search.count != CUKTA_WEB_DEFAULT_COUNT {
                pairs.push(("count".to_owned(), search.count.to_string()));
            }
            for target in non_default_cukta_targets(&search.targets) {
                pairs.push(("target".to_owned(), target.as_str().to_owned()));
            }
            if pairs.is_empty() {
                format!("{prefix}/cukta/search")
            } else {
                format!(
                    "{prefix}/cukta/search?{}",
                    pairs
                        .iter()
                        .map(|(key, value)| format!("{key}={}", percent_encode(value)))
                        .collect::<Vec<_>>()
                        .join("&")
                )
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub fn toggle_cukta_target_selection(
    current: &[CuktaSearchTarget],
    value: &str,
) -> Vec<CuktaSearchTarget> {
    let mut targets = normalize_cukta_targets(current);
    let Some(target) = parse_cukta_target(value) else {
        return targets;
    };
    if targets.iter().any(|current| *current == target) {
        if targets.len() > 1 {
            targets.retain(|current| *current != target);
        }
    } else {
        targets.push(target);
        targets = normalize_cukta_targets(&targets);
    }
    targets
}

#[requires(true)]
#[ensures(true)]
fn build_cukta_toc(
    site: &jbotci_cll::CllSite,
    base_path: &str,
    current_section_id: Option<&str>,
) -> Vec<CuktaTocNode> {
    site.chapters
        .iter()
        .map(|chapter| {
            let children = chapter
                .root_section_ids
                .iter()
                .filter_map(|section_id| {
                    build_cukta_toc_section(site, base_path, current_section_id, section_id)
                })
                .collect::<Vec<_>>();
            let href = children
                .first()
                .map(|node| node.href.clone())
                .unwrap_or_else(|| format!("{}/cukta/index", base_path.trim_end_matches('/')));
            CuktaTocNode {
                node_id: chapter.chapter_id.clone(),
                number_label: chapter
                    .division
                    .chapter_number()
                    .map(|number| number.to_string()),
                label: chapter.chapter_title.clone(),
                href,
                active: children.iter().any(|child| child.active),
                section_id: None,
                current: false,
                children,
            }
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn build_cukta_toc_section(
    site: &jbotci_cll::CllSite,
    base_path: &str,
    current_section_id: Option<&str>,
    section_id: &str,
) -> Option<CuktaTocNode> {
    let section = cll_lookup_section(site, section_id)?;
    let children = section
        .child_section_ids
        .iter()
        .filter_map(|child_id| {
            build_cukta_toc_section(site, base_path, current_section_id, child_id)
        })
        .collect::<Vec<_>>();
    let current = current_section_id == Some(section.section_id.as_str());
    Some(CuktaTocNode {
        node_id: section.section_id.clone(),
        number_label: section.number.map(|number| number.to_string()),
        label: section.title.clone(),
        href: cukta_section_href(base_path, &section.section_id),
        active: current || children.iter().any(|child| child.active),
        section_id: Some(section.section_id.clone()),
        current,
        children,
    })
}

/// The lines of the index page. An entry that a `see` entry links to
/// carries the id of that link.
#[requires(true)]
#[ensures(ret.len() == cll_index_entries(site).len())]
fn build_cukta_index_entries(site: &jbotci_cll::CllSite, base_path: &str) -> Vec<CuktaIndexEntry> {
    let entries = cll_index_entries(site);
    let see_targets = entries
        .iter()
        .filter_map(|entry| match entry.as_data() {
            data!(CllIndexEntry::See { target, .. }) => cll_index_see_position(site, target),
            data!(CllIndexEntry::Located { .. }) => None,
        })
        .collect::<std::collections::BTreeSet<_>>();
    entries
        .iter()
        .enumerate()
        .map(|(position, entry)| {
            let target = match entry.as_data() {
                data!(CllIndexEntry::Located { section_ids, .. }) => {
                    new!(CuktaIndexTarget::References {
                        references: section_ids
                            .iter()
                            .filter_map(|section_id| {
                                build_cukta_section_link(site, base_path, section_id)
                            })
                            .collect(),
                    })
                }
                data!(CllIndexEntry::See { target, .. }) => new!(CuktaIndexTarget::See {
                    path: target.clone(),
                    href: cll_index_see_position(site, target)
                        .map(|position| format!("#{}", cll_index_entry_id(position))),
                }),
            };
            new!(CuktaIndexEntry {
                anchor_id: see_targets
                    .contains(&position)
                    .then(|| cll_index_entry_id(position)),
                path: entry.path().clone(),
                target,
            })
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn build_cukta_section_link(
    site: &jbotci_cll::CllSite,
    base_path: &str,
    section_id: &str,
) -> Option<CuktaSectionLink> {
    let section = cll_lookup_section(site, section_id)?;
    Some(CuktaSectionLink {
        label: format_section_display_title(section),
        href: cukta_section_href(base_path, &section.section_id),
    })
}

#[requires(!section_id.is_empty())]
#[ensures(ret.contains(section_id))]
fn cukta_section_href(base_path: &str, section_id: &str) -> String {
    format!(
        "{}/cukta/section/{}",
        base_path.trim_end_matches('/'),
        percent_encode(section_id)
    )
}

#[requires(true)]
#[ensures(true)]
fn cukta_chunk_href(base_path: &str, chunk: &jbotci_cll::CllSearchChunk) -> String {
    let relative = cll_search_chunk_href(chunk);
    let relative = relative
        .strip_prefix("section/")
        .map(|section| format!("cukta/section/{section}"))
        .unwrap_or(relative);
    format!("{}/{}", base_path.trim_end_matches('/'), relative)
}

#[requires(true)]
#[ensures(true)]
fn cukta_mode_options(selected: CuktaWebMode) -> Vec<CuktaModeOption> {
    vec![
        CuktaModeOption {
            value: "smuni".to_owned(),
            label: "meaning".to_owned(),
            selected: selected == CuktaWebMode::Meaning,
            disabled: false,
        },
        CuktaModeOption {
            value: "valsi".to_owned(),
            label: "word".to_owned(),
            selected: selected == CuktaWebMode::Word,
            disabled: false,
        },
    ]
}

#[requires(true)]
#[ensures(true)]
fn cukta_target_options(selected_targets: &[CuktaSearchTarget]) -> Vec<CuktaTargetOption> {
    let selected = normalize_cukta_targets(selected_targets);
    [
        (CuktaSearchTarget::Section, "Sections"),
        (CuktaSearchTarget::Paragraph, "Paragraphs"),
        (CuktaSearchTarget::Example, "Examples"),
    ]
    .iter()
    .map(|(target, label)| CuktaTargetOption {
        value: target.as_str().to_owned(),
        label: (*label).to_owned(),
        selected: selected.iter().any(|selected| selected == target),
    })
    .collect()
}

#[requires(true)]
#[ensures(true)]
fn normalize_cukta_targets(raw_targets: &[CuktaSearchTarget]) -> Vec<CuktaSearchTarget> {
    let mut targets = Vec::new();
    for raw in raw_targets {
        if !targets.iter().any(|target| target == raw) {
            targets.push(*raw);
        }
    }
    if targets.is_empty() {
        default_cukta_target_values()
    } else {
        targets
    }
}

#[requires(true)]
#[ensures(true)]
fn non_default_cukta_targets(targets: &[CuktaSearchTarget]) -> Vec<CuktaSearchTarget> {
    let normalized = normalize_cukta_targets(targets);
    if normalized == default_cukta_target_values() {
        Vec::new()
    } else {
        normalized
    }
}

#[requires(true)]
#[ensures(true)]
fn default_cukta_target_values() -> Vec<CuktaSearchTarget> {
    vec![
        CuktaSearchTarget::Section,
        CuktaSearchTarget::Paragraph,
        CuktaSearchTarget::Example,
    ]
}

#[requires(true)]
#[ensures(true)]
fn parse_cukta_target(value: &str) -> Option<CuktaSearchTarget> {
    match value.trim().to_ascii_lowercase().as_str() {
        "section" | "sections" => Some(CuktaSearchTarget::Section),
        "paragraph" | "paragraphs" => Some(CuktaSearchTarget::Paragraph),
        "example" | "examples" => Some(CuktaSearchTarget::Example),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_cukta_target_query_values(value: &str) -> Vec<CuktaSearchTarget> {
    value.split(',').filter_map(parse_cukta_target).collect()
}

#[requires(true)]
#[ensures(true)]
fn cukta_target_filter(targets: &[CuktaSearchTarget]) -> CuktaTargetFilter {
    let normalized = normalize_cukta_targets(targets);
    CuktaTargetFilter {
        sections: normalized
            .iter()
            .any(|target| *target == CuktaSearchTarget::Section),
        paragraphs: normalized
            .iter()
            .any(|target| *target == CuktaSearchTarget::Paragraph),
        examples: normalized
            .iter()
            .any(|target| *target == CuktaSearchTarget::Example),
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_cukta_mode(value: &str) -> Option<CuktaWebMode> {
    match value.trim().to_ascii_lowercase().as_str() {
        "smuni" | "meaning" => Some(CuktaWebMode::Meaning),
        "valsi" | "word" => Some(CuktaWebMode::Word),
        _ => None,
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn cukta_mode_query_value(mode: CuktaWebMode) -> &'static str {
    match mode {
        CuktaWebMode::Meaning => "smuni",
        CuktaWebMode::Word => "valsi",
    }
}

#[requires(true)]
#[ensures(true)]
fn cukta_chunk_allowed(kind: CllSearchChunkKind, targets: CuktaTargetFilter) -> bool {
    match kind {
        CllSearchChunkKind::Section => targets.sections,
        CllSearchChunkKind::Paragraph => targets.paragraphs,
        CllSearchChunkKind::Example => targets.examples,
    }
}

#[requires(true)]
#[ensures(true)]
fn normalize_cukta_search_query(mode: CuktaWebMode, query: &str) -> String {
    match mode {
        CuktaWebMode::Meaning => query.trim().to_owned(),
        CuktaWebMode::Word => normalize_lojban_exact_query(query),
    }
}

#[requires(true)]
#[ensures(ret == query.trim())]
fn normalize_vlacku_search_query(query: &str) -> String {
    // Word identity depends on the written boundaries and stress. The search
    // retains lexical evidence before it creates a lookup key.
    query.trim().to_owned()
}

#[requires(true)]
#[ensures(true)]
fn normalize_lojban_exact_query(query: &str) -> String {
    let trimmed = query.trim();
    normalize_lojban_input_text(trimmed).unwrap_or_else(|| trimmed.to_owned())
}

#[requires(true)]
#[ensures(ret.count >= 1)]
#[ensures(ret.min_votes == state.min_votes)]
#[ensures(ret.query == state.query.trim())]
pub fn normalize_vlacku_state(state: &VlackuWebState) -> VlackuWebState {
    let mut word_types = Vec::new();
    for raw in &state.word_types {
        let normalized = grouped_word_type_filter_key(&normalize_word_type_filter(raw));
        if normalized == "brivla" {
            for child in vlacku_brivla_child_filter_values() {
                if !word_types.iter().any(|candidate| candidate == child) {
                    word_types.push((*child).to_owned());
                }
            }
        } else if !normalized.is_empty()
            && !word_types.iter().any(|candidate| candidate == &normalized)
        {
            word_types.push(normalized);
        }
    }
    VlackuWebState {
        min_votes: state.min_votes,
        mode: state.mode,
        query: normalize_vlacku_search_query(&state.query),
        count: state.count.clamp(1, VLACKU_WEB_MAX_COUNT),
        word_types,
    }
}

/// Reads the route's state exactly as the URL carries it; see
/// [`parse_gentufa_web_route`] for why transport preserves and
/// [`normalize_vlacku_state`] canonicalizes.
#[requires(true)]
#[ensures(true)]
pub fn parse_vlacku_web_route(path: &str, query: &str) -> VlackuWebState {
    let mut state = VlackuWebState::default();
    let path_without_slash = path.trim_start_matches('/');
    if let Some(path_word) = path_without_slash.strip_prefix("vlacku/") {
        state.mode = VlackuWebMode::Word;
        state.query = percent_decode(path_word);
    }
    for (key, value) in parse_query_pairs(query) {
        match key.as_str() {
            "mode" => {
                if let Some(mode) = parse_vlacku_mode(&value) {
                    state.mode = mode;
                }
            }
            "q" | "query" => state.query = value,
            "count" => {
                if let Ok(count) = value.parse::<usize>() {
                    state.count = count;
                }
            }
            "minVotes" | "min-votes" | "min_votes" => {
                state.min_votes = VlackuVoteFilter::from_url_value(&value)
            }
            "wordType" | "word-type" | "word_type" => state.word_types.push(value),
            _ => {}
        }
    }
    state
}

/// Whether `state` is the unfiltered word page of `word`.
///
/// The page is word mode, with the default result count, no word-type filter,
/// and the default vote filter. A pattern query is a search, as in
/// `cards_for_valsi`. When `LookupKey::from_typed` gives the stored key of
/// `word`, an exact query matches. A query that the typed rule rejects
/// matches only the same written word.
#[requires(true)]
#[ensures(!ret || (
    state.mode == VlackuWebMode::Word
        && state.count == VLACKU_WEB_DEFAULT_COUNT
        && state.word_types.is_empty()
        && state.min_votes == VlackuVoteFilter::default()
        && !state.query.is_empty()
))]
#[expensive_ensures(!ret || !state.query.trim().is_empty())]
#[expensive_ensures(!ret || !jbotci_search::vlacku::vlacku_exact_query_is_pattern(state.query.trim()))]
pub fn vlacku_state_is_unfiltered_word_page(state: &VlackuWebState, word: &str) -> bool {
    if state.mode != VlackuWebMode::Word
        || state.count != VLACKU_WEB_DEFAULT_COUNT
        || !state.word_types.is_empty()
        || state.min_votes != VlackuVoteFilter::default()
    {
        return false;
    }
    let query = state.query.trim();
    if query.is_empty() || jbotci_search::vlacku::vlacku_exact_query_is_pattern(query) {
        return false;
    }
    match jbotci_dictionary::LookupKey::from_typed(query) {
        Ok(query_key) => query_key == jbotci_dictionary::LookupKey::from_stored(word),
        Err(_) => query == word.trim(),
    }
}

#[requires(true)]
#[ensures(true)]
fn is_gimfihi_route_logical(logical: &str) -> bool {
    let decoded = percent_decode(logical);
    matches!(logical, "gimfihi" | "gimfi'i" | "gimfi%27i")
        || matches!(decoded.as_str(), "gimfihi" | "gimfi'i")
}

/// Reads the route's state exactly as the URL carries it; see
/// [`parse_gentufa_web_route`] for why transport preserves and
/// [`normalize_gimfihi_state`] canonicalizes (including filling a preset's
/// source rows when none were given).
#[requires(true)]
#[ensures(true)]
pub fn parse_gimfihi_web_route(_path: &str, query: &str) -> GimfihiWebState {
    let mut state = GimfihiWebState::default();
    state.sources.clear();
    state.shapes.clear();
    for (key, value) in parse_query_pairs(query) {
        match key.as_str() {
            "preset" => {
                state.preset = if value.trim().is_empty() {
                    None
                } else {
                    parse_preset(&value).ok()
                };
            }
            "scorer" if value == GimfihiScorer::Phonetic.as_str() => {
                state.scorer = GimfihiScorer::Phonetic;
            }
            "scorer" if value == GimfihiScorer::Classic.as_str() => {
                state.scorer = GimfihiScorer::Classic;
            }
            "source" => state.sources.push(gimfihi_web_source_from_record(&value)),
            "shape" => {
                if let Ok(shape) = parse_shape(&value) {
                    state.shapes.push(shape);
                }
            }
            "letters" => state.all_letters = value == "all",
            "all-letters" | "all_letters" => state.all_letters = parse_bool_query_value(&value),
            "check-collisions" | "check_collisions" => {
                if let Ok(scope) = parse_collision_scope(&value) {
                    state.check_collisions = scope;
                }
            }
            "show-collisions" | "show_collisions" => {
                state.show_collisions = parse_bool_query_value(&value);
            }
            "require-free-short-rafsi" | "require_free_short_rafsi" => {
                state.require_free_short_rafsi = parse_bool_query_value(&value);
            }
            "count" => {
                if let Ok(count) = value.parse::<usize>() {
                    state.count = count;
                }
            }
            "highlight" => state.highlight = non_empty_string(value),
            _ => {}
        }
    }
    state
}

/// Reads one `LANG[:WEIGHT]:WORD` record into the three values the form
/// holds, exactly as written. Only the first two colons separate: the word is
/// whatever follows, so a word containing colons survives the round trip that
/// [`gimfihi_web_source_query_value`] closes. Trimming, case folding and
/// weight validation belong to [`normalize_gimfihi_state`] and to source
/// resolution, not to transport.
#[requires(true)]
#[ensures(ret.word.is_empty() || value.ends_with(&ret.word))]
pub fn gimfihi_web_source_from_record(value: &str) -> GimfihiWebSource {
    match value.split_once(':') {
        Some((language, rest)) => match rest.split_once(':') {
            Some((weight, word)) => GimfihiWebSource {
                language: language.to_owned(),
                weight: (!weight.is_empty()).then(|| weight.to_owned()),
                word: word.to_owned(),
            },
            None => GimfihiWebSource {
                language: language.to_owned(),
                weight: None,
                word: rest.to_owned(),
            },
        },
        None => GimfihiWebSource {
            language: String::new(),
            weight: None,
            word: value.to_owned(),
        },
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_bool_query_value(value: &str) -> bool {
    matches!(value, "1" | "true" | "yes" | "on" | "all")
}

#[requires(true)]
#[ensures(true)]
fn non_empty_string(value: String) -> Option<String> {
    let trimmed = value.trim();
    if trimmed.is_empty() {
        None
    } else {
        Some(trimmed.to_owned())
    }
}

#[requires(true)]
#[ensures(ret.len()==preset.entries().len())]
pub fn gimfihi_sources_for_preset(preset: GimfihiPreset) -> Vec<GimfihiWebSource> {
    preset
        .entries()
        .iter()
        .map(|entry| GimfihiWebSource {
            language: entry.language.to_owned(),
            weight: None,
            word: String::new(),
        })
        .collect()
}

/// A bare preset opens with its empty rows in history. Keep omitted shapes omitted.
#[requires(true)]
#[ensures(ret.preset.is_none() || !ret.sources.is_empty())]
pub fn gimfihi_with_preset_rows(state: &GimfihiWebState) -> GimfihiWebState {
    let mut draft = state.clone();
    if draft.sources.is_empty()
        && let Some(preset) = draft.preset
    {
        draft.sources = gimfihi_sources_for_preset(preset);
    }
    draft
}

/// Only the editable copy needs an explicit selection for every visible shape.
#[requires(true)]
#[ensures(!ret.shapes.is_empty())]
pub fn gimfihi_draft(state: &GimfihiWebState) -> GimfihiWebState {
    let mut draft = gimfihi_with_preset_rows(state);
    draft.shapes = gimfihi_visible_shapes(&state.shapes);
    draft
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn gimfihi_visible_shapes(shapes: &[GismuShape]) -> Vec<GismuShape> {
    if shapes.is_empty() {
        default_shapes()
    } else {
        jbotci_gimfihi::unique_shapes(shapes)
    }
}

#[requires(true)]
#[ensures(!ret.shapes.is_empty())]
pub fn normalize_gimfihi_state(state: &GimfihiWebState) -> GimfihiWebState {
    let mut draft = gimfihi_draft(state);
    for source in &mut draft.sources {
        source.language = jbotci_gimfihi::normalize_language(&source.language);
        source.word = jbotci_gimfihi::normalize_source_word(&source.word);
        source.weight = gimfihi_web_source_weight_text(source).map(str::to_owned);
    }
    GimfihiWebState {
        preset: draft.preset,
        scorer: draft.scorer,
        sources: draft.sources,
        shapes: draft.shapes,
        all_letters: state.all_letters,
        check_collisions: state.check_collisions,
        show_collisions: state.show_collisions,
        require_free_short_rafsi: state.require_free_short_rafsi,
        count: state.count.clamp(1, GIMFIHI_WEB_MAX_COUNT),
        highlight: state
            .highlight
            .as_deref()
            .map(str::trim)
            .filter(|value| !value.is_empty())
            .map(str::to_ascii_lowercase),
    }
}

#[requires(true)]
#[ensures(ret.starts_with(base_path) || base_path.is_empty())]
pub fn vlacku_web_url(base_path: &str, state: &VlackuWebState) -> String {
    let prefix = base_path.trim_end_matches('/');
    if state.mode == VlackuWebMode::Word
        && !state.query.is_empty()
        && state.count == VLACKU_WEB_DEFAULT_COUNT
        && state.word_types.is_empty()
        && state.min_votes == VlackuVoteFilter::default()
    {
        return format!("{prefix}/vlacku/{}", percent_encode(&state.query));
    }
    let mut pairs = Vec::new();
    if state.mode != VlackuWebMode::Word {
        pairs.push((
            "mode".to_owned(),
            vlacku_mode_query_value(state.mode).to_owned(),
        ));
    }
    if !state.query.is_empty() {
        pairs.push(("q".to_owned(), state.query.clone()));
    }
    if state.count != VLACKU_WEB_DEFAULT_COUNT {
        pairs.push(("count".to_owned(), state.count.to_string()));
    }
    if state.min_votes != VlackuVoteFilter::default() {
        pairs.push((
            "minVotes".to_owned(),
            state
                .min_votes
                .as_search_min_votes()
                .map_or_else(|| "any".to_owned(), |votes| votes.to_string()),
        ));
    }
    for word_type in vlacku_url_word_type_values(&state.word_types) {
        pairs.push(("wordType".to_owned(), word_type));
    }
    if pairs.is_empty() {
        format!("{prefix}/vlacku")
    } else {
        format!(
            "{prefix}/vlacku?{}",
            pairs
                .iter()
                .map(|(key, value)| format!("{key}={}", percent_encode(value)))
                .collect::<Vec<_>>()
                .join("&")
        )
    }
}

#[requires(true)]
#[ensures(ret.starts_with(base_path) || base_path.is_empty())]
#[ensures({
    let query = ret.split_once('?').map(|(_, query)| query).unwrap_or("");
    let mut preset_pairs = query.split('&').filter(|pair| pair.starts_with("preset="));
    let first = preset_pairs.next();
    let spelling_matches = match state.preset {
        Some(preset) => first.is_some_and(|pair| {
            pair.strip_prefix("preset=")
                .is_some_and(|value| value == preset.as_str())
        }),
        None => first == Some("preset="),
    };
    spelling_matches && preset_pairs.next().is_none() && query.starts_with("preset=")
})]
pub fn gimfihi_web_url(base_path: &str, state: &GimfihiWebState) -> String {
    let prefix = base_path.trim_end_matches('/');
    let mut pairs = Vec::new();
    // An omitted preset is the 1995 default. An empty preset pair is the
    // custom choice, so every link carries exactly one leading preset pair.
    pairs.push((
        "preset".to_owned(),
        state
            .preset
            .map(|preset| preset.as_str().to_owned())
            .unwrap_or_default(),
    ));
    if state.scorer != GimfihiScorer::Classic {
        pairs.push(("scorer".to_owned(), state.scorer.as_str().to_owned()));
    }
    for source in &state.sources {
        pairs.push(("source".to_owned(), gimfihi_web_source_query_value(source)));
    }
    for shape in &state.shapes {
        pairs.push(("shape".to_owned(), shape.as_str().to_owned()));
    }
    pairs.push((
        "letters".to_owned(),
        if state.all_letters { "all" } else { "source" }.to_owned(),
    ));
    pairs.push((
        "check-collisions".to_owned(),
        state.check_collisions.as_str().to_owned(),
    ));
    pairs.push((
        "show-collisions".to_owned(),
        state.show_collisions.to_string(),
    ));
    pairs.push((
        "require-free-short-rafsi".to_owned(),
        state.require_free_short_rafsi.to_string(),
    ));
    pairs.push(("count".to_owned(), state.count.to_string()));
    if let Some(highlight) = &state.highlight {
        pairs.push(("highlight".to_owned(), highlight.clone()));
    }
    format!(
        "{prefix}/gimfihi?{}",
        pairs
            .iter()
            .map(|(key, value)| format!("{key}={}", percent_encode(value)))
            .collect::<Vec<_>>()
            .join("&")
    )
}

#[requires(true)]
#[ensures(true)]
fn gimfihi_web_source_query_value(source: &GimfihiWebSource) -> String {
    match &source.weight {
        Some(weight) => format!("{}:{}:{}", source.language, weight, source.word),
        None => format!("{}::{}", source.language, source.word),
    }
}

#[requires(true)]
#[ensures(true)]
pub fn build_vlacku_jvozba_output(
    mode: VlackuJvozbaMode,
    items: &[VlackuJvozbaItem],
) -> VlackuJvozbaOutput {
    if items.is_empty() {
        return VlackuJvozbaOutput::Empty;
    }
    if items.len() < 2 {
        return VlackuJvozbaOutput::NeedsMore;
    }
    let parsed_inputs = items
        .iter()
        .map(|item| match item.kind {
            VlackuJvozbaItemKind::Word => match item.entry_index {
                Some(entry_index) => JvozbaSourceInput::DictionaryWord {
                    entry_index,
                    word: item.value.clone(),
                },
                None => JvozbaSourceInput::Word(item.value.clone()),
            },
            VlackuJvozbaItemKind::FixedRafsi => JvozbaSourceInput::FixedRafsi(item.value.clone()),
        })
        .collect::<Vec<_>>();
    let result = build_best_jvozba_detailed(
        match mode {
            VlackuJvozbaMode::Lujvo => JvozbaMode::Lujvo,
            VlackuJvozbaMode::Cmevla => JvozbaMode::Cmevla,
        },
        jbotci_dictionary_data::english(),
        &parsed_inputs,
        &jbotci_interrupt::CancellationToken::never(),
    );
    match result {
        Ok(result) => VlackuJvozbaOutput::Success {
            word: result.word.clone(),
            segments: render_jvozba_segments(&result.segments),
        },
        Err(error) => VlackuJvozbaOutput::Error {
            message: error.to_string(),
        },
    }
}

#[requires(true)]
#[ensures(true)]
pub fn render_jvozba_segments(segments: &[JvozbaSegment]) -> Vec<VlackuJvozbaSegment> {
    let mut rendered = Vec::new();
    let mut rafsi_index = 0usize;
    for segment in segments {
        match segment.kind {
            JvozbaSegmentKind::Hyphen => rendered.push(VlackuJvozbaSegment {
                kind: VlackuJvozbaSegmentKind::Hyphen,
                text: segment.text.clone(),
                tone: VlackuJvozbaSegmentTone::Hyphen,
            }),
            JvozbaSegmentKind::Rafsi => {
                let tone = if rafsi_index % 2 == 0 {
                    VlackuJvozbaSegmentTone::RafsiA
                } else {
                    VlackuJvozbaSegmentTone::RafsiB
                };
                rendered.push(VlackuJvozbaSegment {
                    kind: VlackuJvozbaSegmentKind::Rafsi,
                    text: segment.text.clone(),
                    tone,
                });
                rafsi_index += 1;
            }
        }
    }
    rendered
}

#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn vlacku_mode_query_value(mode: VlackuWebMode) -> &'static str {
    match mode {
        VlackuWebMode::Word => "valsi",
        VlackuWebMode::Rafsi => "rafsi",
        VlackuWebMode::Sound => "sound",
        VlackuWebMode::Meaning => "smuni",
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_vlacku_mode(value: &str) -> Option<VlackuWebMode> {
    match value {
        "word" | "valsi" => Some(VlackuWebMode::Word),
        "rafsi" => Some(VlackuWebMode::Rafsi),
        "sound" => Some(VlackuWebMode::Sound),
        "meaning" | "smuni" => Some(VlackuWebMode::Meaning),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_gentufa_view_mode(value: &str) -> Option<GentufaWebViewMode> {
    match value.trim().to_ascii_lowercase().as_str() {
        "blocks" => Some(GentufaWebViewMode::Blocks),
        "tree" | "table" => Some(GentufaWebViewMode::Tree),
        _ => None,
    }
}

#[requires(true)]
#[expensive_ensures(ret.is_none_or(|output| output.query_value().eq_ignore_ascii_case(value.trim())))]
#[expensive_ensures(
    ret.is_some()
        == (value.trim().eq_ignore_ascii_case("groups")
            || value.trim().eq_ignore_ascii_case("plain")
            || value.trim().eq_ignore_ascii_case("mekso")
            || value.trim().eq_ignore_ascii_case("ipa"))
)]
fn parse_gentufa_text_output(value: &str) -> Option<GentufaTextOutput> {
    let trimmed = value.trim();
    if trimmed.eq_ignore_ascii_case("groups") {
        Some(GentufaTextOutput::Groups)
    } else if trimmed.eq_ignore_ascii_case("plain") {
        Some(GentufaTextOutput::Plain)
    } else if trimmed.eq_ignore_ascii_case("mekso") {
        Some(GentufaTextOutput::Mekso)
    } else if trimmed.eq_ignore_ascii_case("ipa") {
        Some(GentufaTextOutput::Ipa)
    } else {
        None
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn gentufa_view_mode_query_value(mode: GentufaWebViewMode) -> &'static str {
    match mode {
        GentufaWebViewMode::Blocks => "blocks",
        GentufaWebViewMode::Tree => "tree",
    }
}

#[requires(true)]
#[ensures(true)]
fn parse_query_bool(value: &str, default: bool) -> bool {
    match value.trim().to_ascii_lowercase().as_str() {
        "1" | "true" | "yes" | "on" => true,
        "0" | "false" | "no" | "off" => false,
        _ => default,
    }
}

#[requires(suffix.starts_with('/'))]
#[ensures(ret.starts_with('/'))]
fn prefixed_web_path(base_path: &str, suffix: &str) -> String {
    let prefix = base_path.trim_end_matches('/');
    if prefix.is_empty() {
        suffix.to_owned()
    } else {
        format!("{prefix}{suffix}")
    }
}

#[requires(true)]
#[ensures(true)]
fn base_path_from_canonical(canonical_url: &str) -> String {
    let path = canonical_url
        .split_once('?')
        .map_or(canonical_url, |(path, _)| path);
    ["/gentufa", "/cukta", "/vlacku", "/gimfihi", "/settings"]
        .iter()
        .find_map(|route| path.find(route).map(|index| path[..index].to_owned()))
        .unwrap_or_default()
}

#[requires(true)]
#[ensures(true)]
fn absolute_page_head_url(
    origin: Option<&str>,
    href: &str,
    scope: &jbotci_output::budget::TextScope,
) -> String {
    if href.starts_with('/') {
        if let Some(origin) = origin.filter(|value| !value.trim().is_empty()) {
            scope.format(format_args!("{}{}", origin.trim_end_matches('/'), href))
        } else {
            scope.copy(href)
        }
    } else {
        scope.copy(href)
    }
}

#[requires(!name.is_empty())]
#[ensures(scope.is_exceeded() || ret.contains("meta"))]
fn meta_tag(name: &str, content: &str, scope: &jbotci_output::budget::TextScope) -> String {
    meta_tag_with_extra(name, content, "", scope)
}

#[requires(!name.is_empty())]
#[ensures(scope.is_exceeded() || ret.starts_with("<meta ") && ret.contains(PAGE_HEAD_MARK_ATTRIBUTE))]
fn meta_tag_with_extra(
    name: &str,
    content: &str,
    extra_attributes: &str,
    scope: &jbotci_output::budget::TextScope,
) -> String {
    scope.format(format_args!(
        "<meta {PAGE_HEAD_MARK_ATTRIBUTE} name=\"{}\" content=\"{}\"{}>",
        escape_html_attr_in_scope(name, scope),
        escape_html_attr_in_scope(content, scope),
        extra_attributes
    ))
}

#[requires(!property.is_empty())]
#[ensures(scope.is_exceeded() || ret.starts_with("<meta ") && ret.contains(PAGE_HEAD_MARK_ATTRIBUTE))]
fn property_meta_tag(
    property: &str,
    content: &str,
    scope: &jbotci_output::budget::TextScope,
) -> String {
    scope.format(format_args!(
        "<meta {PAGE_HEAD_MARK_ATTRIBUTE} property=\"{}\" content=\"{}\">",
        escape_html_attr_in_scope(property, scope),
        escape_html_attr_in_scope(content, scope),
    ))
}

#[requires(!rel.is_empty())]
#[requires(scope.is_exceeded() || href.starts_with('/') || href.starts_with("http://") || href.starts_with("https://"))]
#[ensures(scope.is_exceeded() || ret.starts_with("<link ") && ret.contains(PAGE_HEAD_MARK_ATTRIBUTE))]
fn link_tag(rel: &str, href: &str, scope: &jbotci_output::budget::TextScope) -> String {
    scope.format(format_args!(
        "<link {PAGE_HEAD_MARK_ATTRIBUTE} rel=\"{}\" href=\"{}\">",
        escape_html_attr_in_scope(rel, scope),
        escape_html_attr_in_scope(href, scope),
    ))
}

#[requires(true)]
#[ensures(true)]
pub fn escape_html_text(input: &str) -> String {
    let mut output = String::new();
    for ch in input.chars() {
        match ch {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            _ => output.push(ch),
        }
    }
    output
}

#[requires(true)]
#[ensures(word.trim().is_empty() -> ret.is_none())]
pub fn dictionary_tooltip_for_word(base_path: &str, word: &str) -> Option<DictionaryTooltipCard> {
    dictionary_tooltip_search_card_for_word(word)
        .map(|card| dictionary_tooltip_card_from_search_card(base_path, card))
}

/// Build the tooltip for an entry selected from the dictionary results.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|card| card.entry_index == Some(entry_index)))]
pub fn dictionary_tooltip_for_entry(
    base_path: &str,
    entry_index: EntryIndex,
) -> Option<DictionaryTooltipCard> {
    let dictionary = jbotci_dictionary_data::english();
    let entry = dictionary.entry_for_index(entry_index)?;
    let card = dictionary_entry_card(dictionary, entry, Some(1.0), true);
    Some(dictionary_tooltip_card_from_search_card(base_path, card))
}

/// Build the tooltip for the best entry of a word that is already read. A word
/// with no entry has no tooltip.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|card| card.entry_index.is_some()))]
fn dictionary_tooltip_for_word_key(
    base_path: &str,
    key: &WordKey,
) -> Option<DictionaryTooltipCard> {
    let entry_index = jbotci_dictionary_data::english()
        .lookup_word_index(&LookupKey::from_stored(key.phonemes.as_str()))?;
    dictionary_tooltip_for_entry(base_path, entry_index)
}

/// Identify the English dictionary snapshot used by an entry index.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn vlacku_dictionary_snapshot_sha256() -> &'static str {
    jbotci_dictionary_data::english_metadata().sha256()
}

#[requires(true)]
#[ensures(true)]
fn dictionary_tooltip_search_card_for_word(word: &str) -> Option<VlackuCard> {
    let word = word.trim();
    if word.is_empty() {
        return None;
    }
    let output = run_vlacku_requests(
        jbotci_dictionary_data::english(),
        &[VlackuRequest::valsi(word)],
        &tooltip_vlacku_options(),
    )
    .expect("a caller with no deadline holds a token that stays clear");
    output.cards.into_iter().next()
}

#[requires(true)]
#[ensures(rafsi.trim().is_empty() -> ret.is_none())]
pub fn dictionary_tooltip_for_rafsi(base_path: &str, rafsi: &str) -> Option<DictionaryTooltipCard> {
    dictionary_tooltip_search_card_for_rafsi(rafsi)
        .map(|card| dictionary_tooltip_card_from_search_card(base_path, card))
}

#[requires(true)]
#[ensures(true)]
fn dictionary_tooltip_search_card_for_rafsi(rafsi: &str) -> Option<VlackuCard> {
    let rafsi = rafsi.trim();
    if rafsi.is_empty() {
        return None;
    }
    let output = run_vlacku_requests(
        jbotci_dictionary_data::english(),
        &[VlackuRequest::rafsi(rafsi)],
        &tooltip_vlacku_options(),
    )
    .expect("a caller with no deadline holds a token that stays clear");
    output.cards.into_iter().next()
}

#[requires(true)]
#[ensures(ret.count == 1)]
fn tooltip_vlacku_options() -> VlackuSearchOptions {
    VlackuSearchOptions::default().with_data(data! {
        count: 1,
        word_types: Vec::new(),
        min_votes: None,
        min_similarity: None,
        decompose_lujvo: true,
    })
}

#[requires(true)]
#[ensures(true)]
fn vlacku_search_word_type_filters(values: &[String]) -> Vec<WordTypeFilter> {
    let mut filters = Vec::new();
    for value in values {
        let Some(filter) = WordTypeFilter::parse(value) else {
            continue;
        };
        if !filters.contains(&filter) {
            filters.push(filter);
        }
    }
    filters
}

#[requires(true)]
#[ensures(true)]
fn dictionary_annotations_for_words(
    dictionary: &Dictionary<'_>,
    words: &[WordLike],
    base_path: &str,
) -> Vec<GentufaBlockAnnotation<DictionaryTooltipCard>> {
    dictionary_matches_for_word_likes(dictionary, words)
        .into_iter()
        .map(|parsed_match| dictionary_annotation_from_match(parsed_match, base_path))
        .collect()
}

/// Missing or recovered terminals are excluded before the global partition so an
/// inapplicable longer candidate cannot shadow an applicable shorter interval.
#[requires(true)]
#[ensures(true)]
fn compounds_for_projection<T, R>(
    source: &str,
    words: &[WordLike],
    layout: &jbotci_gentufa::GentufaBlocksLayout<T, R>,
) -> Vec<ParsedCompoundMatch> {
    let columns = compound_projection_columns(layout);
    let mut barriers = layout
        .blocks
        .iter()
        .filter(|block| block.role.is_error())
        .filter_map(|block| block.span)
        .map(|range| {
            new!(CompoundBarrier {
                byte_start: range.byte_start,
                byte_end: range.byte_end
            })
        })
        .collect::<Vec<_>>();
    let mut spans = Vec::new();
    for word in words {
        spans.clear();
        word.source_spans_into(&mut spans);
        for span in &spans {
            if !columns
                .get(&(span.byte_start, span.byte_end))
                .is_some_and(Option::is_some)
            {
                barriers.push(new!(CompoundBarrier {
                    byte_start: span.byte_start,
                    byte_end: span.byte_end
                }));
            }
        }
    }
    recognize_compounds(jbotci_dictionary_data::english(), words, source, &barriers)
}

#[requires(true)]
#[ensures(true)]
fn compound_projection_columns<T, R>(
    layout: &jbotci_gentufa::GentufaBlocksLayout<T, R>,
) -> BTreeMap<(usize, usize), Option<std::num::NonZeroUsize>> {
    let mut columns = BTreeMap::new();
    for block in layout
        .blocks
        .iter()
        .filter(|block| block.is_leaf && block.role.is_normal())
    {
        if let Some(range) = block.span {
            columns
                .entry((range.byte_start, range.byte_end))
                .and_modify(|column| *column = None)
                .or_insert(std::num::NonZeroUsize::new(block.col_span));
        }
    }
    columns
}

#[requires(true)]
#[ensures(ret.len() == matches.len())]
fn compound_specs<T, R>(
    matches: &[ParsedCompoundMatch],
    layout: &jbotci_gentufa::GentufaBlocksLayout<T, R>,
) -> Vec<GentufaCompoundSpec> {
    let columns = compound_projection_columns(layout);
    matches
        .iter()
        .map(|compound| {
            let kind = match compound.kind {
                ParsedCompoundKind::CmavoSequence => GentufaCompoundKind::CmavoSequence,
                ParsedCompoundKind::Zei => GentufaCompoundKind::Zei,
            };
            let members: Vec<_> = compound
                .members
                .iter()
                .enumerate()
                .map(|(index, span)| {
                    new!(GentufaCompoundMember {
                        range: web_range_from_source_span(span),
                        expectation: match kind {
                            GentufaCompoundKind::CmavoSequence =>
                                new!(jbotci_gentufa::GentufaCompoundExpectation::Cmavo {
                                    canonical: compound.components[index].clone()
                                }),
                            GentufaCompoundKind::Zei =>
                                new!(jbotci_gentufa::GentufaCompoundExpectation::ZeiMember),
                        },
                    })
                })
                .collect();
            let columns = members
                .iter()
                .map(|member| {
                    columns[&(member.range.byte_start, member.range.byte_end)]
                        .expect("recognition excluded ambiguous or missing columns")
                        .get()
                })
                .sum::<usize>();
            new!(GentufaCompoundSpec {
                kind,
                range: web_range_from_source_span(&compound.span),
                members,
                lookup_text: compound.lookup_text.clone(),
                columns: std::num::NonZeroUsize::new(columns)
                    .expect("recognized members have bare source columns")
            })
        })
        .collect()
}

#[cfg(test)]
#[invariant(*bare_recipient_block_steps < (usize::MAX / 2))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct WebCoreProjectionWorkCounts {
    pub bare_recipient_block_steps: usize,
    pub bracket_fragment_steps: usize,
    pub compound_annotation_steps: usize,
    pub elided_dictionary_lookups: usize,
}

#[cfg(test)]
impl WebCoreProjectionWorkCounts {
    #[requires(true)]
    #[ensures(ret.bare_recipient_block_steps == 0 && ret.bracket_fragment_steps == 0)]
    pub(crate) fn zero() -> Self {
        new!(WebCoreProjectionWorkCounts {
            bare_recipient_block_steps: 0,
            bracket_fragment_steps: 0,
            compound_annotation_steps: 0,
            elided_dictionary_lookups: 0,
        })
    }
}

#[cfg(test)]
thread_local! {
    static ACTIVE_WEB_CORE_WORK_COUNTS: std::cell::Cell<Option<WebCoreProjectionWorkCountsData>> =
        const { std::cell::Cell::new(None) };
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn measure_web_core_projection_work<R>(
    f: impl FnOnce() -> R,
) -> (R, WebCoreProjectionWorkCounts) {
    let prev = ACTIVE_WEB_CORE_WORK_COUNTS
        .with(|cell| cell.replace(Some(WebCoreProjectionWorkCounts::zero().into_data())));
    let result = f();
    let captured = ACTIVE_WEB_CORE_WORK_COUNTS
        .with(|cell| cell.replace(prev))
        .expect("work-count scope initialized");
    (result, WebCoreProjectionWorkCounts::from_data(captured))
}

#[requires(true)]
#[ensures(true)]
#[inline]
fn record_bare_recipient_block_steps(steps: usize) {
    #[cfg(test)]
    ACTIVE_WEB_CORE_WORK_COUNTS.with(|cell| {
        if let Some(mut counts) = cell.get() {
            counts.bare_recipient_block_steps += steps;
            cell.set(Some(counts));
        }
    });
    #[cfg(not(test))]
    let _ = steps;
}

#[requires(true)]
#[ensures(true)]
#[inline]
fn record_bracket_fragment_steps(steps: usize) {
    #[cfg(test)]
    ACTIVE_WEB_CORE_WORK_COUNTS.with(|cell| {
        if let Some(mut counts) = cell.get() {
            counts.bracket_fragment_steps += steps;
            cell.set(Some(counts));
        }
    });
    #[cfg(not(test))]
    let _ = steps;
}

#[requires(true)]
#[ensures(true)]
#[inline]
fn record_compound_annotation_steps(steps: usize) {
    #[cfg(test)]
    ACTIVE_WEB_CORE_WORK_COUNTS.with(|cell| {
        if let Some(mut counts) = cell.get() {
            counts.compound_annotation_steps += steps;
            cell.set(Some(counts));
        }
    });
    #[cfg(not(test))]
    let _ = steps;
}

#[requires(true)]
#[ensures(true)]
#[inline]
fn record_elided_dictionary_lookups(steps: usize) {
    #[cfg(test)]
    ACTIVE_WEB_CORE_WORK_COUNTS.with(|cell| {
        if let Some(mut counts) = cell.get() {
            counts.elided_dictionary_lookups += steps;
            cell.set(Some(counts));
        }
    });
    #[cfg(not(test))]
    let _ = steps;
}

#[requires(true)]
#[ensures(true)]
#[inline]
fn web_range_hash_key(r: WebSourceRange) -> (usize, usize, usize, usize) {
    (r.byte_start, r.byte_end, r.char_start, r.char_end)
}

#[requires(true)]
#[ensures(true)]
fn compound_projection_annotations(
    ordinary: &[GentufaBlockAnnotation<DictionaryTooltipCard>],
    matches: &[ParsedCompoundMatch],
    applied: &[AppliedGentufaCompound],
) -> Vec<GentufaBlockAnnotation<DictionaryTooltipCard>> {
    let mut absorbed_ranges: std::collections::HashSet<(usize, usize, usize, usize)> =
        std::collections::HashSet::new();
    for item in applied {
        record_compound_annotation_steps(1);
        absorbed_ranges.insert(web_range_hash_key(item.spec.range));
        for member in &item.spec.members {
            record_compound_annotation_steps(1);
            absorbed_ranges.insert(web_range_hash_key(member.range));
        }
    }
    let mut annotations: Vec<_> = ordinary
        .iter()
        .filter(|annotation| {
            record_compound_annotation_steps(1);
            let Some(ann_range) = annotation.range() else {
                return true;
            };
            !absorbed_ranges.contains(&web_range_hash_key(ann_range))
        })
        .cloned()
        .collect();
    let mut matches_by_key: HashMap<((usize, usize, usize, usize), &str), &ParsedCompoundMatch> =
        HashMap::with_capacity(matches.len());
    for item in matches {
        record_compound_annotation_steps(1);
        matches_by_key
            .entry((
                web_range_hash_key(web_range_from_source_span(&item.span)),
                item.lookup_text.as_str(),
            ))
            .or_insert(item);
    }
    for applied in applied {
        record_compound_annotation_steps(1);
        let compound = matches_by_key
            .get(&(
                web_range_hash_key(applied.spec.range),
                applied.spec.lookup_text.as_str(),
            ))
            .copied()
            .expect("applied spec belongs to this recognition result");
        let card = compound_cards(jbotci_dictionary_data::english(), compound)
            .into_iter()
            .next()
            .expect("attested compound has a real entry");
        let card = dictionary_tooltip_card_from_search_card("", card);
        annotations.push(GentufaBlockAnnotation {
            target: new!(jbotci_gentufa::GentufaAnnotationTarget::Block {
                block_id: applied.block_id.clone(),
                range: Some(applied.spec.range),
                text: None,
            }),
            glosses: card.glosses.clone(),
            definition: tooltip_definition_text(&card),
            tooltip: Some(card),
        });
    }
    annotations
}

/// The dictionary card and gloss of each elided leaf. The card comes from the
/// identity of the supplied word. The displayed text depends on the
/// orthography and the phoneme options, so it does not name an entry.
#[requires(true)]
#[expensive_requires(
    blocks
        .iter()
        .filter(|block| block.is_leaf && block.role.is_elided())
        .all(|block| block.word_key.is_some())
)]
#[ensures(ret.len() <= blocks.len())]
fn dictionary_annotations_for_elided_blocks(
    blocks: &[BareGentufaBlock],
    base_path: &str,
) -> Vec<GentufaBlockAnnotation<DictionaryTooltipCard>> {
    let mut tooltip_cache: HashMap<&WordKey, Option<DictionaryTooltipCard>> = HashMap::new();
    blocks
        .iter()
        .filter(|block| block.is_leaf && block.role.is_elided())
        .filter_map(|block| {
            let key = block.word_key.as_ref()?;
            let card = tooltip_cache
                .entry(key)
                .or_insert_with(|| {
                    record_elided_dictionary_lookups(1);
                    dictionary_tooltip_for_word_key(base_path, key)
                })
                .clone()?;
            Some(GentufaBlockAnnotation {
                target: new!(jbotci_gentufa::GentufaAnnotationTarget::Block {
                    block_id: block.block_id.clone(),
                    range: block.span,
                    text: Some(block.display_text.clone()),
                }),
                glosses: card.glosses.clone(),
                definition: tooltip_definition_text(&card),
                tooltip: Some(card),
            })
        })
        .collect()
}

#[requires(parsed_match.byte_start <= parsed_match.byte_end)]
#[requires(parsed_match.char_start <= parsed_match.char_end)]
#[ensures(ret.range().is_some_and(|range| range.byte_start == old(parsed_match.byte_start)))]
fn dictionary_annotation_from_match(
    parsed_match: ParsedWordDictionaryMatch,
    base_path: &str,
) -> GentufaBlockAnnotation<DictionaryTooltipCard> {
    let parsed_match = parsed_match.into_data();
    let first_card = parsed_match
        .cards
        .into_iter()
        .next()
        .map(|card| dictionary_tooltip_card_from_search_card(base_path, card));
    GentufaBlockAnnotation {
        target: {
            let range = new!(WebSourceRange {
                byte_start: parsed_match.byte_start,
                byte_end: parsed_match.byte_end,
                char_start: parsed_match.char_start,
                char_end: parsed_match.char_end,
            });
            match parsed_match.word_key {
                Some(key) => new!(jbotci_gentufa::GentufaAnnotationTarget::Word {
                    range,
                    key,
                    text: parsed_match.lookup_text,
                }),
                None => new!(jbotci_gentufa::GentufaAnnotationTarget::SourceRange {
                    range,
                    text: Some(parsed_match.lookup_text),
                }),
            }
        },
        glosses: first_card
            .as_ref()
            .map(|card| card.glosses.clone())
            .unwrap_or_default(),
        definition: first_card.as_ref().and_then(tooltip_definition_text),
        tooltip: first_card,
    }
}

#[requires(true)]
#[ensures(!ret.word.is_empty())]
fn dictionary_tooltip_card_from_search_card(
    base_path: &str,
    card: VlackuCard,
) -> DictionaryTooltipCard {
    let dictionary = jbotci_dictionary_data::english();
    let missing_lujvo = !card.known
        && card
            .word_type
            .as_deref()
            .is_some_and(|word_type| normalize_word_type_filter(word_type) == "lujvo");
    let mut seen_entries = Vec::new();
    let mut components = Vec::new();
    for source in card
        .decomposition
        .iter()
        .filter(|piece| missing_lujvo || piece.kind == VlackuCompositionPieceKind::FuivlaRafsi)
        .flat_map(|piece| &piece.sources)
    {
        if seen_entries.contains(&source.entry_index) {
            continue;
        }
        seen_entries.push(source.entry_index);
        let entry = dictionary
            .entry_for_index(source.entry_index)
            .expect("the source index belongs to the search dictionary");
        let component = dictionary_entry_card(dictionary, entry, Some(1.0), true);
        components.push(new!(DictionaryTooltipComponentCard {
            card: dictionary_tooltip_card_without_components(base_path, component),
        }));
    }
    dictionary_tooltip_card_without_components(base_path, card)
        .with_data(data! { components: components })
}

#[requires(true)]
#[ensures(ret.sources.len() == old(piece.sources.len()))]
fn web_composition_piece(
    base_path: &str,
    piece: jbotci_search::vlacku::VlackuCompositionPiece,
) -> VlackuCompositionPiece {
    let sources = piece
        .sources
        .into_iter()
        .map(|source| {
            let source = source.into_data();
            let word = source.word;
            let href = vlacku_web_url(
                base_path,
                &VlackuWebState {
                    min_votes: Default::default(),
                    mode: VlackuWebMode::Word,
                    query: word.clone(),
                    count: VLACKU_WEB_DEFAULT_COUNT,
                    word_types: Vec::new(),
                },
            );
            let is_surface = jbotci_morphology::canonical_text_eq(&piece.surface, &word);
            new!(VlackuCompositionSource {
                entry_index: Some(source.entry_index),
                word,
                href,
                is_surface
            })
        })
        .collect();
    VlackuCompositionPiece {
        kind: piece.kind,
        display_surface: piece.surface.clone(),
        surface: piece.surface,
        sources,
    }
}

#[requires(true)]
#[ensures(ret.components.is_empty())]
fn dictionary_tooltip_card_without_components(
    base_path: &str,
    card: VlackuCard,
) -> DictionaryTooltipCard {
    let card = card.into_data();
    let word_href = vlacku_web_url(
        base_path,
        &VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: card.word.clone(),
            count: VLACKU_WEB_DEFAULT_COUNT,
            word_types: Vec::new(),
        },
    );
    new!(DictionaryTooltipCard {
        entry_index: card.entry_index,
        word: card.word.clone(),
        known: card.known,
        invalid_lojban_word: card.invalid_lojban_word,
        display_word: card.word.clone(),
        href: word_href,
        word_type: card.word_type.clone(),
        word_type_key: card.word_type.as_deref().map(normalize_word_type_filter),
        selmaho: card.selmaho,
        ipa: (!card.invalid_lojban_word)
            .then(|| dictionary_word_ipa(&card.word))
            .flatten(),
        similarity: card
            .similarity
            .map(|similarity| format!("{:.0}%", similarity * 100.0)),
        votes: card
            .votes
            .map(|votes| VlackuVoteDisplay::Known(format_vote_display(votes, card.is_official)))
            .unwrap_or(VlackuVoteDisplay::Unknown),
        rafsi: card.rafsi,
        glosses: card.glosses,
        definition: parse_vlacku_inline_text(jbotci_dictionary_data::english(), &card.definition),
        notes: parse_vlacku_inline_text(jbotci_dictionary_data::english(), &card.notes),
        decomposition: card
            .decomposition
            .into_iter()
            .map(|piece| web_composition_piece(base_path, piece))
            .collect(),
        can_add_to_jvozba: dictionary_card_allows_jvozba(
            jbotci_dictionary_data::english(),
            card.entry_index,
            &card.word,
            card.invalid_lojban_word,
        ),
        components: Vec::new(),
    })
}

#[requires(true)]
#[ensures(true)]
fn reference_tooltip_for_lookup_word(
    base_path: &str,
    lookup_word: &str,
    highlighted_places: Vec<usize>,
    rows: Vec<ReferenceTooltipRow>,
) -> ReferenceTooltip {
    let highlighted_places = sorted_unique_places(highlighted_places);
    let raw_card = dictionary_tooltip_search_card_for_word(lookup_word);
    let dictionary = jbotci_dictionary_data::english();
    let (card, missing_word, definition, notes) = if let Some(raw_card) = raw_card {
        let place_map = DefinitionPlaceMap::from_definition(&raw_card.definition);
        let definition = parse_reference_tooltip_inline_text(
            dictionary,
            &raw_card.definition,
            &place_map,
            ReferenceTooltipTextKind::Definition,
            &highlighted_places,
        );
        let notes = parse_reference_tooltip_inline_text(
            dictionary,
            &raw_card.notes,
            &place_map,
            ReferenceTooltipTextKind::Notes,
            &highlighted_places,
        );
        (
            Some(dictionary_tooltip_card_from_search_card(
                base_path, raw_card,
            )),
            None,
            definition,
            notes,
        )
    } else {
        (
            None,
            (!lookup_word.is_empty()).then_some(lookup_word.to_owned()),
            Vec::new(),
            Vec::new(),
        )
    };
    new!(ReferenceTooltip {
        card,
        missing_word,
        highlighted_places,
        definition,
        notes,
        rows,
    })
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ReferenceTooltipTextKind {
    Definition,
    Notes,
}

#[requires(true)]
#[ensures(true)]
fn parse_reference_tooltip_inline_text(
    dictionary: &Dictionary<'_>,
    text: &str,
    place_map: &DefinitionPlaceMap,
    text_kind: ReferenceTooltipTextKind,
    highlighted_places: &[usize],
) -> Vec<ReferenceTooltipInline> {
    let mut output = Vec::new();
    let spans = match text_kind {
        ReferenceTooltipTextKind::Definition => {
            indexed_place_spans_for_definition_line(text, place_map, GlyphStyle::Unicode)
        }
        ReferenceTooltipTextKind::Notes => {
            indexed_place_spans_for_notes_line(text, place_map, GlyphStyle::Unicode)
        }
    };
    for span in spans {
        let span = span.into_data();
        if let Some(place) = span.place {
            output.push(new!(ReferenceTooltipInline::IndexedPlace {
                text: span.text,
                place,
                highlighted: highlighted_places.contains(&place),
            }));
        } else {
            output.extend(
                parse_vlacku_inline_text(dictionary, &span.text)
                    .into_iter()
                    .map(reference_tooltip_inline_from_vlacku_inline),
            );
        }
    }
    output
}

#[requires(true)]
#[ensures(true)]
fn reference_tooltip_inline_from_vlacku_inline(inline: VlackuInline) -> ReferenceTooltipInline {
    match inline.as_data() {
        data!(VlackuInline::Text(text)) => new!(ReferenceTooltipInline::Text(text.clone())),
        data!(VlackuInline::WordRef {
            label,
            href,
            can_add_to_jvozba,
        }) => new!(ReferenceTooltipInline::WordRef {
            label: label.clone(),
            href: href.clone(),
            can_add_to_jvozba: *can_add_to_jvozba,
        }),
        data!(VlackuInline::Math(math)) => new!(ReferenceTooltipInline::Math(math.clone())),
    }
}

#[requires(true)]
#[ensures(ret.len() <= old(places.len()))]
fn sorted_unique_places(mut places: Vec<usize>) -> Vec<usize> {
    places.sort_unstable();
    places.dedup();
    places
}

#[invariant(*prefix_min_len > 0 && *byte_end > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct EnclosingBucketEntry {
    byte_end: usize,
    prefix_min_len: usize,
    prefix_best_idx: usize,
}

/// 2D dominance Fenwick index over `(byte_start <= target.byte_start, byte_end >= target.byte_end)`
/// returning the smallest-`byte_range_len` enclosing block with earliest-block-index tie-breaking
/// in `O(log^2 B)` per query after one `O(B log B)` build.
#[invariant(buckets.len() == starts.len() + 1)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct EnclosingSpanIndex {
    starts: Vec<usize>,
    buckets: Vec<Vec<EnclosingBucketEntry>>,
}

impl EnclosingSpanIndex {
    #[requires(true)]
    #[ensures(ret.buckets.len() == ret.starts.len() + 1)]
    fn new(blocks: &[GentufaBlock]) -> Self {
        let mut starts: Vec<usize> = blocks
            .iter()
            .filter_map(|b| {
                b.span
                    .filter(|s| s.byte_start < s.byte_end)
                    .map(|s| s.byte_start)
            })
            .collect();
        starts.sort_unstable();
        starts.dedup();

        let m = starts.len();
        let mut raw_buckets: Vec<Vec<(usize, usize, usize)>> = vec![Vec::new(); m + 1];
        let mut build_steps = blocks.len();
        for (idx, block) in blocks.iter().enumerate() {
            let Some(s) = block.span else {
                continue;
            };
            if s.byte_start >= s.byte_end {
                continue;
            }
            let byte_len = s.byte_end - s.byte_start;
            let mut bit = starts
                .binary_search(&s.byte_start)
                .expect("start coordinate collected above")
                + 1;
            while bit <= m {
                build_steps += 1;
                raw_buckets[bit].push((s.byte_end, byte_len, idx));
                bit += bit & bit.wrapping_neg();
            }
        }
        record_bare_recipient_block_steps(build_steps);

        let buckets = raw_buckets
            .into_iter()
            .map(|mut raw| {
                raw.sort_unstable_by(|a, b| {
                    b.0.cmp(&a.0).then_with(|| (a.1, a.2).cmp(&(b.1, b.2)))
                });
                let mut best_len = usize::MAX;
                let mut best_idx = usize::MAX;
                raw.into_iter()
                    .map(|(byte_end, byte_len, idx)| {
                        if (byte_len, idx) < (best_len, best_idx) {
                            best_len = byte_len;
                            best_idx = idx;
                        }
                        new!(EnclosingBucketEntry {
                            byte_end,
                            prefix_min_len: best_len,
                            prefix_best_idx: best_idx,
                        })
                    })
                    .collect()
            })
            .collect();

        new!(EnclosingSpanIndex { starts, buckets })
    }

    #[requires(target.byte_start < target.byte_end)]
    #[ensures(true)]
    fn smallest_enclosing(&self, target: WebSourceRange) -> Option<usize> {
        let mut steps = 1usize;
        let mut bit = self.starts.partition_point(|&st| {
            steps += 1;
            st <= target.byte_start
        });
        let mut best: Option<(usize, usize)> = None;
        while bit > 0 {
            steps += 1;
            let bucket = &self.buckets[bit];
            let count = bucket.partition_point(|entry| {
                steps += 1;
                entry.byte_end >= target.byte_end
            });
            if count > 0 {
                let cand = (
                    bucket[count - 1].prefix_min_len,
                    bucket[count - 1].prefix_best_idx,
                );
                if best.is_none_or(|cur| cand < cur) {
                    best = Some(cand);
                }
            }
            bit &= bit - 1;
        }
        record_bare_recipient_block_steps(steps);
        best.map(|(_, idx)| idx)
    }
}

/// Indexed per-render lookup consuming bare leaf occurrences in emission order so repeated
/// same-range/same-text leaves (such as nested elided closers, outer VAU after quote expansion,
/// and dialect expansions) retain distinct colors and distinct tooltips, while leading spanless
/// fragments never match ranged targets (`design.md:151, 161, 202, 281`).
#[invariant(blocks_layout.blocks.len() == recipients.len())]
struct BareFragmentRecipientIndex<'a> {
    blocks_layout: &'a GentufaBlocksLayout,
    recipients: Vec<Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>>,
    leaf_queues: std::cell::RefCell<
        HashMap<
            Option<(usize, usize)>,
            HashMap<
                &'a str,
                std::collections::VecDeque<(
                    &'a GentufaBlock,
                    Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>,
                )>,
            >,
        >,
    >,
    minimal_container_queues: std::cell::RefCell<
        HashMap<
            (usize, usize),
            std::collections::VecDeque<(
                &'a GentufaBlock,
                Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>,
            )>,
        >,
    >,
    first_block_by_range: HashMap<(usize, usize), usize>,
    enclosing_spans: EnclosingSpanIndex,
}

impl<'a> BareFragmentRecipientIndex<'a> {
    #[requires(true)]
    #[ensures(ret.blocks_layout.blocks.len() == ret.recipients.len())]
    fn new(
        blocks_layout: &'a GentufaBlocksLayout,
        dictionary_annotations: &'a [GentufaBlockAnnotation<DictionaryTooltipCard>],
    ) -> Self {
        let recipients = block_annotation_recipients(&blocks_layout.blocks, dictionary_annotations);
        let mut first_block_by_range: HashMap<(usize, usize), usize> =
            HashMap::with_capacity(blocks_layout.blocks.len());
        for (idx, block) in blocks_layout.blocks.iter().enumerate() {
            if let Some(span) = block.span {
                first_block_by_range
                    .entry((span.byte_start, span.byte_end))
                    .or_insert(idx);
            }
        }
        let enclosing_spans = EnclosingSpanIndex::new(&blocks_layout.blocks);

        let mut ordered_leaves: Vec<(
            usize,
            usize,
            &'a GentufaBlock,
            Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>,
        )> = blocks_layout
            .blocks
            .iter()
            .enumerate()
            .zip(recipients.iter().copied())
            .filter_map(|((idx, block), recip)| {
                block.is_leaf.then_some((block.col, idx, block, recip))
            })
            .collect();
        ordered_leaves.sort_by_key(|&(col, idx, _, _)| (col, idx));

        let mut leaf_queues: HashMap<
            Option<(usize, usize)>,
            HashMap<
                &'a str,
                std::collections::VecDeque<(
                    &'a GentufaBlock,
                    Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>,
                )>,
            >,
        > = HashMap::new();
        for (_, _, block, recip) in ordered_leaves {
            let byte_range = block.span.map(|s| (s.byte_start, s.byte_end));
            leaf_queues
                .entry(byte_range)
                .or_default()
                .entry(block.display_text.as_str())
                .or_default()
                .push_back((block, recip));
        }

        // Minimal non-leaf containers at a nonzero byte range `r` are non-leaf blocks with
        // `span == r` that have no non-leaf child block also with `span == r` (e.g. each
        // `"lerfu word"` composite container in `.abu` or `((x -> a bu a bu))`).
        let non_leaf_ranges_by_parent: HashMap<&str, Vec<(usize, usize)>> = {
            let mut map: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();
            for block in &blocks_layout.blocks {
                if !block.is_leaf
                    && let (Some(pid), Some(span)) = (block.parent_block_id.as_deref(), block.span)
                {
                    map.entry(pid)
                        .or_default()
                        .push((span.byte_start, span.byte_end));
                }
            }
            map
        };

        let mut minimal_containers: Vec<(
            usize,
            usize,
            &'a GentufaBlock,
            Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>,
        )> = blocks_layout
            .blocks
            .iter()
            .enumerate()
            .zip(recipients.iter().copied())
            .filter_map(|((idx, block), recip)| {
                let span = block.span?;
                if block.is_leaf || span.byte_start >= span.byte_end {
                    return None;
                }
                let r = (span.byte_start, span.byte_end);
                let has_same_range_nonleaf_child = non_leaf_ranges_by_parent
                    .get(block.block_id.as_str())
                    .is_some_and(|child_ranges| child_ranges.contains(&r));
                (!has_same_range_nonleaf_child).then_some((block.col, idx, block, recip))
            })
            .collect();
        minimal_containers.sort_by_key(|&(col, idx, _, _)| (col, idx));

        let mut minimal_container_queues: HashMap<
            (usize, usize),
            std::collections::VecDeque<(
                &'a GentufaBlock,
                Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>,
            )>,
        > = HashMap::new();
        for (_, _, block, recip) in minimal_containers {
            if let Some(span) = block.span {
                minimal_container_queues
                    .entry((span.byte_start, span.byte_end))
                    .or_default()
                    .push_back((block, recip));
            }
        }

        record_bare_recipient_block_steps(3 * blocks_layout.blocks.len());
        new!(BareFragmentRecipientIndex {
            blocks_layout,
            recipients,
            leaf_queues: std::cell::RefCell::new(leaf_queues),
            minimal_container_queues: std::cell::RefCell::new(minimal_container_queues),
            first_block_by_range,
            enclosing_spans,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn resolve_span_container(
        &self,
        range: Option<WebSourceRange>,
        is_minimal_span: bool,
    ) -> Option<(
        String,
        Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>,
    )> {
        let r = range?;
        if r.byte_start >= r.byte_end {
            return None;
        }
        let key = (r.byte_start, r.byte_end);
        if is_minimal_span {
            record_bare_recipient_block_steps(1);
            let mut cqueues = self.minimal_container_queues.borrow_mut();
            if let Some(queue) = cqueues.get_mut(&key)
                && let Some((block, recip)) = queue.pop_front()
            {
                let tooltip = if block.role.is_error() { None } else { recip };
                return Some((block.color.clone(), tooltip));
            }
        }

        record_bare_recipient_block_steps(1);
        if let Some(&idx) = self.first_block_by_range.get(&key) {
            let block = &self.blocks_layout.blocks[idx];
            let recip = if block.role.is_error() || !is_minimal_span {
                None
            } else {
                self.recipients[idx]
            };
            return Some((block.color.clone(), recip));
        }

        self.enclosing_spans
            .smallest_enclosing(r)
            .map(|idx| (self.blocks_layout.blocks[idx].color.clone(), None))
    }

    #[requires(true)]
    #[ensures(true)]
    fn resolve_text_leaf(
        &self,
        range: Option<WebSourceRange>,
        text: Option<&str>,
        enclosing_span: Option<&(
            String,
            Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>,
        )>,
    ) -> (
        Option<String>,
        Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>,
    ) {
        let byte_range = range.map(|r| (r.byte_start, r.byte_end));
        if let Some(t) = text {
            record_bare_recipient_block_steps(1);
            let mut lqueues = self.leaf_queues.borrow_mut();
            if let Some(by_text) = lqueues.get_mut(&byte_range) {
                if let Some(queue) = by_text.get_mut(t)
                    && let Some((leaf_block, recip)) = queue.pop_front()
                {
                    let tooltip = if leaf_block.role.is_error() {
                        None
                    } else {
                        recip
                    };
                    return (Some(leaf_block.color.clone()), tooltip);
                }
                if let Some(inner) = t.strip_prefix('‼').and_then(|s| s.strip_suffix('‼'))
                    && let Some(queue) = by_text.get_mut(inner)
                    && let Some((leaf_block, _)) = queue.pop_front()
                {
                    return (Some(leaf_block.color.clone()), None);
                }
            }
        }

        if let Some(r) = range
            && r.byte_start < r.byte_end
        {
            if let Some((color, recip)) = enclosing_span {
                return (Some(color.clone()), *recip);
            }
            record_bare_recipient_block_steps(1);
            if let Some(&idx) = self.first_block_by_range.get(&(r.byte_start, r.byte_end)) {
                let block = &self.blocks_layout.blocks[idx];
                let recip = if block.role.is_error() {
                    None
                } else {
                    self.recipients[idx]
                };
                return (Some(block.color.clone()), recip);
            }
            let enclosing_color = self
                .enclosing_spans
                .smallest_enclosing(r)
                .map(|idx| self.blocks_layout.blocks[idx].color.clone());
            return (enclosing_color, None);
        }

        (None, None)
    }
}

/// Precompute in one `O(F)` DFS pass which pre-order `BracketSourceFragment::Span` nodes contain
/// a strict descendant `Span` with the exact same `Some(range)`.
#[requires(true)]
#[ensures(true)]
fn precompute_non_minimal_bracket_spans(fragments: &[BracketSourceFragment]) -> Vec<bool> {
    let mut non_minimal = Vec::new();
    let mut open_ancestors_by_range: HashMap<(usize, usize), Vec<usize>> = HashMap::new();
    collect_non_minimal_bracket_spans(fragments, &mut open_ancestors_by_range, &mut non_minimal);
    non_minimal
}

#[requires(true)]
#[ensures(non_minimal.len() >= old(non_minimal.len()))]
fn collect_non_minimal_bracket_spans(
    fragments: &[BracketSourceFragment],
    open_ancestors_by_range: &mut HashMap<(usize, usize), Vec<usize>>,
    non_minimal: &mut Vec<bool>,
) {
    for fragment in fragments {
        record_bracket_fragment_steps(1);
        if let BracketSourceFragment::Span {
            range, children, ..
        } = fragment
        {
            let span_id = non_minimal.len();
            non_minimal.push(false);
            if let Some(r) = *range {
                let key = (r.byte_start, r.byte_end);
                let open = open_ancestors_by_range.entry(key).or_default();
                for ancestor_id in open.drain(..) {
                    non_minimal[ancestor_id] = true;
                }
                open.push(span_id);
            }
            collect_non_minimal_bracket_spans(children, open_ancestors_by_range, non_minimal);
            if let Some(r) = *range
                && let Some(open) = open_ancestors_by_range.get_mut(&(r.byte_start, r.byte_end))
                && open.last() == Some(&span_id)
            {
                open.pop();
            }
        }
    }
}

/// The request text limit for the mekso view. The view charges the same
/// limit as plain, and a failure stays local to the view.
#[requires(true)]
#[ensures(limits.is_none_or(|limits| ret == limits.text))]
fn mekso_text_limit(
    limits: Option<jbotci_output::budget::RenderLimits>,
) -> jbotci_output::budget::ByteLimit {
    limits.map(|limits| limits.text).unwrap_or_else(|| {
        jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit")
    })
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|presentation| presentation.runs.len() == old(document.runs.len())) || ret.is_err())]
fn gentufa_mekso_presentation_from_document(
    document: jbotci_output::mekso::MeksoDocument,
    blocks_layout: &GentufaBlocksLayout,
    dictionary_annotations: &[GentufaBlockAnnotation<DictionaryTooltipCard>],
    limit: jbotci_output::budget::ByteLimit,
) -> Result<GentufaMeksoPresentation, OutputError> {
    // One spacing state crosses the runs, so the space at the edge of a
    // formula is the space that plain writes there.
    let mut spacing = jbotci_output::mekso::PlainSpacing::default();
    // One block index serves every run. Its leaf queues hand out the blocks
    // in source order, so two words with the same range and text keep their
    // own blocks, and the index is built once per presentation.
    let index = BareFragmentRecipientIndex::new(blocks_layout, dictionary_annotations);
    let runs = document
        .into_data()
        .runs
        .into_iter()
        .map(|run| match run.into_data() {
            data!(jbotci_output::mekso::MeksoRun::Plain { occurrences }) => {
                let fragments =
                    gentufa_mekso_occurrences_from_source(&occurrences, &mut spacing, &index);
                Ok(new!(GentufaMeksoRun::Plain { fragments }))
            }
            data!(jbotci_output::mekso::MeksoRun::Formula {
                original,
                expression
            }) => {
                let space_before = spacing.before_formula(&original);
                // The disclosure shows the words of the formula alone, so
                // they start a fresh spacing state.
                let original = gentufa_mekso_occurrences_from_source(
                    &original,
                    &mut jbotci_output::mekso::PlainSpacing::default(),
                    &index,
                );
                let render_error = |error: std::io::Error| match error.kind() {
                    std::io::ErrorKind::Interrupted => OutputError::Interrupted,
                    std::io::ErrorKind::FileTooLarge => OutputError::Limit { limit },
                    _ => OutputError::Render(error.to_string()),
                };
                let mut linear = jbotci_output::budget::OutputBudget::new(limit).writer();
                jbotci_output::mekso::write_mekso_linear(&expression, &mut linear)
                    .map_err(render_error)?;
                let linear = linear.into_string().expect("linear formula is UTF-8");
                // The CLI writes a formula with this call and no ASCII
                // spelling, so the text matches its output (`--ascii` is a
                // CLI option that the web view does not have).
                let mut markdown = jbotci_output::budget::OutputBudget::new(limit).writer();
                jbotci_output::mekso::write_markdown_math(
                    &expression,
                    jbotci_output::mekso::MathPlacement::Inline,
                    &mut markdown,
                )
                .map_err(render_error)?;
                let markdown = markdown.into_string().expect("Markdown formula is UTF-8");
                Ok(new!(GentufaMeksoRun::Formula {
                    space_before,
                    original,
                    expression,
                    linear,
                    markdown,
                }))
            }
        })
        .collect::<Result<Vec<_>, OutputError>>()?;
    Ok(GentufaMeksoPresentation { runs })
}

#[requires(true)]
#[ensures(true)]
fn gentufa_mekso_occurrences_from_source<'a>(
    occurrences: &[jbotci_output::mekso::PlainOccurrence],
    spacing: &mut jbotci_output::mekso::PlainSpacing,
    index: &BareFragmentRecipientIndex<'a>,
) -> Vec<GentufaBracketFragment> {
    let mut fragments = Vec::new();
    for leaf in occurrences.iter().flat_map(|occurrence| &occurrence.leaves) {
        if spacing.before_leaf(&leaf.text) {
            fragments.push(BracketSourceFragment::Text {
                text: " ".to_owned(),
                range: None,
                role: BracketSourceFragmentRole::Normal,
            });
        }
        fragments.push(BracketSourceFragment::Text {
            text: leaf.text.clone(),
            range: leaf.range,
            role: leaf.role,
        });
    }
    gentufa_bracket_fragments_with_index(&fragments, index)
}

#[requires(true)]
#[ensures(true)]
fn gentufa_bracket_fragments_from_source(
    fragments: &[BracketSourceFragment],
    blocks_layout: &GentufaBlocksLayout,
    dictionary_annotations: &[GentufaBlockAnnotation<DictionaryTooltipCard>],
) -> Vec<GentufaBracketFragment> {
    let index = BareFragmentRecipientIndex::new(blocks_layout, dictionary_annotations);
    gentufa_bracket_fragments_with_index(fragments, &index)
}

/// The decorated fragments of `fragments`, which take their blocks from the
/// leaf queues of `index` in order.
#[requires(true)]
#[ensures(true)]
fn gentufa_bracket_fragments_with_index<'a>(
    fragments: &[BracketSourceFragment],
    index: &BareFragmentRecipientIndex<'a>,
) -> Vec<GentufaBracketFragment> {
    let non_minimal_spans = precompute_non_minimal_bracket_spans(fragments);
    let mut next_span_id = 0usize;
    let mut output = Vec::new();
    append_gentufa_bracket_fragments_from_source(
        fragments,
        index,
        &non_minimal_spans,
        &mut next_span_id,
        None,
        &mut output,
    );
    debug_assert_eq!(next_span_id, non_minimal_spans.len());
    output
}

#[requires(*next_span_id <= non_minimal_spans.len())]
#[ensures(*next_span_id <= non_minimal_spans.len())]
fn append_gentufa_bracket_fragments_from_source<'a>(
    fragments: &[BracketSourceFragment],
    index: &BareFragmentRecipientIndex<'a>,
    non_minimal_spans: &[bool],
    next_span_id: &mut usize,
    enclosing_span: Option<&(
        String,
        Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>,
    )>,
    output: &mut Vec<GentufaBracketFragment>,
) {
    for fragment in fragments {
        record_bracket_fragment_steps(1);
        match fragment {
            BracketSourceFragment::Text { text, range, role } => {
                if text.is_empty() {
                    continue;
                }
                output.extend(decorated_bracket_fragment(
                    vec![GentufaBracketFragment::Text {
                        text: text.clone(),
                        role: match role {
                            BracketSourceFragmentRole::Normal => GentufaBlockRole::Normal,
                            BracketSourceFragmentRole::Elided => GentufaBlockRole::Elided,
                            BracketSourceFragmentRole::Error => GentufaBlockRole::Error,
                        },
                    }],
                    bracket_source_range_to_web(*range),
                    Some(text),
                    index,
                    enclosing_span,
                ));
            }
            BracketSourceFragment::Span {
                range, children, ..
            } => {
                let span_id = *next_span_id;
                *next_span_id += 1;
                let is_minimal = !non_minimal_spans[span_id];
                let resolved =
                    index.resolve_span_container(bracket_source_range_to_web(*range), is_minimal);
                append_gentufa_bracket_fragments_from_source(
                    children,
                    index,
                    non_minimal_spans,
                    next_span_id,
                    resolved.as_ref().or(enclosing_span),
                    output,
                );
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn decorated_bracket_fragment<'a>(
    children: Vec<GentufaBracketFragment>,
    range: Option<WebSourceRange>,
    text: Option<&str>,
    index: &BareFragmentRecipientIndex<'a>,
    enclosing_span: Option<&(
        String,
        Option<&'a GentufaBlockAnnotation<DictionaryTooltipCard>>,
    )>,
) -> Vec<GentufaBracketFragment> {
    if children.is_empty() {
        return Vec::new();
    }
    let (color, recipient) = index.resolve_text_leaf(range, text, enclosing_span);
    let tooltip = recipient.and_then(|annotation| annotation.tooltip.clone());
    let href = tooltip.as_ref().map(|card| card.href.clone());
    if color.is_none() && tooltip.is_none() {
        return children;
    }
    vec![GentufaBracketFragment::Span {
        color,
        href,
        tooltip,
        children,
    }]
}

#[requires(true)]
#[ensures(true)]
fn bracket_source_range_to_web(range: Option<BracketSourceRange>) -> Option<WebSourceRange> {
    range.map(|range| {
        new!(WebSourceRange {
            byte_start: range.byte_start,
            byte_end: range.byte_end,
            char_start: 0,
            char_end: 0,
        })
    })
}

#[cfg(test)]
#[requires(container.byte_start <= container.byte_end)]
#[requires(part.byte_start <= part.byte_end)]
#[ensures(true)]
fn byte_range_contains(container: WebSourceRange, part: WebSourceRange) -> bool {
    container.byte_start <= part.byte_start && part.byte_end <= container.byte_end
}

#[cfg(test)]
#[requires(range.byte_start <= range.byte_end)]
#[ensures(true)]
fn byte_range_len(range: WebSourceRange) -> usize {
    range.byte_end.saturating_sub(range.byte_start)
}

#[requires(true)]
#[ensures(true)]
fn web_card_from_search_card(
    rank: usize,
    card: jbotci_search::vlacku::VlackuCard,
) -> VlackuWebCard {
    let card = card.into_data();
    let author = card.author.map(web_author_from_search_author);
    let etymology = card
        .etymology
        .as_deref()
        .map(|text| parse_vlacku_inline_text(jbotci_dictionary_data::english(), text))
        .unwrap_or_default();
    new!(VlackuWebCard {
        entry_index: card.entry_index,
        rank,
        ipa: (!card.invalid_lojban_word)
            .then(|| dictionary_word_ipa(&card.word))
            .flatten(),
        word: card.word.clone(),
        display_word: card.word.clone(),
        word_type: card.word_type.clone(),
        word_type_key: card.word_type.as_deref().map(normalize_word_type_filter),
        invalid_lojban_word: card.invalid_lojban_word,
        selmaho: card.selmaho,
        author,
        similarity: card.similarity,
        votes: card
            .votes
            .map(|votes| VlackuVoteDisplay::Known(format_vote_display(votes, card.is_official)))
            .unwrap_or(VlackuVoteDisplay::Unknown),
        rafsi: card.rafsi,
        glosses: card.glosses,
        definition_source: card.definition.clone(),
        definition: parse_vlacku_inline_text(jbotci_dictionary_data::english(), &card.definition),
        notes: parse_vlacku_inline_text(jbotci_dictionary_data::english(), &card.notes),
        etymology,
        decomposition: card
            .decomposition
            .into_iter()
            .map(|piece| web_composition_piece("", piece))
            .collect(),
        can_add_to_jvozba: dictionary_card_allows_jvozba(
            jbotci_dictionary_data::english(),
            card.entry_index,
            &card.word,
            card.invalid_lojban_word,
        ),
    })
}

#[requires(true)]
#[ensures(true)]
fn web_author_from_search_author(author: jbotci_search::vlacku::VlackuAuthor) -> VlackuWebAuthor {
    let data!(struct jbotci_search::vlacku::VlackuAuthor { username, realname }) =
        author.into_data();
    new!(VlackuWebAuthor { username, realname })
}

#[requires(true)]
#[ensures(true)]
fn dictionary_word_ipa(word: &str) -> Option<String> {
    let words = jbotci_morphology::segment_words_with_modifiers(word).ok()?;
    ipa_morphology_text(&words, word).ok()
}

#[requires(true)]
#[ensures(true)]
pub fn vlacku_word_type_options(selected_values: &[String]) -> Vec<VlackuWordTypeOption> {
    dictionary_word_type_options(selected_values)
}

#[requires(true)]
#[ensures(true)]
pub fn toggle_vlacku_word_type_selection(selected_values: &[String], value: &str) -> Vec<String> {
    let selected = normalize_vlacku_state(&VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Word,
        query: String::new(),
        count: VLACKU_WEB_DEFAULT_COUNT,
        word_types: selected_values.to_vec(),
    })
    .word_types;
    let normalized = grouped_word_type_filter_key(&normalize_word_type_filter(value));
    let mut output = selected;
    if normalized == "brivla" {
        let children = vlacku_brivla_child_filter_values();
        let all_selected = children
            .iter()
            .all(|child| output.iter().any(|candidate| candidate == child));
        if all_selected {
            output.retain(|candidate| !children.iter().any(|child| child == candidate));
        } else {
            for child in children {
                if !output.iter().any(|candidate| candidate == child) {
                    output.push((*child).to_owned());
                }
            }
        }
    } else if output.iter().any(|candidate| candidate == &normalized) {
        output.retain(|candidate| candidate != &normalized);
    } else if !normalized.is_empty() {
        output.push(normalized);
    }
    output
}

#[requires(true)]
#[ensures(true)]
pub fn vlacku_brivla_filter_indeterminate(selected_values: &[String]) -> bool {
    let selected = normalize_vlacku_state(&VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Word,
        query: String::new(),
        count: VLACKU_WEB_DEFAULT_COUNT,
        word_types: selected_values.to_vec(),
    })
    .word_types;
    let children = vlacku_brivla_child_filter_values();
    let selected_count = children
        .iter()
        .filter(|child| selected.iter().any(|candidate| candidate == *child))
        .count();
    selected_count > 0 && selected_count < children.len()
}

#[requires(true)]
#[ensures(true)]
fn dictionary_word_type_options(selected_values: &[String]) -> Vec<VlackuWordTypeOption> {
    let selected_values = normalize_vlacku_state(&VlackuWebState {
        min_votes: Default::default(),
        mode: VlackuWebMode::Word,
        query: String::new(),
        count: VLACKU_WEB_DEFAULT_COUNT,
        word_types: selected_values.to_vec(),
    })
    .word_types;
    let brivla_child_values = vlacku_brivla_child_filter_values();
    let brivla_selected_count = brivla_child_values
        .iter()
        .filter(|value| selected_values.iter().any(|selected| selected == **value))
        .count();
    dictionary_word_type_option_templates()
        .iter()
        .map(|template| VlackuWordTypeOption {
            label: template.label.clone(),
            section: template.section,
            selected: if template.value == "brivla" {
                brivla_selected_count == brivla_child_values.len()
            } else {
                selected_values
                    .iter()
                    .any(|selected| selected == &template.value)
            },
            indeterminate: template.value == "brivla"
                && brivla_selected_count > 0
                && brivla_selected_count < brivla_child_values.len(),
            value: template.value.clone(),
            count: template.count,
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn dictionary_word_type_option_templates() -> &'static [VlackuWordTypeOptionTemplate] {
    &*VLACKU_WORD_TYPE_OPTION_TEMPLATES
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn dictionary_option_key(entry: &DictionaryEntry<'_>) -> String {
    let normalized = normalize_word_type_filter(entry.word_type.as_str());
    grouped_word_type_filter_key(&normalized)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn vlacku_brivla_child_filter_values() -> &'static [&'static str] {
    &["gismu", "lujvo", "fu'ivla"]
}

#[requires(true)]
#[ensures(true)]
fn vlacku_url_word_type_values(selected_values: &[String]) -> Vec<String> {
    let children = vlacku_brivla_child_filter_values();
    if children
        .iter()
        .all(|child| selected_values.iter().any(|selected| selected == *child))
    {
        let mut values = vec!["brivla".to_owned()];
        values.extend(
            selected_values
                .iter()
                .filter(|value| !children.iter().any(|child| child == value))
                .cloned(),
        );
        values
    } else {
        selected_values.to_vec()
    }
}

#[requires(true)]
#[ensures(true)]
fn is_visible_word_type_filter(value: &str) -> bool {
    matches!(
        value,
        "brivla" | "gismu" | "lujvo" | "fu'ivla" | "cmavo" | "letteral" | "cmevla" | "phrase"
    )
}

#[requires(true)]
#[ensures(true)]
fn build_vlacku_dictionary_info() -> VlackuDictionaryInfo {
    let dictionary = jbotci_dictionary_data::english();
    let metadata = jbotci_dictionary_data::english_metadata();
    let entries = dictionary.entries();
    VlackuDictionaryInfo {
        lensisku_created_at: metadata.lensisku_created_at().to_owned(),
        lensisku_created_date: lensisku_created_date(metadata.lensisku_created_at()),
        count_tree: dictionary_report_count_tree(entries),
        total_count: entries.len(),
    }
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn lensisku_created_date(created_at: &str) -> String {
    created_at
        .split_once('T')
        .map_or(created_at, |(date, _time)| date)
        .to_owned()
}

#[requires(true)]
#[ensures(true)]
fn dictionary_report_count_tree(entries: &[DictionaryEntry<'_>]) -> Vec<VlackuDictionaryCountNode> {
    vec![
        cmavo_report_node(entries),
        brivla_report_node(entries),
        cmevla_report_node(entries),
        dictionary_type_node("letterals", entries, &[WordType::BuLetteral], Vec::new()),
        dictionary_type_node(
            "cmavo compounds",
            entries,
            &[WordType::CmavoCompound],
            Vec::new(),
        ),
        dictionary_type_node("phrases", entries, &[WordType::Phrase], Vec::new()),
        // Lensisku's untyped catch-all. Listed so the tree still accounts for
        // every entry behind `total_count`; the `count > 0` filter hides it
        // whenever the snapshot has none.
        dictionary_type_node("untyped", entries, &[WordType::Nalvla], Vec::new()),
    ]
    .into_iter()
    .filter(|node| node.count > 0)
    .collect()
}

#[requires(true)]
#[ensures(ret.label == "cmavo")]
fn cmavo_report_node(entries: &[DictionaryEntry<'_>]) -> VlackuDictionaryCountNode {
    let mut regular = dictionary_type_node("regular", entries, &[WordType::Cmavo], Vec::new());
    push_rafsi_node_for_types(&mut regular.children, entries, &[WordType::Cmavo]);

    let mut experimental = dictionary_type_node(
        "experimental",
        entries,
        &[WordType::ExperimentalCmavo],
        Vec::new(),
    );
    push_rafsi_node_for_types(
        &mut experimental.children,
        entries,
        &[WordType::ExperimentalCmavo],
    );

    let mut obsolete =
        dictionary_type_node("obsolete", entries, &[WordType::ObsoleteCmavo], Vec::new());
    push_rafsi_node_for_types(&mut obsolete.children, entries, &[WordType::ObsoleteCmavo]);

    let children = vec![regular, experimental, obsolete]
        .into_iter()
        .filter(|node| node.count > 0)
        .collect();
    dictionary_type_node(
        "cmavo",
        entries,
        &[
            WordType::Cmavo,
            WordType::ExperimentalCmavo,
            WordType::ObsoleteCmavo,
        ],
        children,
    )
}

#[requires(true)]
#[ensures(ret.label == "brivla")]
fn brivla_report_node(entries: &[DictionaryEntry<'_>]) -> VlackuDictionaryCountNode {
    let children = vec![
        gismu_report_node(entries),
        lujvo_report_node(entries),
        fuivla_report_node(entries),
    ]
    .into_iter()
    .filter(|node| node.count > 0)
    .collect();
    dictionary_type_node(
        "brivla",
        entries,
        &[
            WordType::Gismu,
            WordType::ExperimentalGismu,
            WordType::Lujvo,
            WordType::ZeiLujvo,
            WordType::ObsoleteZeiLujvo,
            WordType::Fuivla,
            WordType::ObsoleteFuivla,
        ],
        children,
    )
}

#[requires(true)]
#[ensures(ret.label == "gismu")]
fn gismu_report_node(entries: &[DictionaryEntry<'_>]) -> VlackuDictionaryCountNode {
    let mut children = Vec::new();
    let mut experimental = dictionary_type_node(
        "experimental",
        entries,
        &[WordType::ExperimentalGismu],
        Vec::new(),
    );
    push_rafsi_node_for_types(
        &mut experimental.children,
        entries,
        &[WordType::ExperimentalGismu],
    );
    if experimental.count > 0 {
        children.push(experimental);
    }
    push_rafsi_node_for_types(
        &mut children,
        entries,
        &[WordType::Gismu, WordType::ExperimentalGismu],
    );
    dictionary_type_node(
        "gismu",
        entries,
        &[WordType::Gismu, WordType::ExperimentalGismu],
        children,
    )
}

#[requires(true)]
#[ensures(ret.label == "lujvo")]
fn lujvo_report_node(entries: &[DictionaryEntry<'_>]) -> VlackuDictionaryCountNode {
    let children = vec![
        dictionary_type_node("zei-lujvo", entries, &[WordType::ZeiLujvo], Vec::new()),
        dictionary_type_node(
            "obsolete zei-lujvo",
            entries,
            &[WordType::ObsoleteZeiLujvo],
            Vec::new(),
        ),
    ]
    .into_iter()
    .filter(|node| node.count > 0)
    .collect();
    dictionary_type_node(
        "lujvo",
        entries,
        &[
            WordType::Lujvo,
            WordType::ZeiLujvo,
            WordType::ObsoleteZeiLujvo,
        ],
        children,
    )
}

#[requires(true)]
#[ensures(ret.label == "fu'ivla")]
fn fuivla_report_node(entries: &[DictionaryEntry<'_>]) -> VlackuDictionaryCountNode {
    let children = vec![dictionary_type_node(
        "obsolete",
        entries,
        &[WordType::ObsoleteFuivla],
        Vec::new(),
    )]
    .into_iter()
    .filter(|node| node.count > 0)
    .collect();
    dictionary_type_node(
        "fu'ivla",
        entries,
        &[WordType::Fuivla, WordType::ObsoleteFuivla],
        children,
    )
}

#[requires(true)]
#[ensures(ret.label == "cmevla")]
fn cmevla_report_node(entries: &[DictionaryEntry<'_>]) -> VlackuDictionaryCountNode {
    let children = vec![dictionary_type_node(
        "obsolete",
        entries,
        &[WordType::ObsoleteCmevla],
        Vec::new(),
    )]
    .into_iter()
    .filter(|node| node.count > 0)
    .collect();
    dictionary_type_node(
        "cmevla",
        entries,
        &[WordType::Cmevla, WordType::ObsoleteCmevla],
        children,
    )
}

#[requires(!label.is_empty())]
#[ensures(ret.label == label)]
fn dictionary_type_node(
    label: &str,
    entries: &[DictionaryEntry<'_>],
    word_types: &[WordType],
    children: Vec<VlackuDictionaryCountNode>,
) -> VlackuDictionaryCountNode {
    VlackuDictionaryCountNode {
        label: label.to_owned(),
        count: count_entries_by_word_type(entries, word_types),
        children,
    }
}

#[requires(true)]
#[ensures(ret <= entries.len())]
fn count_entries_by_word_type(entries: &[DictionaryEntry<'_>], word_types: &[WordType]) -> usize {
    entries
        .iter()
        .filter(|entry| {
            word_types
                .iter()
                .any(|word_type| entry.word_type == *word_type)
        })
        .count()
}

#[requires(true)]
#[ensures(true)]
fn push_rafsi_node_for_types(
    children: &mut Vec<VlackuDictionaryCountNode>,
    entries: &[DictionaryEntry<'_>],
    word_types: &[WordType],
) {
    let count = unique_rafsi_count_for_word_types(entries, word_types);
    if count > 0 {
        children.push(VlackuDictionaryCountNode {
            label: "rafsi".to_owned(),
            count,
            children: Vec::new(),
        });
    }
}

#[requires(true)]
#[ensures(true)]
fn unique_rafsi_count_for_word_types(
    entries: &[DictionaryEntry<'_>],
    word_types: &[WordType],
) -> usize {
    let mut rafsi = BTreeSet::new();
    for entry in entries {
        if word_types
            .iter()
            .any(|word_type| entry.word_type == *word_type)
        {
            for value in entry.rafsi {
                rafsi.insert(value.form);
            }
        }
    }
    rafsi.len()
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn word_type_label(value: &str) -> String {
    if value.is_empty() {
        "other".to_owned()
    } else {
        value.to_owned()
    }
}

#[requires(true)]
#[ensures(true)]
fn word_type_section(value: &str) -> VlackuWordTypeSection {
    if value == "cmavo" || value == "letteral" {
        VlackuWordTypeSection::Cmavo
    } else if value == "cmevla" || value == "obsolete-cmevla" {
        VlackuWordTypeSection::Cmevla
    } else if value == "brivla" || is_brivla_like(value) {
        VlackuWordTypeSection::Brivla
    } else {
        VlackuWordTypeSection::Other
    }
}

#[requires(true)]
#[ensures(true)]
fn word_type_order_key(section: VlackuWordTypeSection, value: &str) -> (u8, String) {
    let section_order = match section {
        VlackuWordTypeSection::Brivla if value == "brivla" => 0,
        VlackuWordTypeSection::Brivla if value == "gismu" => 1,
        VlackuWordTypeSection::Brivla if value == "lujvo" => 2,
        VlackuWordTypeSection::Brivla if value == "fu'ivla" => 3,
        VlackuWordTypeSection::Brivla => 3,
        VlackuWordTypeSection::Cmavo if value == "cmavo" => 4,
        VlackuWordTypeSection::Cmavo if value == "letteral" => 5,
        VlackuWordTypeSection::Cmavo => 5,
        VlackuWordTypeSection::Cmevla => 6,
        VlackuWordTypeSection::Other => 7,
    };
    (section_order, value.to_owned())
}

#[requires(true)]
#[ensures(true)]
fn parse_vlacku_inline_text(dictionary: &Dictionary<'_>, text: &str) -> Vec<VlackuInline> {
    let mut output = Vec::new();
    let math_converter = vlacku_math_converter();
    let mut remaining = text;
    while !remaining.is_empty() {
        let Some(open_index) = remaining.find('$') else {
            append_vlacku_text_inlines(dictionary, remaining, &mut output);
            break;
        };
        append_vlacku_text_inlines(dictionary, &remaining[..open_index], &mut output);
        let after_open = &remaining[open_index + 1..];
        let Some(close_index) = after_open.find('$') else {
            append_vlacku_text_inlines(dictionary, &remaining[open_index..], &mut output);
            break;
        };
        let math_body = &after_open[..close_index];
        if let Some(math) = parse_vlacku_math(math_converter.as_ref(), math_body) {
            output.push(new!(VlackuInline::Math(math)));
        } else {
            push_vlacku_text_inline(&format!("${math_body}$"), &mut output);
        }
        remaining = &after_open[close_index + 1..];
    }
    output
}

#[requires(true)]
#[ensures(true)]
fn append_vlacku_text_inlines(
    dictionary: &Dictionary<'_>,
    text: &str,
    output: &mut Vec<VlackuInline>,
) {
    let mut remaining = text;
    while !remaining.is_empty() {
        let Some(open_index) = remaining.find('{') else {
            push_vlacku_text_inline(remaining, output);
            break;
        };
        push_vlacku_text_inline(&remaining[..open_index], output);
        let after_open = &remaining[open_index + 1..];
        let Some(close_index) = after_open.find('}') else {
            push_vlacku_text_inline(&remaining[open_index..], output);
            break;
        };
        let inside = &after_open[..close_index];
        let link_value = inside.trim();
        if is_vlacku_word_link(link_value) {
            output.push(new!(VlackuInline::WordRef {
                label: link_value.to_owned(),
                href: vlacku_web_url(
                    "",
                    &VlackuWebState {
                        min_votes: Default::default(),
                        mode: VlackuWebMode::Word,
                        query: link_value.to_owned(),
                        count: VLACKU_WEB_DEFAULT_COUNT,
                        word_types: Vec::new(),
                    },
                ),
                can_add_to_jvozba: dictionary_word_allows_jvozba(dictionary, link_value),
            }));
        } else {
            push_vlacku_text_inline(&format!("{{{inside}}}"), output);
        }
        remaining = &after_open[close_index + 1..];
    }
}

#[requires(true)]
#[ensures(true)]
fn push_vlacku_text_inline(text: &str, output: &mut Vec<VlackuInline>) {
    if !text.is_empty() {
        output.push(new!(VlackuInline::Text(text.to_owned())));
    }
}

#[requires(true)]
#[ensures(true)]
fn is_vlacku_word_link(value: &str) -> bool {
    !value.is_empty() && !value.chars().any(char::is_whitespace)
}

#[requires(true)]
#[ensures(true)]
fn dictionary_card_allows_jvozba(
    dictionary: &Dictionary<'_>,
    entry_index: Option<EntryIndex>,
    word: &str,
    invalid_lojban_word: bool,
) -> bool {
    if invalid_lojban_word {
        return false;
    }
    match entry_index {
        Some(index) => entry_can_enter_jvozba_pane(dictionary, index, &CancellationToken::never())
            .expect("the browser token is never cancelled"),
        None => dictionary_word_allows_jvozba(dictionary, word),
    }
}

/// Whether a listed rafsi on a dictionary card can go to the jvozba pane.
/// The pane adds it as a fixed rafsi, so a listed form that the fixed rafsi
/// input cannot read, such as `#`, gets no add action.
#[requires(true)]
#[ensures(true)]
pub fn vlacku_rafsi_allows_jvozba(form: &str) -> bool {
    fixed_rafsi_can_enter_jvozba_pane(form)
}

#[requires(true)]
#[ensures(true)]
fn dictionary_word_allows_jvozba(dictionary: &Dictionary<'_>, word: &str) -> bool {
    vlacku_headword_has_morphology(word)
        && word_can_enter_jvozba_pane(
            dictionary,
            word,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("the browser token is never cancelled")
}

#[requires(true)]
#[ensures(true)]
fn vlacku_math_converter() -> Option<LatexToMathML> {
    LatexToMathML::new(MathCoreConfig::default(), Vec::new()).ok()
}

#[requires(true)]
#[ensures(true)]
fn parse_vlacku_math(converter: Option<&LatexToMathML>, source: &str) -> Option<VlackuMath> {
    if source.is_empty() {
        return None;
    }
    let markup = converter?
        .convert_with_local_state(source, MathDisplay::Inline)
        .ok()?
        .mathml;
    Some(new!(VlackuMath {
        source: source.to_owned(),
        markup,
    }))
}

#[requires(true)]
#[ensures(true)]
fn parse_query_pairs(query: &str) -> Vec<(String, String)> {
    let trimmed = query.strip_prefix('?').unwrap_or(query);
    trimmed
        .split('&')
        .filter(|part| !part.is_empty())
        .map(|part| {
            let (key, value) = part.split_once('=').unwrap_or((part, ""));
            (percent_decode(key), percent_decode(value))
        })
        .collect()
}

#[requires(true)]
#[ensures(true)]
fn percent_decode(input: &str) -> String {
    let mut output = Vec::with_capacity(input.len());
    let bytes = input.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'+' {
            output.push(b' ');
            index += 1;
        } else if bytes[index] == b'%' && index + 2 < bytes.len() {
            if let Some(value) = percent_hex_byte(bytes[index + 1], bytes[index + 2]) {
                output.push(value);
                index += 3;
            } else {
                output.push(bytes[index]);
                index += 1;
            }
        } else {
            output.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8_lossy(&output).into_owned()
}

#[requires(true)]
#[ensures(true)]
fn percent_hex_byte(high: u8, low: u8) -> Option<u8> {
    Some(hex_nibble(high)? << 4 | hex_nibble(low)?)
}

#[requires(true)]
#[ensures(ret.is_none_or(|value| value < 16))]
fn hex_nibble(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn percent_encode(input: &str) -> String {
    input
        .bytes()
        .flat_map(|byte| match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' => {
                vec![byte as char]
            }
            b' ' => vec!['+'],
            other => format!("%{other:02X}").chars().collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use jbotci_dictionary::{
        CmavoSequenceIndexEntry, DefinitionId, Dictionary, DictionaryEntry, DictionaryPatternEntry,
        DictionaryUser, Rafsi, RafsiClaimKind, RafsiIndexEntry, Score, WordIndexEntry, WordType,
        build_owned_indexes,
    };
    use jbotci_gentufa::ReferenceLinkEnd;
    use jbotci_morphology::{GlideMark, StressMark};
    use jbotci_search::vlacku::INVALID_LOJBAN_WORD_MESSAGE_PREFIX;
    use std::collections::{BTreeSet, HashSet};

    #[requires(true)]
    #[ensures(true)]
    fn leak<T>(value: Vec<T>) -> &'static [T] {
        Box::leak(value.into_boxed_slice())
    }

    #[requires(true)]
    #[ensures(true)]
    fn leak_text(value: String) -> &'static str {
        Box::leak(value.into_boxed_str())
    }

    #[requires(true)]
    #[ensures(ret.entries().len() == 1)]
    fn dictionary_with_forms(forms: &'static [Rafsi<'static>]) -> &'static Dictionary<'static> {
        let entries = leak(vec![DictionaryEntry {
            word: "klama",
            word_type: WordType::Gismu,
            definition: "test definition",
            definition_id: DefinitionId(1),
            notes: "",
            score: Score(1.0),
            gloss_keywords: &[],
            place_keywords: &[],
            rafsi: forms,
            selmaho: None,
            etymology: None,
            jargon: None,
            user: DictionaryUser {
                username: "synthetic",
                realname: None,
            },
        }]);
        let indexes = build_owned_indexes(entries).unwrap().into_data();
        let word_index = leak(
            indexes
                .word_index
                .into_iter()
                .map(|entry| WordIndexEntry {
                    key: entry.key.into_leaked(),
                    targets: leak(entry.targets),
                })
                .collect::<Vec<_>>(),
        );
        let rafsi_index = leak(
            indexes
                .rafsi_index
                .into_iter()
                .map(|entry| RafsiIndexEntry {
                    key: entry.key.into_leaked(),
                    targets: leak(entry.targets),
                })
                .collect::<Vec<_>>(),
        );
        let pattern_index = leak(
            indexes
                .pattern_index
                .into_iter()
                .map(|entry| DictionaryPatternEntry {
                    entry_index: entry.entry_index,
                    word_key: entry.word_key.into_leaked(),
                    rafsi_keys: leak(
                        entry
                            .rafsi_keys
                            .into_iter()
                            .map(jbotci_dictionary::StoredKey::into_leaked)
                            .collect::<Vec<_>>(),
                    ),
                })
                .collect::<Vec<_>>(),
        );
        let cmavo_sequence_index = leak(
            indexes
                .cmavo_sequence_index
                .into_iter()
                .map(|entry| {
                    let entry = entry.into_data();
                    CmavoSequenceIndexEntry::from_static_parts(
                        leak(
                            entry
                                .components
                                .into_iter()
                                .map(leak_text)
                                .collect::<Vec<_>>(),
                        ),
                        leak(entry.targets),
                    )
                })
                .collect::<Vec<_>>(),
        );
        Box::leak(Box::new(Dictionary::from_static_slices(
            entries,
            word_index,
            rafsi_index,
            pattern_index,
            &[],
            &[],
            cmavo_sequence_index,
            indexes.max_cmavo_sequence_len,
        )))
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_gentufa_morphology_reports_dialect_expansion_limits() {
        // Without the guard, twelve entries produce only 4,096 words.
        let chain = format!("({})", "(mi -> mi mi) ".repeat(12).trim_end());
        let options = GentufaWebOptions {
            dialect: Some(chain.clone()),
            ..GentufaWebOptions::default()
        };
        let analysis = analyze_gentufa_morphology_indexed(
            &jbotci_source::IndexedSource::borrowed("mi"),
            &options,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .unwrap();
        assert!(analysis.morphology.words.is_empty());
        assert_eq!(analysis.diagnostics.len(), 1);
        assert_eq!(
            analysis.diagnostics[0].code,
            "morphology.dialect-expansion-limit"
        );
        assert!(analysis.diagnostics[0].message.contains("source word `mi`"));
        assert!(analysis.diagnostics[0].message.contains(&chain));
        let oversized = format!("((mi -> {}))", vec!["mi"; 11].join(" "));
        let options = GentufaWebOptions {
            dialect: Some(oversized),
            ..GentufaWebOptions::default()
        };
        let error = analyze_gentufa_morphology_indexed(
            &jbotci_source::IndexedSource::borrowed("mi"),
            &options,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .unwrap_err();
        assert!(error.to_string().contains("limit is 10"));
    }

    /// A search card can claim a rule-status designation only for a paragraph.
    /// Deserialized cards must follow the same rule as cards from the builders.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn search_cards_reject_a_designation_without_a_paragraph_projection() {
        let card = |kind: &str, role: &str| {
            format!(
                r#"{{"rank":1,"similarity-label":null,"kind":"{kind}","role":{role},
                   "label":"L","href":"/h","section-label":"2.1. S","preview":"p"}}"#
            )
        };

        // Every status note carries its condition.
        let status_note = serde_json::to_string(
            &CllParagraphRole::parse("status-note", Some("status:de-facto"))
                .expect("the condition parses")
                .expect("the role is present"),
        )
        .expect("the role serializes");
        let paragraph =
            serde_json::from_str::<CuktaSearchResultCard>(&card("paragraph", &status_note))
                .expect("a paragraph projection may carry the designation");
        assert!(paragraph.is_status_note());
        assert!(
            serde_json::from_str::<CuktaSearchResultCard>(&card("section", "null"))
                .is_ok_and(|card| !card.is_status_note())
        );

        for kind in ["section", "example"] {
            assert!(
                serde_json::from_str::<CuktaSearchResultCard>(&card(kind, &status_note)).is_err(),
                "a {kind} projection must not carry a paragraph designation"
            );
        }
    }

    #[requires(true)]
    #[ensures(ret.preset == Some(GimfihiPreset::Data1995))]
    fn gimfihi_sample_state(highlight: Option<&str>) -> GimfihiWebState {
        GimfihiWebState {
            preset: Some(GimfihiPreset::Data1995),
            scorer: GimfihiScorer::Classic,
            sources: vec![
                GimfihiWebSource {
                    language: "cmn".to_owned(),
                    weight: None,
                    word: "uan".to_owned(),
                },
                GimfihiWebSource {
                    language: "hin".to_owned(),
                    weight: None,
                    word: "rakan".to_owned(),
                },
                GimfihiWebSource {
                    language: "eng".to_owned(),
                    weight: None,
                    word: "ekspekt".to_owned(),
                },
                GimfihiWebSource {
                    language: "spa".to_owned(),
                    weight: None,
                    word: "esper".to_owned(),
                },
                GimfihiWebSource {
                    language: "rus".to_owned(),
                    weight: None,
                    word: "predpologa".to_owned(),
                },
                GimfihiWebSource {
                    language: "ara".to_owned(),
                    weight: None,
                    word: "mulud".to_owned(),
                },
            ],
            shapes: vec![GismuShape::Ccvcv, GismuShape::Cvccv],
            all_letters: false,
            check_collisions: CollisionScope::None,
            show_collisions: false,
            require_free_short_rafsi: false,
            count: 5,
            highlight: highlight.map(str::to_owned),
        }
    }

    #[requires(!text.trim().is_empty())]
    #[ensures(true)]
    fn parse_success(text: &str) -> GentufaSuccess {
        parse_success_with_options(text, GentufaWebOptions::default())
    }

    #[requires(!text.trim().is_empty())]
    #[ensures(true)]
    fn parse_success_with_options(text: &str, options: GentufaWebOptions) -> GentufaSuccess {
        let request = GentufaWebRequest {
            text: text.to_owned(),
            options,
        };
        let result = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        );
        let GentufaWebResult::Success(success) = result else {
            panic!("expected successful parse");
        };
        success
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn pronunciation_text(ipa: &GentufaIpaText) -> &str {
        match ipa.as_data() {
            GentufaIpaTextData::Pronunciation(text) => text.as_str(),
            GentufaIpaTextData::Absence => panic!("expected a pronunciation, found absence"),
            GentufaIpaTextData::Error { message } => {
                panic!("expected a pronunciation, found {message}")
            }
        }
    }

    #[requires(true)]
    #[expensive_ensures(ret.iter().all(|block| block.role == GentufaBlockRole::Error))]
    fn recovered_error_blocks(success: &GentufaSuccess) -> Vec<&GentufaBlock> {
        let mut blocks = success
            .blocks_layout
            .blocks
            .iter()
            .filter(|block| block.role == GentufaBlockRole::Error)
            .collect::<Vec<_>>();
        blocks.sort_by_key(|block| {
            block
                .span
                .map(|span| (span.byte_start, span.byte_end, block.col, block.row))
                .unwrap_or((usize::MAX, usize::MAX, block.col, block.row))
        });
        blocks
    }

    #[requires(block.span.is_some())]
    #[ensures(ret.0 <= ret.1)]
    fn web_block_byte_range(block: &GentufaBlock) -> (usize, usize) {
        let span = block.span.expect("block has source span");
        (span.byte_start, span.byte_end)
    }

    #[requires(true)]
    #[ensures(ret.0 <= ret.1)]
    fn diagnostic_primary_byte_range(diagnostic: &Diagnostic) -> (usize, usize) {
        let span = diagnostic.primary_label().span.as_data();
        (span.byte_start, span.byte_end)
    }

    #[requires(true)]
    #[ensures(true)]
    fn bracket_fragments_contain_role(
        fragments: &[GentufaBracketFragment],
        role: GentufaBlockRole,
    ) -> bool {
        fragments.iter().any(|fragment| match fragment {
            GentufaBracketFragment::Text {
                role: fragment_role,
                ..
            } => *fragment_role == role,
            GentufaBracketFragment::Span { children, .. } => {
                bracket_fragments_contain_role(children, role)
            }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn gentufa_fragment_text(fragment: &GentufaBracketFragment) -> String {
        match fragment {
            GentufaBracketFragment::Text { text, .. } => text.clone(),
            GentufaBracketFragment::Span { children, .. } => children
                .iter()
                .map(gentufa_fragment_text)
                .collect::<Vec<_>>()
                .join(""),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn plain_web_fragments_keep_the_bracket_word_identity_and_elision() {
        let success = parse_success_with_options(
            "mi klama lo zarci",
            GentufaWebOptions {
                show_elided: true,
                ..GentufaWebOptions::default()
            },
        );
        assert_eq!(
            success
                .plain_fragments
                .iter()
                .map(gentufa_fragment_text)
                .collect::<Vec<_>>()
                .join(""),
            "mi kláma lo zárci ku vaŭ"
        );
        assert!(success.plain_fragments.iter().any(|fragment| matches!(
            fragment,
            GentufaBracketFragment::Span {
                href: Some(_),
                tooltip: Some(_),
                ..
            }
        )));
        assert!(bracket_fragments_contain_role(
            &success.plain_fragments,
            GentufaBlockRole::Elided
        ));
    }

    #[requires(true)]
    #[ensures(true)]
    fn run_on_normal_stack<R: Send>(f: impl FnOnce() -> R + Send) -> R {
        std::thread::scope(|scope| {
            std::thread::Builder::new()
                .name("jbotci-web-core-test".to_owned())
                .stack_size(8 * 1024 * 1024)
                .spawn_scoped(scope, f)
                .expect("spawn normal-stack web-core test thread")
                .join()
                .unwrap_or_else(|payload| std::panic::resume_unwind(payload))
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn tree_reference_keys(
        success: &GentufaSuccess,
        role: ReferenceMarkerRole,
    ) -> BTreeSet<String> {
        success
            .blocks_layout
            .blocks
            .iter()
            .flat_map(|block| block.ref_markers.iter())
            .filter(|marker| marker.role == role)
            .map(|marker| marker.label.latin_text())
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn block_marker<'a>(
        success: &'a GentufaSuccess,
        raw_text: &str,
        role: ReferenceMarkerRole,
        label: &str,
    ) -> &'a ReferenceMarker {
        success
            .blocks_layout
            .blocks
            .iter()
            .find(|block| block.raw_text == raw_text || block.display_text == raw_text)
            .and_then(|block| {
                block
                    .ref_markers
                    .iter()
                    .find(|marker| marker.role == role && marker.label.latin_text() == label)
            })
            .unwrap_or_else(|| panic!("missing {role:?} marker {label:?} on block {raw_text:?}"))
    }

    #[requires(true)]
    #[ensures(true)]
    fn outgoing_tooltip_for_block<'a>(
        success: &'a GentufaSuccess,
        raw_text: &str,
    ) -> &'a ReferenceTooltip {
        success
            .blocks_layout
            .blocks
            .iter()
            .find(|block| block.raw_text == raw_text || block.display_text == raw_text)
            .and_then(|block| {
                block
                    .ref_markers
                    .iter()
                    .find(|marker| marker.role == ReferenceMarkerRole::Reference)
            })
            .and_then(|marker| marker.tooltip.as_ref())
            .unwrap_or_else(|| panic!("missing outgoing tooltip on block {raw_text:?}"))
    }

    #[requires(true)]
    #[ensures(true)]
    fn tooltip_highlights_place(tooltip: &ReferenceTooltip, place: usize) -> bool {
        tooltip.highlighted_places.contains(&place)
            && (spans_highlight_place(&tooltip.definition, place)
                || spans_highlight_place(&tooltip.notes, place))
    }

    #[requires(true)]
    #[ensures(true)]
    fn spans_highlight_place(spans: &[ReferenceTooltipInline], place: usize) -> bool {
        spans.iter().any(|span| match span.as_data() {
            data!(ReferenceTooltipInline::IndexedPlace {
                place: span_place,
                highlighted,
                ..
            }) => *span_place == place && *highlighted,
            _ => false,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn row_label_keys(tooltip: &ReferenceTooltip) -> BTreeSet<String> {
        tooltip
            .rows
            .iter()
            .map(|row| row.label.latin_text())
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn row_target_texts(tooltip: &ReferenceTooltip) -> BTreeSet<String> {
        tooltip
            .rows
            .iter()
            .map(|row| row.target_text.clone())
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn all_reference_stems(success: &GentufaSuccess) -> BTreeSet<String> {
        success
            .blocks_layout
            .blocks
            .iter()
            .flat_map(|block| block.ref_markers.iter())
            .map(|marker| marker.label.stem.clone())
            .collect()
    }

    #[requires(!label.is_empty())]
    #[ensures(ret.label == label)]
    fn dictionary_count_node<'a>(
        nodes: &'a [VlackuDictionaryCountNode],
        label: &str,
    ) -> &'a VlackuDictionaryCountNode {
        nodes
            .iter()
            .find(|node| node.label == label)
            .unwrap_or_else(|| panic!("missing dictionary report node {label:?}"))
    }

    #[requires(true)]
    #[ensures(ret.len() == nodes.len())]
    fn dictionary_count_node_labels(nodes: &[VlackuDictionaryCountNode]) -> Vec<&str> {
        nodes.iter().map(|node| node.label.as_str()).collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn bracket_fragment_text(fragments: &[GentufaBracketFragment]) -> String {
        let mut output = String::new();
        for fragment in fragments {
            append_bracket_fragment_text(fragment, &mut output);
        }
        output
    }

    #[requires(true)]
    #[ensures(true)]
    fn append_bracket_fragment_text(fragment: &GentufaBracketFragment, output: &mut String) {
        match fragment {
            GentufaBracketFragment::Text { text, .. } => output.push_str(text),
            GentufaBracketFragment::Span { children, .. } => {
                for child in children {
                    append_bracket_fragment_text(child, output);
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bracket_fragments_contain_tooltip_for(
        fragments: &[GentufaBracketFragment],
        word: &str,
    ) -> bool {
        fragments
            .iter()
            .any(|fragment| bracket_fragment_contains_tooltip_for(fragment, word))
    }

    #[requires(true)]
    #[ensures(true)]
    fn bracket_fragment_contains_tooltip_for(
        fragment: &GentufaBracketFragment,
        word: &str,
    ) -> bool {
        match fragment {
            GentufaBracketFragment::Text { .. } => false,
            GentufaBracketFragment::Span {
                tooltip, children, ..
            } => {
                tooltip.as_ref().is_some_and(|card| card.word == word)
                    || children
                        .iter()
                        .any(|child| bracket_fragment_contains_tooltip_for(child, word))
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bracket_fragments_contain_block_color(
        fragments: &[GentufaBracketFragment],
        color: &str,
    ) -> bool {
        fragments
            .iter()
            .any(|fragment| bracket_fragment_contains_block_color(fragment, color))
    }

    #[requires(true)]
    #[ensures(true)]
    fn bracket_fragment_contains_block_color(
        fragment: &GentufaBracketFragment,
        color: &str,
    ) -> bool {
        match fragment {
            GentufaBracketFragment::Text { .. } => false,
            GentufaBracketFragment::Span {
                color: fragment_color,
                children,
                ..
            } => {
                fragment_color.as_deref() == Some(color)
                    || children
                        .iter()
                        .any(|child| bracket_fragment_contains_block_color(child, color))
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bracket_fragment_stats(fragments: &[GentufaBracketFragment]) -> (usize, usize) {
        let mut count = 0;
        let mut max_depth = 0;
        let mut stack = fragments
            .iter()
            .map(|fragment| (fragment, 1usize))
            .collect::<Vec<_>>();
        while let Some((fragment, depth)) = stack.pop() {
            count += 1;
            max_depth = max_depth.max(depth);
            if let GentufaBracketFragment::Span { children, .. } = fragment {
                stack.extend(children.iter().map(|child| (child, depth + 1)));
            }
        }
        (count, max_depth)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn default_gentufa_bracket_fragments_are_flat_for_web_rendering() {
        let success = run_on_normal_stack(|| parse_success(DEFAULT_GENTUFA_TEXT));
        let (count, max_depth) = bracket_fragment_stats(&success.bracket_fragments);
        assert_eq!(
            bracket_fragment_text(&success.bracket_fragments),
            success.brackets_text
        );
        assert!(
            max_depth <= 2,
            "bracket fragment tree is too deep for wasm/browser rendering: count={count}, max_depth={max_depth}",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn wordless_gentufa_keeps_empty_web_projection() {
        for text in ["y", "mi klama sa y"] {
            let result = parse_gentufa_indexed_for_web(
                &IndexedSource::borrowed(text),
                &GentufaWebOptions::default(),
            );
            let GentufaWebResult::Success(success) = result else {
                panic!("{text}: {result:?}")
            };
            assert!(success.brackets_text.is_empty(), "{text}");
            assert!(success.bracket_fragments.is_empty(), "{text}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn blank_input_returns_blank() {
        let request = GentufaWebRequest {
            text: "  \n ".to_owned(),
            options: GentufaWebOptions::default(),
        };
        assert_eq!(
            parse_gentufa_indexed_for_web(
                &jbotci_source::IndexedSource::borrowed(&request.text),
                &request.options
            ),
            GentufaWebResult::Blank
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn simple_parse_builds_blocks_and_tree_rows() {
        let request = GentufaWebRequest {
            text: "mi klama".to_owned(),
            options: GentufaWebOptions::default(),
        };
        let result = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        );
        let GentufaWebResult::Success(success) = result else {
            panic!("expected successful parse");
        };
        assert!(!success.blocks_layout.blocks.is_empty());
        assert!(!success.tree_rows.is_empty());
        assert!(pronunciation_text(&success.ipa_text).contains("ˈkla.ma"));
        assert!(success.surface_text.contains("mi"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valid_zohoi_warning_uses_the_parser_mapping_in_analysis_and_web_success() {
        const SOURCE: &str = "mi cusku zo'oi kitten";

        let options = GentufaWebOptions::default();
        let morphology = analyze_gentufa_morphology_indexed(
            &jbotci_source::IndexedSource::borrowed(SOURCE),
            &options,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("the built-in default dialect must compile");
        let analysis = complete_gentufa_indexed_analysis(
            &jbotci_source::IndexedSource::borrowed(SOURCE),
            &options,
            morphology,
            &jbotci_interrupt::CancellationToken::never(),
        );
        let expected = match analysis.parse.as_data() {
            data!(SyntaxRecoveryParse::Valid { parse }) => {
                assert_eq!(parse.warnings.len(), 1);
                assert_eq!(
                    parse.warnings[0].kind,
                    jbotci_syntax::ExperimentalConstruct::ExperimentalZohOiQuote,
                );
                parse.warnings[0].to_indexed_diagnostic(
                    Some(SourceId("<web-input>".to_owned())),
                    &IndexedSource::borrowed(SOURCE),
                )
            }
            data!(SyntaxRecoveryParse::Recovered { parse }) => {
                panic!(
                    "warning-bearing source must parse cleanly: {:?}",
                    parse.errors
                )
            }
            data!(SyntaxRecoveryParse::InvalidPreparedTokenOrder { error }) => panic!("{error}"),
            data!(SyntaxRecoveryParse::Interrupted) => {
                panic!("warning-bearing source must not be interrupted")
            }
        };

        assert_eq!(analysis.diagnostics, vec![expected.clone()]);
        assert_eq!(parse_success(SOURCE).diagnostics, vec![expected]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn valid_diagnostics_order_morphology_before_generated_syntax_warnings() {
        const SOURCE: &str = "mi cusku zo'oi kitten la kuenias";
        let options = GentufaWebOptions::default();
        let morphology = analyze_gentufa_morphology_indexed(
            &jbotci_source::IndexedSource::borrowed(SOURCE),
            &options,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("the built-in default dialect must compile");
        assert!(morphology.morphology.errors.is_empty());
        assert_eq!(
            morphology
                .diagnostics()
                .iter()
                .map(|diagnostic| diagnostic.code.as_str())
                .collect::<Vec<_>>(),
            vec!["morphology.warning.experimental-cgv"],
        );

        let syntax_only = analyze_gentufa_indexed_syntax_diagnostics_for_words(
            SyntaxParseEntry::Text,
            &jbotci_source::IndexedSource::borrowed(SOURCE),
            &options,
            &morphology,
            &morphology.morphology.words,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("a never token does not stop the parse");
        assert_eq!(
            syntax_only
                .iter()
                .map(|diagnostic| diagnostic.code.as_str())
                .collect::<Vec<_>>(),
            vec!["syntax.warning.experimental-zoh-oi-quote"],
        );

        let analysis = complete_gentufa_indexed_analysis(
            &jbotci_source::IndexedSource::borrowed(SOURCE),
            &options,
            morphology,
            &jbotci_interrupt::CancellationToken::never(),
        );
        assert!(matches!(
            analysis.parse.as_data(),
            data!(SyntaxRecoveryParse::Valid { .. })
        ));
        assert_eq!(
            analysis
                .diagnostics
                .iter()
                .map(|diagnostic| diagnostic.code.as_str())
                .collect::<Vec<_>>(),
            vec![
                "morphology.warning.experimental-cgv",
                "syntax.warning.experimental-zoh-oi-quote",
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn warning_free_valid_source_keeps_all_diagnostic_surfaces_empty() {
        const SOURCE: &str = "mi klama";
        let options = GentufaWebOptions::default();
        let morphology = analyze_gentufa_morphology_indexed(
            &jbotci_source::IndexedSource::borrowed(SOURCE),
            &options,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("the built-in default dialect must compile");
        assert!(morphology.diagnostics().is_empty());
        assert!(
            analyze_gentufa_indexed_syntax_diagnostics_for_words(
                SyntaxParseEntry::Text,
                &jbotci_source::IndexedSource::borrowed(SOURCE),
                &options,
                &morphology,
                &morphology.morphology.words,
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("a never token does not stop the parse")
            .is_empty()
        );

        let analysis = complete_gentufa_indexed_analysis(
            &jbotci_source::IndexedSource::borrowed(SOURCE),
            &options,
            morphology,
            &jbotci_interrupt::CancellationToken::never(),
        );
        let data!(SyntaxRecoveryParse::Valid { parse }) = analysis.parse.as_data() else {
            panic!("warning-free source must parse cleanly")
        };
        assert!(parse.warnings.is_empty());
        assert!(analysis.diagnostics.is_empty());
        assert!(parse_success(SOURCE).diagnostics.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_diagnostics_keep_errors_then_morphology_then_syntax_warnings() {
        const SOURCE: &str = "mi ku i do .i mi cusku zo'oi kitten .i la kuenias cu klama";
        let options = GentufaWebOptions::default();
        let morphology = analyze_gentufa_morphology_indexed(
            &jbotci_source::IndexedSource::borrowed(SOURCE),
            &options,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("the built-in default dialect must compile");
        assert!(morphology.morphology.errors.is_empty());
        assert_eq!(
            morphology
                .diagnostics()
                .iter()
                .map(|diagnostic| diagnostic.code.as_str())
                .collect::<Vec<_>>(),
            vec!["morphology.warning.experimental-cgv"],
        );

        let syntax_only = analyze_gentufa_indexed_syntax_diagnostics_for_words(
            SyntaxParseEntry::Text,
            &jbotci_source::IndexedSource::borrowed(SOURCE),
            &options,
            &morphology,
            &morphology.morphology.words,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("a never token does not stop the parse");
        let syntax_warning_index = syntax_only
            .iter()
            .position(|diagnostic| diagnostic.code == "syntax.warning.experimental-zoh-oi-quote")
            .expect("recovery must preserve the generated syntax warning");
        assert!(syntax_warning_index > 0);
        assert!(
            syntax_only[..syntax_warning_index]
                .iter()
                .all(|diagnostic| {
                    diagnostic.phase == DiagnosticPhase::Syntax
                        && diagnostic.severity == DiagnosticSeverity::Error
                })
        );
        assert!(
            syntax_only[syntax_warning_index..]
                .iter()
                .all(|diagnostic| {
                    diagnostic.phase == DiagnosticPhase::Syntax
                        && diagnostic.severity == DiagnosticSeverity::Warning
                })
        );

        let syntax_error_count = syntax_warning_index;
        let analysis = complete_gentufa_indexed_analysis(
            &jbotci_source::IndexedSource::borrowed(SOURCE),
            &options,
            morphology,
            &jbotci_interrupt::CancellationToken::never(),
        );
        assert!(matches!(
            analysis.parse.as_data(),
            data!(SyntaxRecoveryParse::Recovered { .. })
        ));
        assert!(
            analysis.diagnostics[..syntax_error_count]
                .iter()
                .all(|diagnostic| {
                    diagnostic.phase == DiagnosticPhase::Syntax
                        && diagnostic.severity == DiagnosticSeverity::Error
                })
        );
        assert_eq!(
            analysis.diagnostics[syntax_error_count].code,
            "morphology.warning.experimental-cgv",
        );
        assert_eq!(
            analysis.diagnostics[syntax_error_count + 1].code,
            "syntax.warning.experimental-zoh-oi-quote",
        );
        assert_eq!(analysis.diagnostics.len(), syntax_error_count + 2);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn composite_morphology_surfaces_in_web_blocks_and_tree_rows() {
        let quote = parse_success("mi klama zoi gy house gy");
        let quote_leaves = quote
            .blocks_layout
            .blocks
            .iter()
            .filter(|block| block.is_leaf && block.role.is_normal())
            .map(|block| block.display_text.as_str())
            .collect::<Vec<_>>();
        assert_eq!(
            quote_leaves,
            vec!["mi", "kláma", "zoĭ", "gy", "house", "gy"]
        );
        assert_eq!(
            quote.brackets_text.replace('\u{200a}', ""),
            "(mi [kláma {zoĭ gy house gy}])"
        );
        assert_eq!(
            bracket_fragment_text(&quote.bracket_fragments),
            quote.brackets_text
        );
        for component in ["zoĭ", "gy", "house"] {
            assert!(quote.tree_rows.iter().any(|row| {
                row.cells
                    .iter()
                    .any(|cell| cell.is_word && cell.text == component)
            }));
        }

        let compound = parse_success("mi bakni zei kanla");
        let compound_leaves = compound
            .blocks_layout
            .blocks
            .iter()
            .filter(|block| block.is_leaf && block.role.is_normal())
            .collect::<Vec<_>>();
        assert_eq!(
            compound_leaves
                .iter()
                .map(|block| block.display_text.as_str())
                .collect::<Vec<_>>(),
            vec!["mi", "bákni", "zeĭ", "kánla"]
        );
        for component in ["bákni", "zeĭ", "kánla"] {
            assert!(compound.tree_rows.iter().any(|row| {
                row.cells
                    .iter()
                    .any(|cell| cell.is_word && cell.text == component)
            }));
        }
        assert_eq!(
            compound.brackets_text.replace('\u{200a}', ""),
            "(mi [bákni zeĭ kánla])"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_web_blocks_keep_statements_around_exact_skipped_slot() {
        let success = parse_success("mi ku i do");
        let mi = success
            .blocks_layout
            .blocks
            .iter()
            .find(|block| block.is_leaf && block.role.is_normal() && block.raw_text == "mi")
            .expect("mi statement leaf");
        let do_block = success
            .blocks_layout
            .blocks
            .iter()
            .find(|block| block.is_leaf && block.role.is_normal() && block.raw_text == "do")
            .expect("do statement leaf");
        let errors = recovered_error_blocks(&success);

        assert_eq!(errors.len(), 1, "{:#?}", success.blocks_layout);
        assert_eq!(web_block_byte_range(mi), (0, 2));
        assert_eq!(web_block_byte_range(errors[0]), (3, 5));
        assert_eq!(errors[0].raw_text, "ku");
        assert_eq!(errors[0].display_text, "ku");
        assert_eq!(web_block_byte_range(do_block), (8, 10));
        assert_eq!(mi.col + mi.col_span, errors[0].col);
        assert!(do_block.col > errors[0].col);
        assert!(
            do_block
                .ancestors
                .iter()
                .any(|ancestor| ancestor == "FollowingParagraphStatement")
        );
        assert_eq!(success.diagnostics.len(), 1);
        assert_eq!(
            diagnostic_primary_byte_range(&success.diagnostics[0]),
            (3, 5)
        );
        assert!(bracket_fragments_contain_role(
            &success.bracket_fragments,
            GentufaBlockRole::Error
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_web_blocks_keep_prefix_before_zero_width_markers() {
        let success = parse_success("mi viska lo");
        let normal_ranges = success
            .blocks_layout
            .blocks
            .iter()
            .filter(|block| block.is_leaf && block.role.is_normal())
            .map(|block| {
                (
                    block.raw_text.as_str(),
                    web_block_byte_range(block),
                    block.col,
                )
            })
            .collect::<Vec<_>>();
        let markers = recovered_error_blocks(&success);

        assert!(
            normal_ranges
                .iter()
                .any(|entry| entry.0 == "mi" && entry.1 == (0, 2))
        );
        assert!(
            normal_ranges
                .iter()
                .any(|entry| entry.0 == "viska" && entry.1 == (3, 8))
        );
        let lo = normal_ranges
            .iter()
            .find(|entry| entry.0 == "lo" && entry.1 == (9, 11))
            .expect("lo prefix leaf");
        assert_eq!(markers.len(), 1, "{markers:#?}");
        assert_eq!(success.brackets_text.matches("‼‼").count(), 1);
        assert_eq!(
            success
                .tree_rows
                .iter()
                .filter(|row| row.label == "Error")
                .count(),
            1
        );
        assert!(markers.iter().all(|marker| {
            web_block_byte_range(marker) == (11, 11)
                && marker.raw_text.is_empty()
                && marker.display_text.is_empty()
                && marker.col >= lo.2 + 1
        }));
        assert_eq!(success.diagnostics.len(), 1);
        assert_eq!(
            diagnostic_primary_byte_range(&success.diagnostics[0]),
            (11, 11)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_web_error_indexes_resolve_all_diagnostic_spans() {
        let success = parse_success("mi ku i do ku i mi klama");
        let errors = recovered_error_blocks(&success);

        assert_eq!(errors.len(), 2, "{errors:#?}");
        assert_eq!(success.diagnostics.len(), 2, "{:#?}", success.diagnostics);
        assert_eq!(web_block_byte_range(errors[0]), (3, 5));
        assert_eq!(web_block_byte_range(errors[1]), (11, 13));
        for block in errors {
            let error_index = block.error_index.expect("error block diagnostic index");
            let diagnostic = success
                .diagnostics
                .get(error_index)
                .expect("error index resolves in web diagnostics");
            assert_eq!(diagnostic.severity, DiagnosticSeverity::Error);
            assert_eq!(
                web_block_byte_range(block),
                diagnostic_primary_byte_range(diagnostic)
            );
        }
        assert!(
            success
                .blocks_layout
                .blocks
                .iter()
                .all(|block| block.ref_markers.is_empty())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_nested_statement_result_stays_bounded() {
        // Parse, project, serialize, verify, and drop the full recovered result
        // on an explicitly allocated 2 MiB native thread.
        let handle = std::thread::Builder::new()
            .name("cadga-recovered-2mib".to_owned())
            .stack_size(2 * 1024 * 1024)
            .spawn(|| {
                recovered_nested_statement_result_body();
            })
            .expect("spawn 2 MiB thread for recovered web pipeline test");
        handle
            .join()
            .unwrap_or_else(|payload| std::panic::resume_unwind(payload));
    }

    #[requires(true)]
    #[ensures(true)]
    fn recovered_nested_statement_result_body() {
        let success = parse_success(
            "cadga fa lo nu ro lo prenu goi ko'a cu troci lo nu ko'a tarti lo lo ka ce'u xendo ije cnikansa ro lo jmive kei ta'i lo racli",
        );
        let (fragment_count, fragment_depth) = bracket_fragment_stats(&success.bracket_fragments);
        let serialized_len = serde_json::to_vec(&success)
            .expect("serialize recovered web result")
            .len();

        let errors = recovered_error_blocks(&success);
        assert_eq!(errors.len(), 2, "{errors:#?}");
        assert_eq!(
            errors
                .iter()
                .map(|error| web_block_byte_range(error))
                .collect::<Vec<_>>(),
            [(62, 81), (107, 110)]
        );
        assert_eq!(success.diagnostics.len(), 2, "{:#?}", success.diagnostics);
        assert_eq!(
            success
                .diagnostics
                .iter()
                .map(diagnostic_primary_byte_range)
                .collect::<Vec<_>>(),
            [(82, 83), (107, 110)]
        );
        assert!(success.blocks_layout.blocks.len() < 200);
        assert!(success.tree_rows.len() < 200);
        assert!(success.blocks_layout.max_row < 64);
        assert!(success.blocks_layout.max_col < 128);
        assert!(
            success
                .blocks_layout
                .blocks
                .iter()
                .map(|block| block.row_span)
                .max()
                .unwrap_or(0)
                < 64
        );
        assert!(
            success
                .blocks_layout
                .blocks
                .iter()
                .map(|block| block.col_span)
                .max()
                .unwrap_or(0)
                < 128
        );
        assert!(fragment_count < 500, "fragment count: {fragment_count}");
        assert!(fragment_depth < 64, "fragment depth: {fragment_depth}");
        assert!(
            serialized_len < 200_000,
            "serialized bytes: {serialized_len}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn own_output_web_round_trip_and_cancellation() {
        let cadga = "cadga fa lo nu ro lo prenu goi ko'a cu troci lo nu ko'a tarti lo lo ka ce'u xendo ije cnikansa ro lo jmive kei ta'i lo racli";
        let request = GentufaWebRequest {
            text: cadga.to_owned(),
            options: GentufaWebOptions::default(),
        };
        let result = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        );
        assert!(
            matches!(result, GentufaWebResult::Success(_)),
            "web gentufa produces a structured result"
        );
        let json = serde_json::to_string(&result).expect("serialize GentufaWebResult");
        let decoded: GentufaWebResult =
            serde_json::from_str(&json).expect("round-trip GentufaWebResult");
        // Source IDs are local metadata and do not cross the wire.
        assert_eq!(
            serde_json::to_string(&decoded).expect("serialize decoded result"),
            json
        );

        let mut tiny_buf = [0u8; 4];
        let write_err = serde_json::to_writer(std::io::Cursor::new(&mut tiny_buf[..]), &result);
        assert!(write_err.is_err(), "serializer reports short-buffer error");
        drop(decoded);
        drop(result);

        let request = GentufaWebRequest {
            text: cadga.to_owned(),
            options: GentufaWebOptions::default(),
        };
        let token = CancellationToken::trip_after_checks(100);
        let cancelled = parse_gentufa_for_web_with_limits(&request, None, &token)
            .expect_err("mid-parse trip interrupts cadga web compute");
        assert!(cancelled.is_interrupted());
        drop(cancelled);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_errors_return_complete_list_and_suppress_syntax() {
        let request = GentufaWebRequest {
            text: "mi @@@ do ### mi".to_owned(),
            options: GentufaWebOptions::default(),
        };
        let GentufaWebResult::Error(error) = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        ) else {
            panic!("morphology errors must not produce a recovered syntax result");
        };
        let diagnostics = error
            .diagnostics
            .iter()
            .map(|diagnostic| {
                (
                    diagnostic.phase,
                    diagnostic.code.as_str(),
                    diagnostic_primary_byte_range(diagnostic),
                )
            })
            .collect::<Vec<_>>();

        assert_eq!(error.phase, Some(DiagnosticPhase::Morphology));
        assert_eq!(
            diagnostics,
            vec![
                (
                    DiagnosticPhase::Morphology,
                    "morphology.invalid-character",
                    (3, 4),
                ),
                (
                    DiagnosticPhase::Morphology,
                    "morphology.invalid-character",
                    (10, 11),
                ),
            ]
        );
        assert!(
            error
                .diagnostics
                .iter()
                .all(|diagnostic| diagnostic.phase != DiagnosticPhase::Syntax)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_first_valid_results_are_byte_identical_to_strict_entry_results() {
        let sources = [
            "mi klama",
            "lo mlatu cu viska lo gerku",
            "mi viska lo mlatu ku",
            "mi cusku lu mi'e .djan. li'u",
            "mi klama le zarci i do klama ri",
        ];
        let options = GentufaWebOptions::default();
        let dialect = DialectDefinition::default();
        let morphology_options = MorphologyOptions::default().with_dialect_definition(&dialect);

        for source in sources {
            let source_id = Some(SourceId("<web-input>".to_owned()));
            let morphology =
                jbotci_morphology::segment_words_with_modifiers_with_options_and_source_id_attempt(
                    source,
                    &morphology_options,
                    source_id.clone(),
                )
                .into_data();
            let indexed_source = IndexedSource::borrowed(source);
            let diagnostics = morphology
                .warnings
                .iter()
                .map(|warning| {
                    warning
                        .to_indexed_diagnostic(source_id.clone(), &indexed_source)
                        .expect("morphology warning offsets belong to the parser source")
                })
                .collect::<Vec<_>>();
            let words = morphology
                .result
                .expect("representative fixture has valid morphology");
            let strict_tree =
                jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                    &words,
                    source,
                    &ParseOptions::default().with_dialect_definition(&dialect),
                )
                .expect("representative fixture has valid syntax");
            let strict_result = valid_gentufa_result_for_web(
                source,
                &words,
                &morphology_options,
                strict_tree,
                Default::default(),
                diagnostics,
                &options,
                None,
                &CancellationToken::never(),
            )
            .expect("unrestricted strict-entry result");
            let strict_first_result = {
                let request = GentufaWebRequest {
                    text: source.to_owned(),
                    options: options.clone(),
                };
                parse_gentufa_indexed_for_web(
                    &jbotci_source::IndexedSource::borrowed(&request.text),
                    &request.options,
                )
            };

            assert_eq!(
                serde_json::to_vec(&strict_first_result).expect("serialize strict-first result"),
                serde_json::to_vec(&strict_result).expect("serialize strict-entry result"),
                "serialized web result changed for {source:?}",
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn simple_parse_builds_real_bracket_output() {
        let success = parse_success("mi klama");
        let fragment_text = bracket_fragment_text(&success.bracket_fragments);
        assert_eq!(fragment_text, success.brackets_text);
        assert!(
            success.brackets_text.starts_with('('),
            "{}",
            success.brackets_text
        );
        assert!(
            success.brackets_text.contains("mi"),
            "{}",
            success.brackets_text
        );
        assert!(
            !success.brackets_text.contains("TextSyntax"),
            "{}",
            success.brackets_text
        );
        assert!(
            !success.brackets_text.contains("@["),
            "{}",
            success.brackets_text
        );
        assert!(
            success
                .tree_rows
                .iter()
                .all(|row| row.cells.iter().all(|cell| !cell.text.contains("@[")))
        );
        assert!(success.tree_rows.iter().any(|row| {
            row.cells
                .iter()
                .any(|cell| cell.is_word && cell.text == "kláma")
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn simple_parse_uses_grammar_labels_for_nonleaf_blocks() {
        let success = parse_success("mi klama");
        let nonleaf_labels = success
            .blocks_layout
            .blocks
            .iter()
            .filter(|block| !block.is_leaf)
            .map(|block| block.label.as_str())
            .collect::<Vec<_>>();
        assert!(nonleaf_labels.iter().any(|label| *label == "bridi"));
        assert!(
            nonleaf_labels
                .iter()
                .all(|label| !label.contains("Syntax") && !label.contains("BridiTail")),
            "{nonleaf_labels:?}"
        );
    }

    /// The colors of the decorated spans that wrap the word `word` directly,
    /// in output order.
    #[requires(true)]
    #[ensures(out.len() >= old(out.len()))]
    fn collect_word_span_colors(
        fragments: &[GentufaBracketFragment],
        word: &str,
        out: &mut Vec<Option<String>>,
    ) {
        for fragment in fragments {
            if let GentufaBracketFragment::Span {
                color, children, ..
            } = fragment
            {
                if children.iter().any(|child| {
                    matches!(child, GentufaBracketFragment::Text { text, .. } if text == word)
                }) {
                    out.push(color.clone());
                } else {
                    collect_word_span_colors(children, word, out);
                }
            }
        }
    }

    /// Two words with the same range and text in different runs of the mekso
    /// view keep their own blocks. The dialect expands `xy` to `li pa e li pa`,
    /// so both `pa` words carry the range of `xy` and each one is a formula.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mekso_runs_keep_distinct_blocks_for_same_range_words() {
        let success = parse_success_with_options(
            "mi dunli xy",
            GentufaWebOptions {
                dialect: Some("((xy -> li pa e li pa))".to_owned()),
                ..GentufaWebOptions::default()
            },
        );
        let pa_blocks = success
            .blocks_layout
            .blocks
            .iter()
            .filter(|block| block.is_leaf && block.display_text == "pa")
            .collect::<Vec<_>>();
        assert_eq!(pa_blocks.len(), 2, "{pa_blocks:?}");
        assert_eq!(pa_blocks[0].span, pa_blocks[1].span);
        assert_ne!(pa_blocks[0].color, pa_blocks[1].color);

        let mut plain = Vec::new();
        collect_word_span_colors(&success.plain_fragments, "pa", &mut plain);
        let presentation = success.mekso_presentation.as_ref().expect("mekso view");
        let mut formulas = 0;
        let mut mekso = Vec::new();
        for run in &presentation.runs {
            match run.as_data() {
                data!(GentufaMeksoRun::Plain { fragments }) => {
                    collect_word_span_colors(fragments, "pa", &mut mekso);
                }
                data!(GentufaMeksoRun::Formula { original, .. }) => {
                    formulas += 1;
                    collect_word_span_colors(original, "pa", &mut mekso);
                }
            }
        }
        assert_eq!(formulas, 2, "{presentation:?}");
        assert_eq!(
            plain,
            pa_blocks
                .iter()
                .map(|block| Some(block.color.clone()))
                .collect::<Vec<_>>()
        );
        assert_eq!(mekso, plain);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn elided_terminators_only_render_when_requested() {
        let hidden = parse_success("mi klama");
        assert!(
            hidden
                .blocks_layout
                .blocks
                .iter()
                .all(|block| !block.role.is_elided())
        );
        assert!(
            hidden
                .tree_rows
                .iter()
                .flat_map(|row| row.cells.iter())
                .all(|cell| !cell.role.is_elided())
        );

        let request = GentufaWebRequest {
            text: "mi klama".to_owned(),
            options: GentufaWebOptions {
                show_elided: true,
                ..GentufaWebOptions::default()
            },
        };
        let GentufaWebResult::Success(shown) = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        ) else {
            panic!("expected successful parse");
        };
        assert!(shown.tree_rows.iter().any(|row| {
            row.cells
                .iter()
                .any(|cell| cell.is_word && cell.role.is_elided() && cell.text == "vaŭ")
                && !row.glosses.is_empty()
                && row.definition.is_some()
        }));
        assert!(
            bracket_fragments_contain_tooltip_for(&shown.bracket_fragments, "vau"),
            "{:?}",
            shown.bracket_fragments
        );
        let elided_block_labels = shown
            .blocks_layout
            .blocks
            .iter()
            .filter(|block| block.is_leaf && block.role.is_elided())
            .map(|block| block.label.clone())
            .collect::<Vec<_>>();
        assert!(
            elided_block_labels.iter().any(|label| label == "vaŭ"),
            "{elided_block_labels:?}"
        );
        let vau_block = shown
            .blocks_layout
            .blocks
            .iter()
            .find(|block| block.is_leaf && block.role.is_elided() && block.label == "vaŭ")
            .expect("vau elided block");
        assert!(!vau_block.glosses.is_empty());
        assert!(vau_block.definition.is_some());
        assert_eq!(
            vau_block.tooltip.as_ref().map(|card| card.href.as_str()),
            Some("/vlacku/vau")
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_elided_fragment_cards<'a>(
        fragments: &'a [GentufaBracketFragment],
        enclosing: Option<&'a DictionaryTooltipCard>,
        cards: &mut Vec<(&'a str, Option<&'a DictionaryTooltipCard>)>,
    ) {
        for fragment in fragments {
            match fragment {
                GentufaBracketFragment::Text { text, role } if role.is_elided() => {
                    cards.push((text.as_str(), enclosing));
                }
                GentufaBracketFragment::Text { .. } => {}
                GentufaBracketFragment::Span {
                    tooltip, children, ..
                } => collect_elided_fragment_cards(children, tooltip.as_ref(), cards),
            }
        }
    }

    /// The card of an elided word follows the word, not its letters (#1450).
    /// In Cyrillic, a search for the shown letters of `vau` found another entry.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn elided_words_keep_their_dictionary_entry_in_every_view() {
        let plain = PhonemeRenderOptions {
            mark_stress: jbotci_output::StressMark::None,
            mark_glides: jbotci_output::GlideMark::None,
        };
        let marked = PhonemeRenderOptions::default();
        for (orthography, phonemes, vau, boi) in [
            (GentufaOrthography::Latin, marked, "vaŭ", "boĭ"),
            (GentufaOrthography::Latin, plain, "vau", "boi"),
            (GentufaOrthography::Cyrillic, marked, "ваў", "бой"),
            (GentufaOrthography::Cyrillic, plain, "ваў", "бой"),
            (
                GentufaOrthography::Zbalermorna,
                marked,
                "\u{ed93}\u{eda9}",
                "\u{ed90}\u{eda8}",
            ),
        ] {
            // The second text has a compound. The third is a recovered
            // parse. Each of the last two closes two words at one position.
            for (text, expected) in [
                ("mi klama", vec![("vau", vau)]),
                ("mi pa moi klama", vec![("vau", vau)]),
                ("mi klama toi", vec![("vau", vau)]),
                ("mi klama gi'e cadzu", vec![("vau", vau); 3]),
                (
                    "li ro da broda",
                    vec![("boi", boi), ("lo'o", ""), ("vau", vau)],
                ),
            ] {
                for show_compounds in [false, true] {
                    let context = format!("{text:?} {orthography:?} compounds={show_compounds}");
                    let success = parse_success_with_options(
                        text,
                        GentufaWebOptions {
                            orthography,
                            phonemes,
                            show_elided: true,
                            show_compounds,
                            ..GentufaWebOptions::default()
                        },
                    );
                    let mut blocks = success
                        .blocks_layout
                        .blocks
                        .iter()
                        .filter(|block| block.is_leaf && block.role.is_elided())
                        .collect::<Vec<_>>();
                    blocks.sort_by_key(|block| block.col);
                    assert_eq!(blocks.len(), expected.len(), "{context}");
                    for (block, (word, shown)) in blocks.iter().zip(&expected) {
                        if !shown.is_empty() {
                            assert_eq!(block.display_text, *shown, "{context}");
                            assert_eq!(block.label, *shown, "{context}");
                        }
                        assert!(block.raw_text.is_empty(), "{context}");
                        assert!(block.word_key.is_none(), "{context}");
                        let card = block.tooltip.as_ref().expect("elided card");
                        assert_eq!(card.word, *word, "{context}");
                        assert_eq!(block.glosses, card.glosses, "{context}");
                        if *word == "vau" {
                            assert_eq!(card.href, "/vlacku/vau", "{context}");
                            assert_eq!(block.glosses, ["end simple bridi"], "{context}");
                        }
                    }
                    // Each elided block has exactly one row, in the same order.
                    let rows = success
                        .tree_rows
                        .iter()
                        .filter(|row| row.cells.iter().any(|cell| cell.role.is_elided()))
                        .collect::<Vec<_>>();
                    assert_eq!(
                        rows.iter().map(|row| row.node_id).collect::<Vec<_>>(),
                        blocks
                            .iter()
                            .map(|block| block_id_number(&block.block_id))
                            .collect::<Vec<_>>(),
                        "{context}"
                    );
                    for (row, block) in rows.iter().zip(&blocks) {
                        assert_eq!(row.glosses, block.glosses, "{context}");
                        assert_eq!(row.cells[0].text, block.display_text, "{context}");
                    }
                    for fragments in [&success.bracket_fragments, &success.plain_fragments] {
                        let mut cards = Vec::new();
                        collect_elided_fragment_cards(fragments, None, &mut cards);
                        assert_eq!(cards.len(), expected.len(), "{context}");
                        for ((text, card), (word, shown)) in cards.into_iter().zip(&expected) {
                            assert!(shown.is_empty() || text == *shown, "{context}: {text}");
                            assert_eq!(
                                card.map(|card| card.word.as_str()),
                                Some(*word),
                                "{context}"
                            );
                        }
                    }
                }
            }
        }
    }

    /// An elided terminator has the card that the same typed word has.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn each_elidable_terminator_has_the_card_of_the_typed_word() {
        for terminator in jbotci_syntax::generated_model::GENERATED_MODEL_ELIDABLE_TERMINATORS {
            let text = terminator.cmavo.canonical_text();
            let supplied = jbotci_output::supplied_terminator(jbotci_tree::FieldRef::new(
                Some(terminator.field),
                0,
                false,
            ))
            .expect("elidable field");
            let words = jbotci_morphology::segment_words_with_modifiers(text).expect("typed word");
            let typed =
                dictionary_annotations_for_words(jbotci_dictionary_data::english(), &words, "");
            assert_eq!(
                dictionary_tooltip_for_word_key("", &supplied.key),
                typed
                    .into_iter()
                    .next()
                    .and_then(|annotation| annotation.tooltip),
                "{text}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tree_rows_follow_the_block_hierarchy_in_preorder() {
        // `lo zarci ku` is a branch under the description; the elided `vau`
        // that follows it is a sibling of the description under the bridi
        // tail, never a parent of the branch before it.
        let success = parse_success_with_options(
            "mi klama lo zarci",
            GentufaWebOptions {
                show_elided: true,
                ..GentufaWebOptions::default()
            },
        );
        let rows = &success.tree_rows;
        let shape = rows
            .iter()
            .map(|row| {
                let parent = row.parent_id.and_then(|parent_id| {
                    rows.iter()
                        .find(|candidate| candidate.node_id == parent_id)
                        .map(|parent| parent.label.as_str())
                });
                (row.label.as_str(), row.depth, parent, row.has_children)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            shape,
            vec![
                ("bridi", 0, None, true),
                ("mi", 1, Some("bridi"), false),
                ("bridi tail", 1, Some("bridi"), true),
                ("kláma", 2, Some("bridi tail"), false),
                ("description", 2, Some("bridi tail"), true),
                ("lo", 3, Some("description"), false),
                ("zárci", 3, Some("description"), false),
                ("ku", 3, Some("description"), false),
                ("vaŭ", 2, Some("bridi tail"), false),
            ]
        );
        for (index, row) in rows.iter().enumerate() {
            if let Some(parent_id) = row.parent_id {
                let parent_index = rows
                    .iter()
                    .position(|candidate| candidate.node_id == parent_id)
                    .expect("parent row exists");
                assert!(parent_index < index, "parents precede children");
                assert_eq!(rows[parent_index].depth + 1, row.depth);
            }
            assert_eq!(row.guides.len(), row.depth);
            let block = success
                .blocks_layout
                .blocks
                .iter()
                .find(|block| block_id_number(&block.block_id) == row.node_id)
                .expect("row block");
            assert_eq!(block.row, row.depth, "grid row is the tree depth");
            assert_eq!(
                row.has_children,
                rows.iter()
                    .any(|candidate| candidate.parent_id == Some(row.node_id))
            );
        }
        let elided = rows
            .iter()
            .filter(|row| row.cells.iter().any(|cell| cell.role.is_elided()))
            .map(|row| (row.label.as_str(), row.has_children))
            .collect::<Vec<_>>();
        assert_eq!(elided, vec![("ku", false), ("vaŭ", false)]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tree_rows_place_elided_terminators_after_preceding_source_text() {
        let success = parse_success_with_options(
            "cadga fa lonu mi klama kei",
            GentufaWebOptions {
                show_elided: true,
                ..GentufaWebOptions::default()
            },
        );
        let rows_for_failure = || {
            success
                .tree_rows
                .iter()
                .map(|row| {
                    (
                        row.label.as_str(),
                        row.cells
                            .iter()
                            .map(|cell| (cell.text.as_str(), cell.role.is_elided()))
                            .collect::<Vec<_>>(),
                    )
                })
                .collect::<Vec<_>>()
        };
        let cadga_row = success
            .tree_rows
            .iter()
            .position(|row| {
                row.cells
                    .iter()
                    .any(|cell| !cell.role.is_elided() && cell.text == "cádga")
            })
            .unwrap_or_else(|| panic!("{:?}", rows_for_failure()));
        let first_elided_vau_row = success
            .tree_rows
            .iter()
            .position(|row| {
                row.cells
                    .iter()
                    .any(|cell| cell.role.is_elided() && cell.text == "vaŭ")
            })
            .expect("elided vau row");

        assert!(first_elided_vau_row > cadga_row, "{:?}", rows_for_failure());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn single_synthetic_elided_leaf_keeps_elided_block_metadata() {
        let request = GentufaWebRequest {
            text: "klama cei brode i mi brode do ta'i ny fi'o mleca bervi fe'u i brode".to_owned(),
            options: GentufaWebOptions {
                show_elided: true,
                show_glosses: false,
                ..GentufaWebOptions::default()
            },
        };
        let GentufaWebResult::Success(success) = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        ) else {
            panic!("expected successful parse");
        };
        let elided_blocks = success
            .blocks_layout
            .blocks
            .iter()
            .filter(|block| block.is_leaf && block.role.is_elided())
            .collect::<Vec<_>>();
        assert!(
            !elided_blocks.is_empty(),
            "{:?}",
            success.blocks_layout.blocks
        );
        assert!(
            elided_blocks.iter().all(|block| block.role.is_elided()),
            "{elided_blocks:?}"
        );
        assert!(
            elided_blocks.iter().all(|block| block
                .span
                .is_some_and(|range| range.byte_start == range.byte_end)),
            "{elided_blocks:?}"
        );
        assert!(
            elided_blocks
                .iter()
                .any(|block| block.tooltip.as_ref().is_some()
                    && !block.glosses.is_empty()
                    && block.definition.is_some()),
            "{elided_blocks:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_ipa_shows_the_pause_after_a_letter_name() {
        let request = GentufaWebRequest {
            text: "by klama".to_owned(),
            options: GentufaWebOptions::default(),
        };
        let GentufaWebResult::Success(success) = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        ) else {
            panic!("expected successful parse");
        };
        assert_eq!(pronunciation_text(&success.ipa_text), "bə ˈʔkla.ma");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn simple_parse_builds_v0_style_block_spans() {
        let request = GentufaWebRequest {
            text: "mi klama le zarci".to_owned(),
            options: GentufaWebOptions::default(),
        };
        let result = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        );
        let GentufaWebResult::Success(success) = result else {
            panic!("expected successful parse");
        };
        let leaf_blocks = success
            .blocks_layout
            .blocks
            .iter()
            .filter(|block| block.is_leaf)
            .collect::<Vec<_>>();
        let nonleaf_blocks = success
            .blocks_layout
            .blocks
            .iter()
            .filter(|block| !block.is_leaf)
            .collect::<Vec<_>>();
        assert_eq!(
            pronunciation_text(&success.ipa_text),
            "mi ˈkla.ma le ˈzar.ʃi"
        );
        assert_eq!(success.blocks_layout.max_col, 4);
        assert_eq!(leaf_blocks.len(), 4);
        assert!(
            leaf_blocks
                .iter()
                .all(|block| block.row + block.row_span == success.blocks_layout.max_row)
        );
        assert!(nonleaf_blocks.iter().all(|block| block.row_span == 1));
        assert!(
            success
                .blocks_layout
                .blocks
                .iter()
                .take_while(|block| block.is_leaf)
                .count()
                >= leaf_blocks.len()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reported_fiho_compound_leaves_do_not_span_phantom_bottom_row() {
        let success = parse_success("klama cei brode i mi brode do ta'i ny fi'o mleca bervi fe'u");
        let mleca = success
            .blocks_layout
            .blocks
            .iter()
            .find(|block| block.is_leaf && block.raw_text == "mleca")
            .expect("mleca leaf block");
        let bervi = success
            .blocks_layout
            .blocks
            .iter()
            .find(|block| block.is_leaf && block.raw_text == "bervi")
            .expect("bervi leaf block");

        assert_eq!(success.blocks_layout.max_row, 7);
        assert_eq!(mleca.row_span, 1);
        assert_eq!(bervi.row_span, 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tree_rows_keep_depth_order_color_and_math_label_data() {
        let success = parse_success("mi klama le zarci");
        assert_eq!(success.tree_rows.first().map(|row| row.depth), Some(0));
        assert!(
            success
                .tree_rows
                .iter()
                .all(|row| row.color.starts_with('#'))
        );
        assert!(success.tree_rows.iter().all(|row| !matches!(
            row.label.as_str(),
            "BridiTail" | "AfterthoughtBridiTail" | "BoGroupedBridiTail" | "Selbri"
        )));
        assert!(
            success.tree_rows.iter().all(|row| {
                success.blocks_layout.blocks.iter().any(|block| {
                    block.node_ids.iter().any(|node_id| *node_id == row.node_id)
                        && block.color == row.color
                })
            }),
            "{:?}",
            success.tree_rows
        );
        assert!(success.tree_rows.iter().any(|row| {
            row.guides
                .iter()
                .any(|guide| guide.line_top || guide.line_bottom)
        }));
        assert!(
            success
                .tree_rows
                .iter()
                .flat_map(|row| row.guides.iter())
                .all(|guide| guide.color.starts_with('#'))
        );
        assert!(success.blocks_layout.blocks.iter().any(|block| {
            block.ref_markers.iter().any(|marker| {
                marker.role == ReferenceMarkerRole::Referent
                    && marker.label.stem == "k"
                    && marker.label.slot == Some(ReferenceSlotLabel::Numbered(1))
            })
        }));
        assert!(success.blocks_layout.blocks.iter().any(|block| {
            block.ref_markers.iter().any(|marker| {
                marker.role == ReferenceMarkerRole::Reference
                    && marker.label.stem == "k"
                    && marker.label.slot.is_none()
            })
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bracket_output_inserts_hair_spaces() {
        let success = parse_success("mi klama le zarci");
        assert!(success.brackets_text.contains('\u{200a}'));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_dictionary_annotations_fill_glosses_and_tooltips() {
        let success = parse_success("mi klama");
        let klama_block = success
            .blocks_layout
            .blocks
            .iter()
            .find(|block| block.is_leaf && block.raw_text == "klama")
            .expect("klama leaf block");

        assert!(klama_block.glosses.iter().any(|gloss| gloss == "come"));
        assert!(
            klama_block
                .definition
                .as_deref()
                .is_some_and(|definition| definition.contains("comes/goes"))
        );
        assert_eq!(
            klama_block.tooltip.as_ref().map(|card| card.word.as_str()),
            Some("klama")
        );
        assert!(success.features.glosses);
        assert!(success.features.definitions);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_swapped_cmavo_keep_dictionary_tooltips() {
        for orthography in [GentufaOrthography::Latin, GentufaOrthography::Cyrillic] {
            for (text, dialect, original, replacement) in [
                ("mi klama", "((mi <-> do))", "mi", "do"),
                ("do klama", "((mi <-> do))", "do", "mi"),
                ("le broda cu klama lo brode", "((le <-> lo))", "le", "lo"),
                ("le broda cu klama lo brode", "((le <-> lo))", "lo", "le"),
            ] {
                let success = parse_success_with_options(
                    text,
                    GentufaWebOptions {
                        dialect: Some(dialect.to_owned()),
                        orthography,
                        ..GentufaWebOptions::default()
                    },
                );
                let block = success
                    .blocks_layout
                    .blocks
                    .iter()
                    .find(|block| block.is_leaf && block.raw_text == original)
                    .expect("swapped leaf");
                assert_eq!(
                    block.tooltip.as_ref().map(|card| card.word.as_str()),
                    Some(replacement),
                    "{text}: {orthography:?}"
                );
                assert!(block.definition.is_some());
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_expanded_cmavo_keep_dictionary_tooltips() {
        for orthography in [GentufaOrthography::Latin, GentufaOrthography::Cyrillic] {
            for show_compounds in [false, true] {
                for (text, dialect, expected) in [
                    ("mi klama", "((mi -> do ko))", ["do", "ko"]),
                    ("mi klama", "((mi -> do do))", ["do", "do"]),
                    ("mi klama ku", "((mi -> do ko))", ["do", "ko"]),
                ] {
                    let success = parse_success_with_options(
                        text,
                        GentufaWebOptions {
                            dialect: Some(dialect.to_owned()),
                            orthography,
                            show_compounds,
                            ..GentufaWebOptions::default()
                        },
                    );
                    let leaves = success
                        .blocks_layout
                        .blocks
                        .iter()
                        .filter(|block| block.is_leaf && block.raw_text == "mi")
                        .collect::<Vec<_>>();
                    assert_eq!(leaves.len(), expected.len());
                    for (block, word) in leaves.into_iter().zip(expected) {
                        assert_eq!(
                            block.tooltip.as_ref().map(|card| card.word.as_str()),
                            Some(word),
                            "{text}: {dialect}: {orthography:?}"
                        );
                        assert!(block.definition.is_some());
                    }
                    assert!(
                        success
                            .blocks_layout
                            .blocks
                            .iter()
                            .filter(|block| block.role.is_error())
                            .all(|block| block.tooltip.is_none())
                    );
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_bracket_fragments_are_colored_and_linked() {
        let success = parse_success("mi klama");
        let fragment_text = bracket_fragment_text(&success.bracket_fragments);
        assert_eq!(fragment_text, success.brackets_text);
        assert!(
            bracket_fragments_contain_tooltip_for(&success.bracket_fragments, "klama"),
            "{:?}",
            success.bracket_fragments
        );
        assert!(
            bracket_fragments_contain_block_color(
                &success.bracket_fragments,
                &success
                    .blocks_layout
                    .blocks
                    .iter()
                    .find(|block| block.is_leaf && block.raw_text == "klama")
                    .expect("klama block")
                    .color,
            ),
            "{:?}",
            success.bracket_fragments
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_tooltips_return_none_for_blank_input() {
        for blank in ["", " ", "\t\n"] {
            assert!(
                dictionary_tooltip_for_word("", blank).is_none(),
                "{blank:?}"
            );
            assert!(
                dictionary_tooltip_for_rafsi("", blank).is_none(),
                "{blank:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_tooltip_for_word_contains_vlacku_card_content() {
        let shared = dictionary_tooltip_for_word("", "gaurki'u").expect("shared-key tooltip");
        assert_eq!(shared.word, "gaurki'u");
        assert_eq!(shared.votes, VlackuVoteDisplay::Known("+1".to_owned()));
        for word in ["gaurkihu", "gaurki\u{02bc}u", "gaurki\u{2019}u"] {
            let card = dictionary_tooltip_for_word("", word).expect("apostrophe tooltip");
            assert_eq!(card.word, "gaurki'u", "{word}");
            assert_eq!(card.votes, VlackuVoteDisplay::Known("+1".to_owned()));
        }

        let card = dictionary_tooltip_for_word("", "klama").expect("klama tooltip");
        assert_eq!(card.word, "klama");
        assert!(card.glosses.iter().any(|gloss| gloss == "come"));
        assert!(!card.definition.is_empty());
        assert!(matches!(card.votes, VlackuVoteDisplay::Known(_)));
        assert_eq!(card.href, "/vlacku/klama");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn missing_lujvo_tooltips_keep_one_card_per_entry_in_source_order() {
        for (word, expected) in [
            ("klabajra", &["klama", "bajra"][..]),
            ("klamybajra", &["klama", "bajra"][..]),
            ("klaklama", &["klama"][..]),
            ("brodau", &["xebro", "darlu"][..]),
            ("blable", &["blanu", "ruble"][..]),
        ] {
            let card = dictionary_tooltip_for_word("/tools", word).expect("lujvo tooltip");
            assert!(!card.known, "{word}");
            assert!(card.definition.is_empty(), "{word}");
            assert_eq!(
                card.components
                    .iter()
                    .map(|component| component.card.word.as_str())
                    .collect::<Vec<_>>(),
                expected,
                "{word}"
            );
            for component in &card.components {
                assert!(component.card.known, "{word}");
                assert!(!component.card.definition.is_empty(), "{word}");
                assert_eq!(
                    component.card.href,
                    format!("/tools/vlacku/{}", component.card.word)
                );
                assert!(component.card.components.is_empty());
            }
            let json = serde_json::to_string(&card).unwrap();
            assert_eq!(
                serde_json::from_str::<DictionaryTooltipCard>(&json).unwrap(),
                card
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tooltip_keeps_both_entries_with_the_same_normalized_spelling() {
        let dictionary = jbotci_dictionary_data::english();
        let expected = dictionary
            .lookup_rafsi(&jbotci_dictionary::LookupKey::from_stored("onj"))
            .collect::<Vec<_>>();
        assert_eq!(
            expected
                .iter()
                .map(|source| source.entry.user.username)
                .collect::<Vec<_>>(),
            ["lakanro", "ractu"],
        );
        let card = dictionary_tooltip_for_word("", "onjykla").expect("lujvo tooltip");
        let piece = &card.decomposition[0];
        assert_eq!(piece.sources.len(), expected.len());
        for (index, matched) in expected.iter().enumerate() {
            assert_eq!(piece.sources[index].entry_index, Some(matched.entry_index));
            let expected_card = dictionary_entry_card(dictionary, matched.entry, Some(1.0), true);
            let expected_card = dictionary_tooltip_card_without_components("", expected_card);
            assert_eq!(card.components[index].card, expected_card);
            assert_eq!(
                dictionary_tooltip_for_entry("", matched.entry_index).unwrap(),
                expected_card
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tooltip_components_keep_one_card_per_entry_in_rank_order() {
        for (word, expected) in [
            ("ierxyierxykla", &["ierxi", "klama"][..]),
            ("ierxyierxi", &["ierxi"][..]),
            ("cticti", &["citka"][..]),
        ] {
            let card = dictionary_tooltip_for_word("", word).expect("lujvo tooltip");
            assert_eq!(
                card.components
                    .iter()
                    .map(|component| component.card.word.as_str())
                    .collect::<Vec<_>>(),
                expected,
                "{word}"
            );
        }
        // `klakla` is an attested lujvo. A known lujvo keeps its own card and
        // does not repeat the gismu behind an ordinary rafsi.
        let known = dictionary_tooltip_for_word("", "klakla").expect("attested lujvo");
        assert!(known.known);
        assert!(known.components.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn known_lujvo_leaf_tooltips_match_reference_cards() {
        for word in ["itku'ilybau", "almybo'o"] {
            let text = format!("mi {word}");
            let GentufaWebResult::Success(success) = ({
                let request = GentufaWebRequest {
                    text: text.clone(),
                    options: GentufaWebOptions::default(),
                };
                parse_gentufa_indexed_for_web(
                    &jbotci_source::IndexedSource::borrowed(&request.text),
                    &request.options,
                )
            }) else {
                panic!("the leaf tooltip fixture must parse");
            };
            let leaf = success
                .blocks_layout
                .blocks
                .iter()
                .find(|block| block.is_leaf && block.raw_text == word)
                .and_then(|block| block.tooltip.as_ref())
                .expect("known lujvo leaf tooltip");
            let reference = reference_tooltip_for_lookup_word("", word, Vec::new(), Vec::new());
            let reference = reference.card.as_ref().expect("reference card");
            assert_eq!(leaf.decomposition, reference.decomposition, "{word}");
            assert_eq!(leaf.components, reference.components, "{word}");
            assert!(
                leaf.decomposition
                    .iter()
                    .any(|piece| piece.kind == VlackuCompositionPieceKind::FuivlaRafsi),
                "{word}"
            );
            assert!(!leaf.components.is_empty(), "{word}");

            let words = jbotci_morphology::segment_words_with_modifiers(&text).expect("morphology");
            let cards = jbotci_search::vlacku::dictionary_cards_for_word_likes_with_limit(
                jbotci_dictionary_data::english(),
                &words,
                std::num::NonZeroUsize::MAX,
            )
            .expect("definition cards");
            let component_words = leaf
                .components
                .iter()
                .map(|component| component.card.word.as_str())
                .collect::<Vec<_>>();
            assert!(
                cards
                    .iter()
                    .all(|card| card.word == "mi" || card.word == word),
                "{word}: {:?}",
                cards
                    .iter()
                    .map(|card| card.word.as_str())
                    .collect::<Vec<_>>()
            );
            assert!(component_words.iter().all(|component| *component != word));
            assert!(
                cards
                    .iter()
                    .filter(|card| card.word == word)
                    .all(|card| card.decomposition.is_empty()),
                "{word}"
            );
            assert!(
                component_words
                    .iter()
                    .all(|component| !cards.iter().any(|card| card.word == *component)),
                "{word}: {component_words:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_tooltip_shows_fuivla_stem_source() {
        let tooltip = dictionary_tooltip_for_word("/tools", "ierxydatsi'o").expect("lujvo tooltip");
        let piece = &tooltip.decomposition[0];
        assert_eq!(piece.kind, VlackuCompositionPieceKind::FuivlaRafsi);
        assert_eq!(piece.sources[0].word, "ierxi");
        assert_eq!(piece.sources[0].href, "/tools/vlacku/ierxi");
        assert!(
            tooltip
                .components
                .iter()
                .any(|component| component.card.word == "ierxi")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_and_reference_tooltips_keep_missing_lujvo_components() {
        let GentufaWebResult::Success(success) = ({
            let request = GentufaWebRequest {
                text: "mi klabajra".to_owned(),
                options: GentufaWebOptions::default(),
            };
            parse_gentufa_indexed_for_web(
                &jbotci_source::IndexedSource::borrowed(&request.text),
                &request.options,
            )
        }) else {
            panic!("the tooltip fixture must parse");
        };
        let card = success
            .blocks_layout
            .blocks
            .iter()
            .find(|block| block.raw_text == "klabajra")
            .and_then(|block| block.tooltip.as_ref())
            .expect("missing lujvo block tooltip");
        assert_eq!(card.components.len(), 2);
        let reference = reference_tooltip_for_lookup_word("", "klabajra", Vec::new(), Vec::new());
        assert_eq!(reference.card.as_ref().unwrap().components, card.components);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn known_and_non_lujvo_tooltips_do_not_gain_component_cards() {
        for word in ["brivla", "klama", "feklat"] {
            let card = dictionary_tooltip_for_word("", word).expect("word tooltip");
            assert!(card.components.is_empty(), "{word}");
        }
        let known = dictionary_tooltip_search_card_for_word("brivla").unwrap();
        assert!(known.known);
        assert!(!known.decomposition.is_empty());
        let known = known.with_data(data! { definition: String::new() });
        let card = dictionary_tooltip_card_from_search_card("", known);
        assert!(card.known);
        assert!(card.definition.is_empty());
        assert!(card.components.is_empty());
        let json = serde_json::to_value(&card).unwrap();
        assert!(json.get("components").is_none());
        assert!(json.get("known").is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tooltip_contracts_reject_nested_stacks_and_known_word_components() {
        let card = dictionary_tooltip_for_word("", "klabajra").unwrap();
        assert!(!card.components.is_empty());
        assert!(
            DictionaryTooltipComponentCard::try_from_data(data!(DictionaryTooltipComponentCard {
                card: card.clone(),
            }))
            .is_err()
        );
        let data = card.into_data();
        assert!(
            DictionaryTooltipCard::try_from_data(data!(DictionaryTooltipCard {
                known: true,
                ..data
            }))
            .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_tooltip_notes_use_definition_aliases_without_inventing_places() {
        let barkuha = reference_tooltip_for_lookup_word("", "barku'a", vec![2], Vec::new());
        assert!(spans_highlight_place(&barkuha.notes, 2));
        assert!(barkuha.notes.iter().any(|span| {
            matches!(
                span.as_data(),
                data!(ReferenceTooltipInline::Text(text)) if text.contains("bartu₂")
            )
        }));
        assert!(!barkuha.notes.iter().any(|span| {
            matches!(
                span.as_data(),
                data!(ReferenceTooltipInline::IndexedPlace { place, .. }) if *place == 3
            )
        }));

        let brivla = reference_tooltip_for_lookup_word("", "brivla", Vec::new(), Vec::new());
        assert!(brivla.notes.iter().any(|span| {
            matches!(
                span.as_data(),
                data!(ReferenceTooltipInline::Text(text)) if text.contains("deleting b₃")
            )
        }));
        assert!(!brivla.notes.iter().any(|span| {
            matches!(
                span.as_data(),
                data!(ReferenceTooltipInline::IndexedPlace { .. })
            )
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_tooltip_and_metadata_keep_formulas_whole() {
        let dictionary = jbotci_dictionary_data::english();
        let place_map = DefinitionPlaceMap::from_definition("$x_1 + x_2$");
        for text_kind in [
            ReferenceTooltipTextKind::Definition,
            ReferenceTooltipTextKind::Notes,
        ] {
            let spans = parse_reference_tooltip_inline_text(
                dictionary,
                "$x_1 + x_2$",
                &place_map,
                text_kind,
                &[1],
            );
            let math = spans
                .iter()
                .filter_map(|span| match span.as_data() {
                    data!(ReferenceTooltipInline::Math(math)) => Some(math.clone()),
                    _ => None,
                })
                .collect::<Vec<_>>();
            let [math] = math.as_slice() else {
                panic!("expected exactly one Math span, got {spans:?}");
            };
            assert_eq!(math.source, "x_1 + x_2");
            assert!(
                !spans.iter().any(|span| matches!(
                    span.as_data(),
                    data!(ReferenceTooltipInline::IndexedPlace { .. })
                )),
                "a formula must not become a highlighted place: {spans:?}"
            );
        }
        assert_eq!(
            vlacku_definition_metadata_description("$x_1 + x_2$"),
            Some("x_1 + x_2".to_owned())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_full_cards_include_author_and_etymology() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "abniena".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        let card = result.cards.first().expect("abniena card");
        assert_eq!(card.word, "abniena");
        let author = card.author.as_ref().expect("author");
        assert_eq!(author.username, "phma");
        assert_eq!(author.realname.as_deref(), Some("Pierre Abbat"));
        assert!(!card.etymology.is_empty());

        let json = serde_json::to_string(card).expect("card serializes");
        assert!(json.contains("\"author\""), "{json}");
        assert!(json.contains("\"etymology\""), "{json}");
        assert!(json.contains("ava, people"), "{json}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_full_cards_use_author_for_official_vote_marker() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "birka".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        let card = result.cards.first().expect("birka card");
        assert_eq!(card.word, "birka");
        assert_eq!(card.votes, VlackuVoteDisplay::Known("∞".to_owned()));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_tooltip_cards_omit_author_and_etymology() {
        let card = dictionary_tooltip_for_word("", "abniena").expect("abniena tooltip");
        let value = serde_json::to_value(&card).expect("tooltip serializes");

        assert!(value.get("author").is_none(), "{value:?}");
        assert!(value.get("etymology").is_none(), "{value:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_web_cards_deserialize_without_etymology_for_compatibility() {
        let json = r#"{
            "rank": 1,
            "word": "klama",
            "display-word": "klama",
            "word-type": "gismu",
            "word-type-key": "gismu",
            "selmaho": null,
            "author": null,
            "ipa": null,
            "similarity": null,
            "votes": "unknown",
            "rafsi": [],
            "glosses": [],
            "definition": [],
            "notes": [],
            "decomposition": [],
            "can-add-to-jvozba": true
        }"#;

        let card = serde_json::from_str::<VlackuWebCard>(json).expect("old card shape");
        assert!(card.etymology.is_empty());
    }

    /// Each marker says which reference it belongs to, and each incoming
    /// marker has one outgoing marker that points to it. The label text takes
    /// no part in this.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_markers_carry_the_identity_of_both_ends() {
        for (text, links) in [
            ("ti ricpurdi .i ri raktu do", 4),
            ("mi pe do klama", 3),
            ("mi klama bau do bau ti", 3),
        ] {
            let success = parse_success(text);
            for markers in [
                success
                    .blocks_layout
                    .blocks
                    .iter()
                    .flat_map(|block| block.ref_markers.iter())
                    .collect::<Vec<_>>(),
                success
                    .tree_rows
                    .iter()
                    .flat_map(|row| row.ref_markers.iter())
                    .collect::<Vec<_>>(),
            ] {
                let keys = markers
                    .iter()
                    .map(|marker| marker.key().expect("a generated marker has a source"))
                    .collect::<Vec<_>>();
                assert_eq!(
                    keys.iter().collect::<HashSet<_>>().len(),
                    keys.len(),
                    "{text}: {keys:?}"
                );
                let targets = markers
                    .iter()
                    .zip(&keys)
                    .filter(|(marker, _)| marker.role == ReferenceMarkerRole::Referent)
                    .collect::<Vec<_>>();
                assert_eq!(targets.len(), links, "{text}: {keys:?}");
                for (target, target_key) in targets {
                    let sources = keys.iter().filter(|key| key.points_to(target_key)).count();
                    assert_eq!(sources, 1, "{text}: {target_key}");
                    // Only the sumti end of a place assignment has a card.
                    assert_eq!(
                        target.tooltip.is_some(),
                        target_key
                            .ends
                            .iter()
                            .all(|end| matches!(end, ReferenceLinkEnd::Assignment { .. })),
                        "{text}: {target_key}"
                    );
                }
            }
        }
    }

    /// The label as the page and the image draw it, without the slot.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn drawn_label(label: &ReferenceLabel, orthography: GentufaOrthography) -> String {
        let mut text = reference_stem_display_text(label, orthography);
        if let Some(occurrence) = label.occurrence {
            text.push_str(&occurrence.to_string());
        }
        text
    }

    /// The blocks, the tree rows and the card rows all use the stems that
    /// differ in the orthography of the page. The stress mark takes no part,
    /// because the page does not draw it in a label.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn page_reference_labels_lengthen_stems_that_look_the_same() {
        for (text, orthography, expected) in [
            (
                "ti ricpurdi .i ri raktu do",
                GentufaOrthography::Latin,
                ["𝑟𝑖𝑐", "𝑟𝑖1", "𝑟𝑎"],
            ),
            (
                "ti ricpurdi .i ri raktu do",
                GentufaOrthography::Cyrillic,
                ["риш", "ри1", "ра"],
            ),
            (
                "ti ricpurdi .i ri raktu do",
                GentufaOrthography::Zbalermorna,
                [
                    "\u{ED94}\u{EDA2}\u{ED86}",
                    "\u{ED94}\u{EDA2}1",
                    "\u{ED94}\u{EDA0}",
                ],
            ),
            (
                "mi rinka ti .i ri raktu do",
                GentufaOrthography::Latin,
                ["𝑟𝑖𝑛", "𝑟𝑖1", "𝑟𝑎"],
            ),
        ] {
            for show_compounds in [false, true] {
                let success = parse_success_with_options(
                    text,
                    GentufaWebOptions {
                        orthography,
                        show_compounds,
                        ..GentufaWebOptions::default()
                    },
                );
                // The download uses the layout of the page. The server makes
                // its own layout for the same image.
                let state = GentufaWebState {
                    text: text.to_owned(),
                    show_compounds,
                    ..GentufaWebState::default()
                };
                for export in [
                    render_gentufa_blocks_web_export(
                        &success.blocks_layout,
                        state.show_glosses,
                        orthography,
                        GentufaExportFormat::Svg,
                    ),
                    render_gentufa_state_web_export_with_limits(
                        &state,
                        orthography,
                        GentufaExportFormat::Svg,
                        None,
                        None,
                        &CancellationToken::never(),
                    ),
                ] {
                    let svg = String::from_utf8(export.expect("the image renders").bytes)
                        .expect("an SVG image is text");
                    let document = roxmltree::Document::parse(&svg).expect("an SVG image is XML");
                    let in_image = document
                        .descendants()
                        .filter(|node| node.has_tag_name(("http://www.w3.org/2000/svg", "text")))
                        .filter_map(|node| node.text())
                        .filter_map(|text| text.strip_prefix("→ "))
                        .map(|label| label.replace('₁', "1"))
                        .collect::<Vec<_>>();
                    assert_eq!(in_image, expected, "{text} {orthography:?}");
                }
                let mut blocks = success
                    .blocks_layout
                    .blocks
                    .iter()
                    .filter(|block| block.is_leaf)
                    .collect::<Vec<_>>();
                blocks.sort_by_key(|block| block.col);
                let in_blocks = blocks
                    .into_iter()
                    .flat_map(|block| &block.ref_markers)
                    .collect::<Vec<_>>();
                let in_tree = success
                    .tree_rows
                    .iter()
                    .flat_map(|row| &row.ref_markers)
                    .collect::<Vec<_>>();
                for markers in [in_blocks, in_tree] {
                    let sources = markers
                        .iter()
                        .filter(|marker| marker.role == ReferenceMarkerRole::Reference)
                        .collect::<Vec<_>>();
                    assert_eq!(
                        sources
                            .iter()
                            .map(|marker| drawn_label(&marker.label, orthography))
                            .collect::<Vec<_>>(),
                        expected,
                        "{text} {orthography:?}"
                    );
                    for source in sources {
                        let drawn = drawn_label(&source.label, orthography);
                        let key = source.key().expect("a generated marker has a source");
                        for target in markers
                            .iter()
                            .filter(|target| key.points_to(&target.key().unwrap()))
                        {
                            assert_eq!(drawn_label(&target.label, orthography), drawn);
                        }
                        let rows = &source.tooltip.as_ref().expect("a source has a card").rows;
                        assert!(!rows.is_empty());
                        for row in rows {
                            assert_eq!(drawn_label(&row.label, orthography), drawn);
                        }
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reflexive_targets_match_in_blocks_and_tree() {
        for (text, word, target) in [
            ("soi vo'e vo'i mi bajykla ti ta", "vo'e1", "ti"),
            ("mi klama be ta ti vo'e", "vo'e1", "ti"),
            ("mi viska lo mlatu poi terpa vo'a", "vo'a1", "mi"),
            (
                "la .alis. cu djica lo nu la .bob. cu prami vo'a",
                "vo'a1",
                "la .alis",
            ),
        ] {
            let success = parse_success(text);
            let marker = block_marker(&success, target, ReferenceMarkerRole::Referent, word);
            let key = marker.key().unwrap();
            assert!(
                success
                    .tree_rows
                    .iter()
                    .flat_map(|row| &row.ref_markers)
                    .any(|other| other.key().as_ref() == Some(&key)),
                "{text}"
            );
        }
        for text in ["mi klama vo'e", "mi klama ti gi'e tavla ta vau vo'e"] {
            let success = parse_success(text);
            assert!(
                !success
                    .tree_rows
                    .iter()
                    .flat_map(|r| &r.ref_markers)
                    .chain(
                        success
                            .blocks_layout
                            .blocks
                            .iter()
                            .flat_map(|b| &b.ref_markers)
                    )
                    .any(|m| m.label.latin_text().starts_with("vo'e")),
                "{text}"
            );
        }
    }

    // CLL §§7.6, 7.8 and 19.12. Check the target's actual source range
    // and require the tree to show the very same edge as the block.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn discourse_scopes_in_both_readers() {
        for (text, word, target) in [
            (
                "mi klama ta .i to do citka ti toi ko'a go'i",
                "go'i",
                "mi klama ta",
            ),
            (
                "mi klama ta .i to do klama ti toi ko'a go'i fi vo'e",
                "vo'e",
                "ta",
            ),
            (
                "mi cusku lu do cusku lu mi klama ta .i do go'i li'u li'u",
                "go'i",
                "mi klama ta",
            ),
            (
                "mi cusku lu do tavla cei broda ti .i ko'a cusku lu do broda li'u li'u",
                "broda",
                "",
            ),
            (
                "mi cusku lu do cusku lu mi klama ta .i do go'i fi vo'e li'u li'u",
                "vo'e",
                "ta",
            ),
            (
                "mi cusku lu do klama ti .i ko'a cusku lu mi klama ta .i do go'i fi vo'e li'u li'u",
                "vo'e",
                "ta",
            ),
            (
                "mi cusku lu do tavla cei broda ti .i ko'a cusku lu mi klama ta .i do broda fi vo'e li'u li'u",
                "vo'e",
                "",
            ),
            (
                "mi cusku lu do tavla cei bu'a ti .i ko'a cusku lu mi klama ta .i do bu'a fi vo'e li'u li'u",
                "vo'e",
                "",
            ),
            (
                "mi klama ta .i do citka ti .i to do klama tu toi ko'a go'e fi vo'e",
                "vo'e",
                "ta",
            ),
            (
                "mi klama ta .i do citka ti .i to do klama tu toi ko'a go'i xi re fi vo'e",
                "vo'e",
                "ta",
            ),
            (
                "la .djan. cusku lu mi klama lo zarci li'u .i la .alis. cusku lu mi go'i li'u",
                "go'i",
                "mi klama lo zarci",
            ),
        ] {
            for dialect in [None, Some("(be-keeps-place-numbers)".to_owned())] {
                let success = parse_success_with_options(
                    text,
                    GentufaWebOptions {
                        dialect,
                        ..Default::default()
                    },
                );
                let source = text.rfind(word).unwrap();
                let keys: Vec<_> = success
                    .blocks_layout
                    .blocks
                    .iter()
                    .filter(|b| b.span.as_ref().is_some_and(|s| s.byte_start == source))
                    .flat_map(|b| &b.ref_markers)
                    .filter(|m| {
                        m.role == ReferenceMarkerRole::Reference
                            && m.sources.iter().any(|s| {
                                matches!(
                                    s.as_data(),
                                    data!(ReferenceMarkerSource::DiscourseEdge { .. })
                                )
                            })
                    })
                    .map(|m| m.key().unwrap())
                    .collect();
                assert_eq!(keys.len(), usize::from(!target.is_empty()), "{text} {word}");
                for key in keys {
                    let block = success
                        .blocks_layout
                        .blocks
                        .iter()
                        .find(|b| {
                            b.ref_markers
                                .iter()
                                .any(|m| key.points_to(&m.key().unwrap()))
                        })
                        .unwrap();
                    let span = block.span.as_ref().unwrap();
                    assert_eq!(&text[span.byte_start..span.byte_end], target, "{text}");
                    assert!(
                        success
                            .tree_rows
                            .iter()
                            .flat_map(|r| &r.ref_markers)
                            .any(|m| key.points_to(&m.key().unwrap())),
                        "{text}"
                    );
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn soi_hosts_in_both_readers() {
        for (text, targets) in [
            ("mi tavla do vau soi vo'a vo'e", ["mi", "do"]),
            ("mi tavla soi vo'a vo'e se'u do", ["mi", "do"]),
            ("mi cu soi vo'a vo'e se'u tavla do", ["mi", "do"]),
            ("mi prami do .ije soi vo'a vo'e do prami ti", ["do", "ti"]),
            ("mi prami do .ibo soi vo'a vo'e do prami ti", ["do", "ti"]),
            ("mi prami do .ijebo soi vo'a vo'e do prami ti", ["do", "ti"]),
            ("mi cusku lu soi vo'a vo'e do prami ti li'u", ["do", "ti"]),
            ("lu soi vo'a vo'e do prami ti li'u", ["do", "ti"]),
            (
                "mi klama ti .i tu'e soi vo'e vo'i do bajykla ta tu tu'u",
                ["ta", "tu"],
            ),
            ("mi tavla do gi'e soi vo'a vo'e prami do", ["mi", ""]),
            ("mi tavla to do prami ti soi vo'a vo'e toi ta", ["", ""]),
            ("mi tavla sei do prami soi vo'a vo'e se'u ta", ["", ""]),
        ] {
            for dialect in [None, Some("(be-keeps-place-numbers)".to_owned())] {
                let success = parse_success_with_options(
                    text,
                    GentufaWebOptions {
                        dialect,
                        ..Default::default()
                    },
                );
                let mut pairs = Vec::new();
                for block in &success.blocks_layout.blocks {
                    for marker in &block.ref_markers {
                        if marker.role != ReferenceMarkerRole::Referent {
                            continue;
                        }
                        for source in &marker.sources {
                            if let data!(ReferenceMarkerSource::DiscourseEdge { edge, .. }) =
                                source.as_data()
                            {
                                let span = block.span.as_ref().unwrap();
                                pairs.push((
                                    *edge,
                                    &text[span.byte_start..span.byte_end],
                                    span.byte_start,
                                ));
                                assert!(
                                    success
                                        .tree_rows
                                        .iter()
                                        .flat_map(|row| &row.ref_markers)
                                        .any(|m| m.key() == marker.key()),
                                    "{text}"
                                );
                            }
                        }
                    }
                }
                pairs.sort();
                assert_eq!(
                    pairs.iter().map(|p| p.1).collect::<Vec<_>>(),
                    targets
                        .iter()
                        .copied()
                        .filter(|t| !t.is_empty())
                        .collect::<Vec<_>>(),
                    "{text}"
                );
                for (_, target, start) in pairs {
                    if text.contains(".i") && target == "do" {
                        assert_eq!(start, text.rfind("do prami").unwrap(), "{text}");
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_labels_match_cli_tree_model_for_anaphora() {
        let success = parse_success("mi klama le zarci i do klama ri");
        let referents = tree_reference_keys(&success, ReferenceMarkerRole::Referent);
        let references = tree_reference_keys(&success, ReferenceMarkerRole::Reference);
        assert!(referents.contains("k1<1>"));
        assert!(referents.contains("k1<2>"));
        assert!(referents.contains("k2<1>"));
        assert!(referents.contains("k2<2>"));
        assert!(references.contains("k1"));
        assert!(references.contains("k2"));
        assert!(references.contains("ri1"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_labels_match_cli_tree_model_for_modal_places() {
        let success = parse_success("mi ta'i do klama");
        let referents = tree_reference_keys(&success, ReferenceMarkerRole::Referent);
        let references = tree_reference_keys(&success, ReferenceMarkerRole::Reference);
        assert!(referents.contains("k<1>"));
        assert!(referents.contains("k<ta'i>"));
        assert!(references.contains("k"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_labels_match_cli_tree_model_for_se_conversion() {
        let success = parse_success("mi se klama do");
        let referents = tree_reference_keys(&success, ReferenceMarkerRole::Referent);
        let references = tree_reference_keys(&success, ReferenceMarkerRole::Reference);
        assert!(referents.contains("k<1>"));
        assert!(referents.contains("k<2>"));
        assert!(references.contains("k"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_tooltips_use_base_word_and_base_places_for_se_conversion() {
        let success = parse_success("mi se klama do");

        let incoming = block_marker(&success, "mi", ReferenceMarkerRole::Referent, "k<2>");
        let incoming_tooltip = incoming.tooltip.as_ref().expect("incoming tooltip");
        assert_eq!(
            incoming_tooltip
                .card
                .as_ref()
                .map(|card| card.word.as_str()),
            Some("klama")
        );
        assert!(tooltip_highlights_place(incoming_tooltip, 2));
        assert!(!tooltip_highlights_place(incoming_tooltip, 1));
        assert!(incoming_tooltip.rows.is_empty());

        let outgoing = outgoing_tooltip_for_block(&success, "klama");
        assert_eq!(
            outgoing.card.as_ref().map(|card| card.word.as_str()),
            Some("klama")
        );
        assert!(tooltip_highlights_place(outgoing, 1));
        assert!(tooltip_highlights_place(outgoing, 2));
        assert_eq!(
            row_label_keys(outgoing),
            BTreeSet::from(["k<1>".to_owned(), "k<2>".to_owned()])
        );
        assert_eq!(
            row_target_texts(outgoing),
            BTreeSet::from(["do".to_owned(), "mi".to_owned()])
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_tooltips_do_not_assign_tanru_modifier_x1() {
        let success = parse_success("mi sutra klama do");

        let modifier = success
            .blocks_layout
            .blocks
            .iter()
            .find(|block| block.raw_text == "sutra" || block.display_text == "sutra")
            .expect("sutra block is present");
        assert!(
            modifier
                .ref_markers
                .iter()
                .all(|marker| marker.role != ReferenceMarkerRole::Reference)
        );

        let head = outgoing_tooltip_for_block(&success, "klama");
        assert_eq!(
            head.card.as_ref().map(|card| card.word.as_str()),
            Some("klama")
        );
        assert_eq!(
            row_label_keys(head),
            BTreeSet::from(["k<1>".to_owned(), "k<2>".to_owned()])
        );
        assert_eq!(
            row_target_texts(head),
            BTreeSet::from(["do".to_owned(), "mi".to_owned()])
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_labels_match_cli_tree_model_for_goi_and_goi_reference() {
        let success = parse_success("mi goi ko'a klama ko'a");
        let referents = tree_reference_keys(&success, ReferenceMarkerRole::Referent);
        let references = tree_reference_keys(&success, ReferenceMarkerRole::Reference);
        assert!(referents.contains("k<1>"));
        assert!(referents.contains("k<2>"));
        assert!(references.contains("k"));
        assert!(references.contains("ko'a1"));
        assert!(references.contains("ko'a2"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_tooltips_render_discourse_resolution_rows() {
        let success = parse_success("mi goi ko'a klama ko'a");
        let mut koha_tooltips = success
            .blocks_layout
            .blocks
            .iter()
            .flat_map(|block| block.ref_markers.iter())
            .filter(|marker| {
                marker.role == ReferenceMarkerRole::Reference && marker.label.stem == "ko'a"
            })
            .filter_map(|marker| marker.tooltip.as_ref())
            .collect::<Vec<_>>();
        koha_tooltips.sort_by_key(|tooltip| tooltip.rows.len());

        assert!(koha_tooltips.iter().any(|tooltip| {
            tooltip.card.as_ref().map(|card| card.word.as_str()) == Some("ko'a")
                && tooltip.rows.iter().any(|row| !row.target_text.is_empty())
        }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_labels_match_cli_tree_model_for_go_i() {
        let success = parse_success("mi klama i do go'i");
        let referents = tree_reference_keys(&success, ReferenceMarkerRole::Referent);
        let references = tree_reference_keys(&success, ReferenceMarkerRole::Reference);
        assert!(referents.contains("k<1>"));
        assert!(referents.contains("go'i1<1>"));
        assert!(references.contains("k"));
        assert!(references.contains("go'i1"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_labels_match_cli_tree_model_for_cei() {
        let success = parse_success("ti klama cei broda");
        let referents = tree_reference_keys(&success, ReferenceMarkerRole::Referent);
        let references = tree_reference_keys(&success, ReferenceMarkerRole::Reference);
        assert!(referents.contains("k<1>"));
        assert!(references.contains("k"));
        assert!(references.contains("b"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn selection_tooltip_names_the_inherited_site() {
        let success = parse_success("mi klama be ta ti .i do go'i .i lo se go'i ku melbi");
        assert!(
            success
                .blocks_layout
                .blocks
                .iter()
                .flat_map(|b| &b.ref_markers)
                .any(|m| m.role == ReferenceMarkerRole::Reference
                    && m.sources.iter().any(|s| matches!(
                        s.as_data(),
                        data!(ReferenceMarkerSource::DiscourseEdge { .. })
                    ))
                    && m.tooltip
                        .as_ref()
                        .is_some_and(|t| t.rows.iter().any(|r| r.target_text == "ti")))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn saved_jai_marks_and_cards_agree() {
        for (input, expected) in [
            (
                "mi jai se krinu ti .i do go'i ta fai ko'a",
                &[("do", ""), ("ta", "1"), ("ko'a", "2")][..],
            ),
            (
                "mi jai se krinu ti .i do se go'i ta",
                &[("do", "1"), ("ta", "")][..],
            ),
            (
                "mi jai se krinu cei broda ti .i do broda ta",
                &[("do", ""), ("ta", "1")][..],
            ),
            (
                "mi jai se krinu ti .i do go'i ta .i lo se go'i ku .e lo go'i ku melbi",
                &[("do", ""), ("ta", "1")][..],
            ),
            (
                "mi jai gau se krinu ti .i do go'i ta fai ko'a",
                &[("do", "gau"), ("ta", "1"), ("ko'a", "2")][..],
            ),
            (
                "mi jai rinka ti .i do go'i ta",
                &[("do", ""), ("ta", "2")][..],
            ),
            (
                "mi jai se krinu cei bu'a ti .i do bu'a ta",
                &[("do", ""), ("ta", "1")][..],
            ),
            (
                "mi jai se krinu ti .i do go'i ta",
                &[("do", ""), ("ta", "1")][..],
            ),
        ] {
            let success = parse_success(input);
            let blocks = &success.blocks_layout.blocks;
            let card = blocks
                .iter()
                .flat_map(|b| &b.ref_markers)
                .filter(|m| {
                    m.sources.iter().any(|source| {
                        matches!(
                            source.as_data(),
                            data!(ReferenceMarkerSource::PlaceFrame { .. })
                        )
                    })
                })
                .filter_map(|m| m.tooltip.as_ref())
                .find(|card| {
                    card.rows
                        .iter()
                        .any(|r| matches!(r.target_text.as_str(), "ta" | "do"))
                })
                .unwrap_or_else(|| panic!("missing predicate card for {input}"));
            let dictionary = if input.contains("rinka") {
                "rinka"
            } else {
                "krinu"
            };
            if input.contains("gau") {
                assert!(card.card.is_none());
            } else {
                assert_eq!(card.card.as_ref().unwrap().word, dictionary);
            }
            assert_eq!(
                card.rows.len(),
                expected.iter().filter(|(_, s)| !s.is_empty()).count(),
                "{input}"
            );
            for &(target, slot) in expected {
                let block = blocks
                    .iter()
                    .find(|b| b.raw_text == target || b.display_text == target)
                    .unwrap();
                let mut marks = block.ref_markers.iter().filter(|m| {
                    m.sources.iter().any(|s| {
                        matches!(
                            s.as_data(),
                            data!(ReferenceMarkerSource::PlaceAssignment { .. })
                        )
                    })
                });
                if slot.is_empty() {
                    assert!(marks.next().is_none(), "{input} {target}");
                    continue;
                }
                let mark = marks.next().unwrap();
                assert!(marks.next().is_none());
                assert!(
                    mark.label.latin_text().ends_with(&format!("<{slot}>")),
                    "{input}"
                );
                assert!(
                    card.rows
                        .iter()
                        .any(|row| row.target_text == target && row.label == mark.label),
                    "{input}"
                );
                let tip = mark.tooltip.as_ref().unwrap();
                if slot == "gau" {
                    assert!(tip.highlighted_places.is_empty());
                } else {
                    assert_eq!(tip.card.as_ref().unwrap().word, dictionary);
                    assert_eq!(tip.highlighted_places, [slot.parse::<usize>().unwrap()]);
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reused_cards_keep_each_dictionary_row() {
        for (input, expected) in [
            (
                "mi klama be ta be'o je prami do .i ti go'i tu ko'a",
                vec![
                    ("ti", "k<1>"),
                    ("ti", "p<1>"),
                    ("tu", "k<3>"),
                    ("tu", "p<2>"),
                    ("ko'a", "k<4>"),
                ],
            ),
            (
                "la .lojban. jai bau cusku ti fai mi .i la .gliban. go'i ta fai do",
                vec![("la .gliban", "go'i1<bau>"), ("ta", "c<2>"), ("do", "c<1>")],
            ),
        ] {
            let success = parse_success(input);
            let card = outgoing_tooltip_for_block(&success, "go'i");
            let rows = card
                .rows
                .iter()
                .map(|r| (r.target_text.as_str(), r.label.latin_text()))
                .collect::<Vec<_>>();
            assert!(card.card.is_none(), "{rows:?}");
            assert_eq!(rows.len(), expected.len(), "{rows:?}");
            for (target, label) in expected {
                assert!(
                    rows.iter().any(|(w, l)| *w == target && l == label),
                    "{rows:?}"
                );
                let mark=success.blocks_layout.blocks.iter().flat_map(|b| &b.ref_markers).find(|m|m.role==ReferenceMarkerRole::Referent && m.label.latin_text()==label && m.sources.iter().any(|s|matches!(s.as_data(),data!(ReferenceMarkerSource::PlaceAssignment{display_word,..}) if display_word=="go'i"))).unwrap();
                let tip = mark.tooltip.as_ref().unwrap();
                if target == "do" {
                    assert_eq!(tip.highlighted_places, [1]);
                }
                if label.contains("bau") {
                    assert!(tip.highlighted_places.is_empty());
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reused_join_keeps_one_assignment_and_both_lookups() {
        let success = parse_success("mi klama be ta be'o je tavla ti .i do go'i tu");
        let mut ids = Vec::new();
        for (label, word, rank) in [("k<3>", "klama", 3), ("t<2>", "tavla", 2)] {
            let marker = block_marker(&success, "tu", ReferenceMarkerRole::Referent, label);
            let data!(ReferenceMarkerSource::PlaceAssignment {
                assignment,
                lookup_word,
                ..
            }) = marker.sources[0].as_data()
            else {
                panic!()
            };
            assert_eq!(lookup_word, word);
            assert_eq!(marker.tooltip.as_ref().unwrap().highlighted_places, [rank]);
            ids.push(*assignment);
        }
        assert_eq!(ids[0], ids[1]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reuse_blocks_keep_the_use_and_look_up_the_origin() {
        let success = parse_success("mi klama be ta ti .i do go'i tu");
        let marker = success.blocks_layout.blocks.iter()
            .flat_map(|block| &block.ref_markers)
            .find(|marker| {
                marker.label.latin_text().ends_with("<3>") &&
                marker.sources.iter().any(|source| {
                    matches!(source.as_data(),
                        data!(ReferenceMarkerSource::PlaceAssignment { display_word, lookup_word, .. })
                            if display_word == "go'i" && lookup_word == "klama")
                })
            }).unwrap();
        assert_eq!(marker.tooltip.as_ref().unwrap().highlighted_places, [3]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn linked_blocks_and_tooltips_use_dictionary_assignments() {
        let input = "mi klama be ta be'o fe ti";
        let success = parse_success(input);
        let words = jbotci_morphology::segment_words_with_modifiers(input).unwrap();
        let syntax = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            input,
            &ParseOptions::default(),
        )
        .unwrap();
        let analysis = GeneratedReferenceAnalysis::analyze(
            &syntax,
            Default::default(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .unwrap();
        let outgoing = outgoing_tooltip_for_block(&success, "klama");
        assert_eq!(outgoing.highlighted_places, [1, 2, 3]);
        assert_eq!(outgoing.rows.len(), 3);
        let base = analysis
            .place_analysis
            .frames()
            .iter()
            .find(|frame| frame.kind == jbotci_semantics::references::PlaceFrameKind::TanruUnit)
            .unwrap();
        for (word, place) in [("mi", 1), ("ta", 2), ("ti", 3)] {
            let label = format!("k<{place}>");
            let marker = block_marker(&success, word, ReferenceMarkerRole::Referent, &label);
            assert_eq!(marker.tooltip.as_ref().unwrap().highlighted_places, [place]);
            assert!(
                outgoing
                    .rows
                    .iter()
                    .any(|row| row.label.latin_text() == label && row.target_text == word)
            );
            assert_eq!(marker.sources.len(), 1);
            let data!(ReferenceMarkerSource::PlaceAssignment {
                frame,
                assignment,
                target_node,
                lookup_word,
                ..
            }) = marker.sources[0].as_data()
            else {
                panic!("missing assignment for {word}")
            };
            assert_eq!(lookup_word, "klama");
            assert_eq!(*frame, base.id.0);
            let a = analysis
                .place_analysis
                .assignment(jbotci_semantics::references::SumtiPlaceAssignmentId(
                    *assignment,
                ))
                .unwrap();
            assert_eq!(a.frame, base.id);
            assert_eq!(a.sumti.0, RawSyntaxNodeId(*target_node));
            assert_eq!(a.slot.numbered_index().map(usize::from), Some(place));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn governed_termset_marks_and_hover_share_the_recorded_slots() {
        let success = parse_success("mi klama zu'a nu'i do la'u li mu nu'u ti");
        for (word, label) in [
            ("mi", "k<1>"),
            ("do", "k<zu'a>"),
            ("li mu", "k<la'u>"),
            ("ti", "k<2>"),
        ] {
            let marker = block_marker(&success, word, ReferenceMarkerRole::Referent, label);
            if word == "do" {
                assert!(
                    marker
                        .tooltip
                        .as_ref()
                        .unwrap()
                        .highlighted_places
                        .is_empty()
                );
            }
        }
        assert_eq!(
            outgoing_tooltip_for_block(&success, "klama").highlighted_places,
            [1, 2]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_tooltips_render_modal_rows_without_numbered_highlight() {
        let success = parse_success("mi ta'i do klama");

        let incoming = block_marker(&success, "do", ReferenceMarkerRole::Referent, "k<ta'i>");
        let incoming_tooltip = incoming.tooltip.as_ref().expect("incoming modal tooltip");
        assert_eq!(
            incoming_tooltip
                .card
                .as_ref()
                .map(|card| card.word.as_str()),
            Some("klama")
        );
        assert!(incoming_tooltip.highlighted_places.is_empty());
        assert!(!tooltip_highlights_place(incoming_tooltip, 1));
        assert!(incoming_tooltip.rows.is_empty());

        let outgoing = outgoing_tooltip_for_block(&success, "klama");
        assert!(row_label_keys(outgoing).contains("k<ta'i>"));
        assert!(row_target_texts(outgoing).contains("do"));
        assert!(tooltip_highlights_place(outgoing, 1));
        assert!(!tooltip_highlights_place(outgoing, 2));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_tooltips_render_fai_rows_without_numbered_highlight() {
        let success = parse_success("mi fai do klama");

        let incoming = block_marker(&success, "do", ReferenceMarkerRole::Referent, "k<fai>");
        let incoming_tooltip = incoming.tooltip.as_ref().expect("incoming fai tooltip");
        assert_eq!(
            incoming_tooltip
                .card
                .as_ref()
                .map(|card| card.word.as_str()),
            Some("klama")
        );
        assert!(incoming_tooltip.highlighted_places.is_empty());
        assert!(!tooltip_highlights_place(incoming_tooltip, 1));

        let outgoing = outgoing_tooltip_for_block(&success, "klama");
        assert!(row_label_keys(outgoing).contains("k<fai>"));
        assert!(row_target_texts(outgoing).contains("do"));
    }

    /// The row target quotes Lojban source text, so a view writes it in its
    /// orthography. The label keys stay Latin, so the rows still resolve.
    /// Latin keeps the raw text with the spacing of the user, and the other
    /// orthographies keep that spacing too.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_tooltip_row_targets_use_the_orthography() {
        for (orthography, mi_target, do_target, zarci_target) in [
            (GentufaOrthography::Latin, "mi", "do", "lo  zarci"),
            (GentufaOrthography::Cyrillic, "ми", "до", "ло  за\u{301}рши"),
            (
                GentufaOrthography::Zbalermorna,
                "\u{ed87}\u{eda2}",
                "\u{ed91}\u{eda3}",
                "\u{ed84}\u{eda3}  \u{ed95}\u{eda0}\u{ed98}\u{ed94}\u{ed86}\u{eda2}",
            ),
        ] {
            let options = GentufaWebOptions {
                orthography,
                ..GentufaWebOptions::default()
            };
            let success = parse_success_with_options("mi fai do klama", options.clone());
            let outgoing = outgoing_tooltip_for_block(&success, "klama");
            assert!(
                row_label_keys(outgoing).contains("k<fai>"),
                "{orthography:?}"
            );
            assert_eq!(
                row_target_texts(outgoing),
                BTreeSet::from([mi_target.to_owned(), do_target.to_owned()]),
                "{orthography:?}"
            );

            let success = parse_success_with_options("mi klama lo  zarci", options);
            let outgoing = outgoing_tooltip_for_block(&success, "klama");
            assert!(row_label_keys(outgoing).contains("k<2>"), "{orthography:?}");
            assert!(
                row_target_texts(outgoing).contains(zarci_target),
                "{orthography:?}: {:?}",
                row_target_texts(outgoing)
            );
        }
    }

    /// The slot texts of every reference marker, as the view shows them.
    #[requires(true)]
    #[ensures(true)]
    fn modal_slot_display_texts(
        success: &GentufaSuccess,
        orthography: GentufaOrthography,
    ) -> BTreeSet<String> {
        success
            .blocks_layout
            .blocks
            .iter()
            .flat_map(|block| block.ref_markers.iter())
            .filter_map(|marker| marker.label.slot.as_ref())
            .filter(|slot| matches!(slot, ReferenceSlotLabel::Modal(_)))
            .map(|slot| reference_slot_display_text(slot, orthography))
            .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn other_orthography_block_views_ignore_glide_and_caps_preferences() {
        let preferences = [
            (StressMark::Acute, GlideMark::None),
            (StressMark::Caps, GlideMark::Breve),
            (StressMark::Caps, GlideMark::None),
        ];
        for orthography in [
            GentufaOrthography::Cyrillic,
            GentufaOrthography::Zbalermorna,
        ] {
            for text in ["mi klama bau do", "mi klama fi'o tavla do"] {
                let options = GentufaWebOptions {
                    orthography,
                    ..GentufaWebOptions::default()
                };
                let expected = parse_success_with_options(text, options.clone());
                for (mark_stress, mark_glides) in preferences {
                    let success = parse_success_with_options(
                        text,
                        GentufaWebOptions {
                            phonemes: PhonemeRenderOptions {
                                mark_stress,
                                mark_glides,
                            },
                            ..options.clone()
                        },
                    );
                    let case = format!("{orthography:?} {text:?} {mark_stress:?} {mark_glides:?}");
                    assert_eq!(success.blocks_layout, expected.blocks_layout, "{case}");
                    assert_eq!(success.tree_rows, expected.tree_rows, "{case}");
                    assert_eq!(success.surface_text, expected.surface_text, "{case}");
                    assert_eq!(success.brackets_text, expected.brackets_text, "{case}");
                }
            }
        }

        let options = |orthography, mark_glides| GentufaWebOptions {
            orthography,
            phonemes: PhonemeRenderOptions {
                mark_stress: StressMark::Acute,
                mark_glides,
            },
            ..GentufaWebOptions::default()
        };
        for (orthography, bau) in [
            (GentufaOrthography::Cyrillic, "баў"),
            (GentufaOrthography::Zbalermorna, "\u{ED90}\u{EDA9}"),
        ] {
            let success = parse_success_with_options(
                "mi klama bau do",
                options(orthography, GlideMark::None),
            );
            assert!(
                success
                    .blocks_layout
                    .blocks
                    .iter()
                    .any(|block| block.display_text == bau),
                "{orthography:?}: no {bau:?} leaf"
            );
            assert_eq!(
                modal_slot_display_texts(&success, orthography),
                BTreeSet::from([bau.to_owned()]),
                "{orthography:?}"
            );
            let outgoing = outgoing_tooltip_for_block(&success, "klama");
            let do_text = if orthography == GentufaOrthography::Cyrillic {
                "до"
            } else {
                "\u{ED91}\u{EDA3}"
            };
            assert!(
                outgoing
                    .rows
                    .iter()
                    .any(|row| row.label.latin_text() == "k<bau>" && row.target_text == do_text),
                "{orthography:?}: {:?}",
                outgoing.rows
            );
        }

        let success = parse_success_with_options(
            "mi klama fi'o tavla do",
            options(GentufaOrthography::Cyrillic, GlideMark::Breve),
        );
        assert!(
            success
                .blocks_layout
                .blocks
                .iter()
                .any(|block| block.display_text == "та\u{301}вла"),
            "no stressed tavla leaf"
        );
        assert_eq!(
            modal_slot_display_texts(&success, GentufaOrthography::Cyrillic),
            BTreeSet::from(["фио тавла".to_owned()])
        );

        // Latin keeps the preference: no glide mark when glides are off.
        let latin = parse_success_with_options(
            "mi klama bau do",
            options(GentufaOrthography::Latin, GlideMark::None),
        );
        assert!(
            latin
                .blocks_layout
                .blocks
                .iter()
                .any(|block| block.display_text == "bau")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn other_orthography_block_views_write_faho_and_zei_texts() {
        // The display segmentation must read these texts as morphology does.
        // Otherwise the view falls back to the typed text, and the surface
        // text and the tooltip targets stay Latin.
        let zbalermorna_lo_broda_zei_zoi = "\u{ed84}\u{eda3} \u{ed90}\u{ed94}\u{eda3}\u{ed98}\u{ed91}\u{eda0} \u{ed95}\u{eda7} \u{ed95}\u{eda8}";
        let zbalermorna_klama = "\u{ed82}\u{ed84}\u{eda0}\u{ed98}\u{ed87}\u{eda0}";
        let cases = [
            (
                "mi klama fa'o hello world!",
                GentufaOrthography::Latin,
                "mi klama fa'o hello world!".to_owned(),
                "mi".to_owned(),
            ),
            (
                "mi klama fa'o hello world!",
                GentufaOrthography::Cyrillic,
                "ми кла\u{301}ма фао hello world!".to_owned(),
                "ми".to_owned(),
            ),
            (
                "mi klama fa'o hello world!",
                GentufaOrthography::Zbalermorna,
                format!(
                    "\u{ed87}\u{eda2} {zbalermorna_klama} \u{ed83}\u{eda0}\u{ed8a}\u{eda3} hello world!"
                ),
                "\u{ed87}\u{eda2}".to_owned(),
            ),
            (
                "lo broda zei zoi cu klama",
                GentufaOrthography::Latin,
                "lo broda zei zoi cu klama".to_owned(),
                "lo broda zei zoi".to_owned(),
            ),
            (
                "lo broda zei zoi cu klama",
                GentufaOrthography::Cyrillic,
                "ло бро\u{301}да зей зой шу кла\u{301}ма".to_owned(),
                "ло бро\u{301}да зей зой".to_owned(),
            ),
            (
                "lo broda zei zoi cu klama",
                GentufaOrthography::Zbalermorna,
                format!("{zbalermorna_lo_broda_zei_zoi} \u{ed86}\u{eda4} {zbalermorna_klama}"),
                zbalermorna_lo_broda_zei_zoi.to_owned(),
            ),
        ];
        for (text, orthography, surface_text, x1_target) in cases {
            let success = parse_success_with_options(
                text,
                GentufaWebOptions {
                    orthography,
                    ..GentufaWebOptions::default()
                },
            );
            assert_eq!(
                success.surface_text, surface_text,
                "{orthography:?} {text:?}"
            );
            let outgoing = outgoing_tooltip_for_block(&success, "klama");
            assert!(
                row_target_texts(outgoing).contains(&x1_target),
                "{orthography:?} {text:?}: {:?}",
                row_target_texts(outgoing)
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_target_writes_a_hesitation_that_a_quote_reader_skips() {
        let success = parse_success_with_options(
            "zo .y. valsi cu klama",
            GentufaWebOptions {
                orthography: GentufaOrthography::Cyrillic,
                ..GentufaWebOptions::default()
            },
        );
        assert_eq!(success.surface_text, "зо .ъ. ва\u{301}лси шу кла\u{301}ма");
        let outgoing = outgoing_tooltip_for_block(&success, "klama");
        let x1 = outgoing
            .rows
            .iter()
            .find(|row| row.label.latin_text() == "k<1>")
            .expect("the x1 row");
        assert_eq!(x1.target_text, "зо .ъ. ва\u{301}лси");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_labels_do_not_use_web_only_invented_names() {
        let success = parse_success("mi klama le zarci i do klama ri");
        let stems = all_reference_stems(&success);
        assert!(!stems.contains("q"));
        assert!(!stems.contains("r"));
        assert!(!stems.contains("x"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_dialect_returns_error() {
        let request = GentufaWebRequest {
            text: "mi klama".to_owned(),
            options: GentufaWebOptions {
                dialect: Some("not-a-list".to_owned()),
                ..GentufaWebOptions::default()
            },
        };
        let result = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        );
        assert!(matches!(result, GentufaWebResult::Error(_)));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cyrillic_orthography_renders_words() {
        let request = GentufaWebRequest {
            text: "mi klama".to_owned(),
            options: GentufaWebOptions {
                orthography: GentufaOrthography::Cyrillic,
                ..GentufaWebOptions::default()
            },
        };
        let result = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        );
        let GentufaWebResult::Success(success) = result else {
            panic!("expected successful parse");
        };
        assert!(success.surface_text.contains("ми"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zbalermorna_orthography_renders_private_use_letters() {
        let request = GentufaWebRequest {
            text: "mi klama".to_owned(),
            options: GentufaWebOptions {
                orthography: GentufaOrthography::Zbalermorna,
                ..GentufaWebOptions::default()
            },
        };
        let result = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        );
        let GentufaWebResult::Success(success) = result else {
            panic!("expected successful parse");
        };
        assert!(
            success
                .surface_text
                .chars()
                .any(|ch| ('\u{ed80}'..='\u{edff}').contains(&ch))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zbalermorna_input_parses_in_gentufa() {
        let success = parse_success("\u{ed87}\u{eda2} \u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}");

        assert!(!success.surface_text.is_empty());
        assert!(!success.blocks_layout.blocks.is_empty());

        let strict_glide = parse_success("\u{ed86}\u{eda8}");
        assert!(!strict_glide.surface_text.is_empty());
        assert!(!strict_glide.blocks_layout.blocks.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn phoneme_options_remove_stress_and_glide_marks() {
        let request = GentufaWebRequest {
            text: "brodau".to_owned(),
            options: GentufaWebOptions {
                phonemes: PhonemeRenderOptions {
                    mark_stress: StressMark::None,
                    mark_glides: GlideMark::None,
                },
                ..GentufaWebOptions::default()
            },
        };
        let result = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        );
        let GentufaWebResult::Success(success) = result else {
            panic!("expected successful parse");
        };
        assert!(!success.surface_text.contains('ĭ'));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn non_latin_gentufa_output_forces_glide_marks() {
        let request = GentufaWebRequest {
            text: "coi".to_owned(),
            options: GentufaWebOptions {
                orthography: GentufaOrthography::Cyrillic,
                phonemes: PhonemeRenderOptions {
                    mark_stress: StressMark::None,
                    mark_glides: GlideMark::None,
                },
                ..GentufaWebOptions::default()
            },
        };
        let result = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        );
        let GentufaWebResult::Success(success) = result else {
            panic!("expected successful parse");
        };

        assert!(success.surface_text.contains('й'));

        let zbalermorna_request = GentufaWebRequest {
            text: "coi".to_owned(),
            options: GentufaWebOptions {
                orthography: GentufaOrthography::Zbalermorna,
                phonemes: PhonemeRenderOptions {
                    mark_stress: StressMark::None,
                    mark_glides: GlideMark::None,
                },
                ..GentufaWebOptions::default()
            },
        };
        let zbalermorna_result = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&zbalermorna_request.text),
            &zbalermorna_request.options,
        );
        let GentufaWebResult::Success(zbalermorna_success) = zbalermorna_result else {
            panic!("expected successful parse");
        };

        assert!(zbalermorna_success.surface_text.contains('\u{eda8}'));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn percent_decode_handles_percent_next_to_multibyte_utf8() {
        assert_eq!(percent_decode("zo%C4%AD%25"), "zoĭ%");
        assert_eq!(percent_decode("zoĭ%"), "zoĭ%");
        assert_eq!(percent_decode("zoĭ%2G"), "zoĭ%2G");
        assert_eq!(percent_decode("coi+rodo"), "coi rodo");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unfiltered_word_page_uses_the_typed_lookup_key() {
        let page = |path: &str, query: &str, word: &str| {
            vlacku_state_is_unfiltered_word_page(&parse_vlacku_web_route(path, query), word)
        };
        assert!(page("/vlacku/ie", "", "ie"));
        assert!(page("/vlacku/.ie", "", "ie"));
        assert!(page("/vlacku/a'a", "", "a'a"));
        assert!(page("/vlacku/a%27a", "", "a'a"));
        assert!(page("/vlacku", "q=klama", "klama"));
        assert!(page("/vlacku/%20klama", "", "klama"));
        assert!(!page("/vlacku", "q=klama*", "klama"));
        assert!(!page("/vlacku", "q=/klama", "klama"));
        assert!(!page("/vlacku/kla%2Fma", "", "klama"));
        assert!(!page("/vlacku", "mode=rafsi&q=zma", "zmadu"));
        assert!(!page("/vlacku/ma'uci'i", "", "ma'u"));
        assert!(!page("/vlacku/klama", "wordType=gismu", "klama"));
        assert!(!page("/vlacku/klama", "count=5", "klama"));
        assert!(!page("/vlacku/klama", "minVotes=any", "klama"));
        assert!(!page("/vlacku", "", "klama"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_route_parses_v0_query_shape() {
        let state = parse_vlacku_web_route("/vlacku", "?mode=rafsi&q=kla&count=40&wordType=brivla");

        assert_eq!(state.mode, VlackuWebMode::Rafsi);
        assert_eq!(state.query, "kla");
        assert_eq!(state.count, 40);
        // Transport keeps the filter the URL named; grouping it into the
        // dictionary's word types belongs to the search.
        assert_eq!(state.word_types, vec!["brivla".to_owned()]);
        assert_eq!(
            normalize_vlacku_state(&state).word_types,
            vec!["gismu".to_owned(), "lujvo".to_owned(), "fu'ivla".to_owned()]
        );
        assert_eq!(
            vlacku_web_url("", &state),
            "/vlacku?mode=rafsi&q=kla&count=40&wordType=brivla"
        );

        // Word queries retain their spelling in search state and URLs.
        // The search creates its lookup key after it checks lexical identity.
        let cyrillic = parse_vlacku_web_route("/vlacku/клама", "");
        assert_eq!(cyrillic.mode, VlackuWebMode::Word);
        assert_eq!(cyrillic.query, "клама");
        assert_eq!(normalize_vlacku_state(&cyrillic).query, "клама");
        assert_eq!(
            parse_vlacku_web_route(&vlacku_web_url("", &normalize_vlacku_state(&cyrillic)), "")
                .query,
            "клама"
        );
        assert_eq!(
            parse_vlacku_web_route(&vlacku_web_url("", &cyrillic), "").query,
            "клама",
            "the raw route round trips"
        );

        let cyrillic_glide = parse_vlacku_web_route("/vlacku/шой", "");
        assert_eq!(cyrillic_glide.mode, VlackuWebMode::Word);
        assert_eq!(normalize_vlacku_state(&cyrillic_glide).query, "шой");

        let zbalermorna =
            parse_vlacku_web_route("/vlacku/\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}", "");
        assert_eq!(zbalermorna.mode, VlackuWebMode::Word);
        assert_eq!(
            normalize_vlacku_state(&zbalermorna).query,
            zbalermorna.query
        );

        let zbalermorna_glide = parse_vlacku_web_route("/vlacku/\u{ed86}\u{eda8}", "");
        assert_eq!(zbalermorna_glide.mode, VlackuWebMode::Word);
        assert_eq!(
            normalize_vlacku_state(&zbalermorna_glide).query,
            zbalermorna_glide.query
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_route_roundtrips_canonical_query_state() {
        let mut state = gimfihi_sample_state(None);
        state.scorer = GimfihiScorer::Phonetic;
        let url = gimfihi_web_url("/jbotci", &state);
        assert!(url.starts_with("/jbotci/gimfihi?"));
        assert!(url.contains("preset=1995"));
        assert!(url.contains("scorer=phonetic"));
        assert!(url.contains("source=cmn%3A%3Auan"));
        assert!(url.contains("shape=ccvcv"));
        assert!(url.contains("letters=source"));
        assert!(url.contains("check-collisions=none"));
        assert!(url.contains("show-collisions=false"));

        let query = url.split_once('?').map(|(_, query)| query).expect("query");
        let reparsed = parse_gimfihi_web_route("/gimfihi", query);
        assert_eq!(reparsed.scorer, GimfihiScorer::Phonetic);
        assert_eq!(gimfihi_web_url("", &reparsed), gimfihi_web_url("", &state));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_route_keeps_custom_preset_distinct_from_the_default() {
        match parse_web_route("/gimfihi", "") {
            WebRoute::Gimfihi(state) => {
                assert_eq!(state.preset, Some(GimfihiPreset::Data1995));
            }
            other => panic!("expected the gimfi'i route, got {other:?}"),
        }
        match parse_web_route("/gimfihi", "preset=") {
            WebRoute::Gimfihi(state) => assert_eq!(state.preset, None),
            other => panic!("expected the gimfi'i route, got {other:?}"),
        }

        let presets = all_presets()
            .iter()
            .copied()
            .map(Some)
            .chain(std::iter::once(None));
        for preset in presets {
            let state = normalize_gimfihi_state(&GimfihiWebState {
                preset,
                ..GimfihiWebState::default()
            });
            let url = gimfihi_web_url("/jbotci", &state);
            assert!(url.starts_with("/jbotci/gimfihi?preset="), "{url}");
            let query = url.split_once('?').map(|(_, query)| query).expect("query");
            let preset_pairs = query
                .split('&')
                .filter(|pair| pair.starts_with("preset="))
                .collect::<Vec<_>>();
            assert_eq!(preset_pairs.len(), 1, "{url}");
            let expected = match preset {
                Some(preset) => format!("preset={}", preset.as_str()),
                None => "preset=".to_owned(),
            };
            assert_eq!(preset_pairs[0], expected, "{url}");
            let reparsed = parse_gimfihi_web_route("/gimfihi", query);
            assert_eq!(reparsed, state, "{url}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_route_defaults_to_classic_scorer_and_omits_it_from_url() {
        let state = GimfihiWebState::default();
        let url = gimfihi_web_url("", &state);
        assert!(!url.contains("scorer="));

        let query = url.split_once('?').map(|(_, query)| query).expect("query");
        assert_eq!(
            parse_gimfihi_web_route("/gimfihi", query).scorer,
            GimfihiScorer::Classic
        );
        assert_eq!(
            parse_gimfihi_web_route("/gimfihi", "scorer=classic").scorer,
            GimfihiScorer::Classic
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_source_word_preview_renders_only_valid_plain_lojban() {
        let plain = gimfihi_source_word_preview("mau");
        assert_eq!(plain.rendered_ipa.as_deref(), Some("maw"));
        assert_eq!(plain.error, None);

        let ipa = gimfihi_source_word_preview("[kæt]");
        assert_eq!(ipa.rendered_ipa, None);
        assert_eq!(ipa.error, None);

        let partial = gimfihi_source_word_preview("kla");
        assert_eq!(partial.rendered_ipa, None);
        assert_eq!(partial.error, None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_source_word_preview_keeps_shared_ipa_resolution_errors() {
        let unsupported = gimfihi_source_word_preview("[ka•ma]");
        assert!(unsupported.rendered_ipa.is_none());

        assert_eq!(
            unsupported.error.as_deref(),
            Some(
                "invalid IPA source `ka•ma`: unsupported IPA segment `•` near `•ma`. Use narrow phonetic IPA. Only the inventory listed in the gimfihi word instructions is supported."
            )
        );

        let schwa = gimfihi_source_word_preview("[əbaut]");
        assert!(schwa.rendered_ipa.is_none());
        assert_eq!(
            schwa.error.as_deref(),
            Some(
                "invalid IPA source `əbaut`: the neutral schwa `ə` has no Lojban vowel — transcribe the full vowel it is actually pronounced as"
            )
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_request_uses_web_state_scorer() {
        let mut state = gimfihi_sample_state(None);
        state.scorer = GimfihiScorer::Phonetic;

        let request = gimfihi_request_from_web_state(&state).expect("gimfihi request");

        assert_eq!(request.scorer, GimfihiScorer::Phonetic);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_invalid_ipa_is_row_only_but_request_errors_stay_global() {
        let invalid_ipa = GimfihiWebState {
            preset: None,
            sources: vec![GimfihiWebSource {
                language: "eng".to_owned(),
                weight: Some("100".to_owned()),
                word: "[əbaut]".to_owned(),
            }],
            ..GimfihiWebState::default()
        };
        let result = build_gimfihi_web_result(&invalid_ipa);
        assert!(result.output.is_none());
        assert!(result.errors.is_empty());

        let invalid_weight = GimfihiWebState {
            sources: vec![GimfihiWebSource {
                language: "eng".to_owned(),
                weight: Some("not-a-weight".to_owned()),
                word: "klama".to_owned(),
            }],
            ..invalid_ipa
        };
        let result = build_gimfihi_web_result(&invalid_weight);
        assert!(result.output.is_none());
        assert_eq!(
            result.errors,
            ["source weight must be an integer from 1 to 999, got `not-a-weight`"]
        );
    }

    /// Issue #1468: Generate checks one row before a request is sent. The
    /// language is first, then the weight, then the word.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_row_check_names_the_first_failing_field() {
        let row = |language: &str, weight: Option<&str>, word: &str| GimfihiWebSource {
            language: language.to_owned(),
            weight: weight.map(str::to_owned),
            word: word.to_owned(),
        };
        let language_message = |language: &str| {
            format!(
                "Invalid source language {language:?}. Use a nonempty code without spaces, such as old-english."
            )
        };
        let language_error =
            check_gimfihi_source_row(&row("", Some("1"), "kat"), None).expect_err("empty language");
        assert_eq!(language_error.field, GimfihiSourceField::Language);
        assert_eq!(language_error.message, language_message(""));

        let spaced = check_gimfihi_source_row(&row("Old English", Some("5"), "kat"), None)
            .expect_err("spaced language");
        assert_eq!(spaced.field, GimfihiSourceField::Language);
        assert_eq!(spaced.message, language_message("old english"));

        let before_ipa = check_gimfihi_source_row(&row("a b", Some("1"), "["), None)
            .expect_err("language before ipa");
        assert_eq!(before_ipa.field, GimfihiSourceField::Language);
        assert_eq!(before_ipa.message, language_message("a b"));

        let missing_weight =
            check_gimfihi_source_row(&row("eng", None, "kat"), None).expect_err("custom weight");
        assert_eq!(missing_weight.field, GimfihiSourceField::Weight);
        assert!(missing_weight.message.contains("eng"), "{missing_weight:?}");

        check_gimfihi_source_row(&row("eng", None, "kat"), Some(GimfihiPreset::Data1995))
            .expect("a preset may omit the weight");

        let empty_word =
            check_gimfihi_source_row(&row("ang", Some("1"), ""), None).expect_err("empty word");
        assert_eq!(empty_word.field, GimfihiSourceField::Word);
        assert_eq!(
            empty_word.message,
            GimfihiError::InvalidSourceWord {
                language: "ang".to_owned(),
                word: String::new(),
            }
            .to_string()
        );

        let schwa =
            check_gimfihi_source_row(&row("eng", Some("5"), "[əbaut]"), None).expect_err("schwa");
        assert_eq!(schwa.field, GimfihiSourceField::Word);
        assert_eq!(
            Some(schwa.message.as_str()),
            gimfihi_source_word_preview("[əbaut]").error.as_deref()
        );

        check_gimfihi_source_row(&row("eng", Some("5"), "kat"), None).expect("usable row");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_web_language_cannot_split_a_record() {
        let mut row = gimfihi_web_source_from_record("eng:5:kat");
        row.language = "eng:500".into();
        assert_eq!(
            check_gimfihi_source_row(&row, None).unwrap_err().field,
            GimfihiSourceField::Language
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_web_weight_accepts_outer_spaces() {
        check_gimfihi_source_row(&gimfihi_web_source_from_record("eng: 5 :kat"), None).unwrap();
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_web_link_controls() {
        for (query, error) in [
            (
                "preset=1995&source=cmn::mlatu",
                GimfihiError::MissingPresetLanguage {
                    language: "hin".into(),
                },
            ),
            (
                "preset=&source=eng:0:kat",
                GimfihiError::InvalidWeight { value: "0".into() },
            ),
            (
                "preset=&source=old+english:5:kat",
                GimfihiError::InvalidSourceLanguage {
                    language: "old english".into(),
                },
            ),
        ] {
            let result = build_gimfihi_web_result(&parse_gimfihi_web_route("", query));
            assert_eq!(result.state.sources.len(), 1);
            assert_eq!(result.errors, [error.to_string()]);
            assert!(result.output.is_none());
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_web_ipa_keeps_case() {
        for scorer in [GimfihiScorer::Classic, GimfihiScorer::Phonetic] {
            let mut state = parse_gimfihi_web_route(
                "",
                "preset=&source=eng:500:%5Bk%C3%A6t%5D&source=spa:500:gato",
            );
            state.scorer = scorer;
            let output = build_gimfihi_web_result(&state).output.unwrap();
            assert_eq!(output.resolved_sources[0].word, "kat");
            assert_eq!(output.resolved_sources[0].ipa.as_deref(), Some("kæt"));
            state.sources[0].word = "[Kæt]".into();
            let result = build_gimfihi_web_result(&state);
            assert!(
                result.output.is_none() && result.errors.is_empty(),
                "{scorer:?}"
            );
            let error = check_gimfihi_source_row(&result.state.sources[0], None).unwrap_err();
            assert_eq!(error.field, GimfihiSourceField::Word);
            assert!(error.message.contains('K'));
            assert_eq!(normalize_gimfihi_state(&result.state), result.state);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_web_old_links() {
        for query in [
            "preset=&source=eng:500:kat&source=spa:500:gato",
            "preset=&source=eng:500:%5Bk%C3%A6t%5D&source=spa:500:gato&scorer=phonetic&shape=ccvcv",
            "source=cmn::mlatu&source=hin::gato&source=eng::kat&source=spa::gato&source=rus::kot&source=ara::kat",
            "preset=1995&source=CMN:400:KLAMA&source=hin::klama&source=eng::klama&source=spa::klama&source=rus::klama&source=ara::klama&shape=cvccv",
        ] {
            let state = parse_gimfihi_web_route("", query);
            let result = build_gimfihi_web_result(&state);
            let output = result.output.unwrap();
            let url = gimfihi_web_url("", &state);
            let restored = parse_gimfihi_web_route("", url.split_once('?').unwrap().1);
            assert_eq!(restored, state);
            assert_eq!(
                build_gimfihi_web_result(&restored).output.as_ref(),
                Some(&output)
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_route_accepts_apostrophe_aliases_but_generates_ascii_path() {
        let query = gimfihi_web_url("", &gimfihi_sample_state(None))
            .split_once('?')
            .map(|(_, query)| query.to_owned())
            .expect("query");
        for path in ["/gimfi'i", "/gimfi%27i"] {
            let route = parse_web_route(path, &query);
            assert!(matches!(route, WebRoute::Gimfihi(_)), "{path}");
            assert!(web_route_url("", &route).starts_with("/gimfihi?"));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_route_rejects_old_misspelling_aliases() {
        for path in ["/gimfihe", "/gimfi'e", "/gimfi%27e"] {
            let route = parse_web_route(path, "");
            assert!(!matches!(route, WebRoute::Gimfihi(_)), "{path}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn default_web_route_is_dictionary() {
        assert!(matches!(WebRoute::default(), WebRoute::Vlacku(_)));
        assert_eq!(web_route_url("", &parse_web_route("/", "")), "/vlacku");
        assert_eq!(
            web_route_url("/jbotci", &parse_web_route("/", "")),
            "/jbotci/vlacku"
        );
        assert_eq!(
            blocking::build_computed_page_meta("", &parse_web_route("/", "")).title,
            "jbotci vlacku"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn route_page_meta_defers_parse_and_generation_derived_fields() {
        // Route metadata is what a UI thread may build; it stops short of the
        // gentufa parser and the gimfi'i generator, whose results reach the
        // document through the compute worker instead (issue #913).
        let gentufa_state = GentufaWebState {
            text: "mi klama".to_owned(),
            dialect: None,
            view_mode: GentufaWebViewMode::Blocks,
            output: GentufaTextOutput::Groups,
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
        };
        let gentufa_route = build_route_page_meta("", &WebRoute::Gentufa(gentufa_state.clone()));
        let gentufa_computed =
            blocking::build_computed_page_meta("", &WebRoute::Gentufa(gentufa_state.clone()));
        assert_eq!(gentufa_route.title, gentufa_computed.title);
        assert_eq!(gentufa_route.canonical_url, gentufa_computed.canonical_url);
        assert_eq!(
            gentufa_route.description,
            GENTUFA_DEFAULT_METADATA_DESCRIPTION
        );
        assert_ne!(gentufa_route.description, gentufa_computed.description);
        assert!(gentufa_route.image.is_none());
        assert!(gentufa_computed.image.is_some());
        // Blank metadata is what an unparsed route reports, so the two agree
        // whenever there is nothing to parse.
        let blank_state = GentufaWebState::default();
        assert_eq!(
            build_route_page_meta("", &WebRoute::Gentufa(blank_state.clone())),
            blocking::build_computed_page_meta("", &WebRoute::Gentufa(blank_state))
        );

        let gimfihi_state = gimfihi_sample_state(Some("nanpe"));
        let gimfihi_route = build_route_page_meta("", &WebRoute::Gimfihi(gimfihi_state.clone()));
        let gimfihi_computed =
            blocking::build_computed_page_meta("", &WebRoute::Gimfihi(gimfihi_state));
        assert_eq!(gimfihi_route.title, "jbotci gimfi'i");
        assert_eq!(gimfihi_computed.title, "nanpe - jbotci gimfi'i");
        assert_eq!(gimfihi_route.canonical_url, gimfihi_computed.canonical_url);
        assert_ne!(gimfihi_route.description, gimfihi_computed.description);

        // The vlacku description names the top match, which takes a dictionary
        // search; the route reports the query and the mode instead.
        let vlacku_state = VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "klama".to_owned(),
            count: VLACKU_WEB_DEFAULT_COUNT,
            word_types: Vec::new(),
        };
        let vlacku_route = build_route_page_meta("", &WebRoute::Vlacku(vlacku_state.clone()));
        let vlacku_computed =
            blocking::build_computed_page_meta("", &WebRoute::Vlacku(vlacku_state.clone()));
        assert_eq!(vlacku_route.title, vlacku_computed.title);
        assert_eq!(vlacku_route.canonical_url, vlacku_computed.canonical_url);
        assert_eq!(
            vlacku_route.description,
            "Exact lookup for \u{201c}klama\u{201d}."
        );
        assert!(
            vlacku_computed.description.contains("comes/goes"),
            "{}",
            vlacku_computed.description
        );
        // The result-derived builder reproduces the computed description from a
        // search the caller already has.
        assert_eq!(
            build_vlacku_page_meta_from_result("", &build_vlacku_web_result(&vlacku_state)),
            vlacku_computed
        );

        // With nothing to parse, generate or look up, both builders agree.
        let blank_vlacku = VlackuWebState::default();
        assert_eq!(
            build_route_page_meta("", &WebRoute::Vlacku(blank_vlacku.clone())),
            blocking::build_computed_page_meta("", &WebRoute::Vlacku(blank_vlacku))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_metadata_uses_highlighted_candidate_and_sources() {
        let state = gimfihi_sample_state(Some("nanpe"));
        let meta = blocking::build_computed_page_meta("", &WebRoute::Gimfihi(state));

        assert_eq!(meta.title, "nanpe - jbotci gimfi'i");
        assert!(meta.description.starts_with("nanpe = cmn:uan ×347"));
        assert!(meta.description.contains("eng:ekspekt ×160"));
        assert!(meta.canonical_url.starts_with("/gimfihi?"));
        assert!(meta.canonical_url.contains("highlight=nanpe"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_metadata_preserves_each_sources_original_representation() {
        let sources = vec![
            new!(ResolvedSource {
                language: "eng".to_owned(),
                weight: 160,
                word: "fyrment".to_owned(),
                ipa: Some("fɚmɛnt".to_owned()),
            }),
            new!(ResolvedSource {
                language: "spa".to_owned(),
                weight: 347,
                word: "ferment".to_owned(),
                ipa: None,
            }),
        ];

        assert_eq!(
            gimfihi_metadata_description("femre", &sources, GimfihiScorer::Phonetic),
            "femre = eng:[fɚmɛnt] ×160 + spa:ferment ×347 (phonetic scoring)"
        );
        assert_eq!(
            gimfihi_metadata_description("femre", &sources, GimfihiScorer::Classic),
            "femre = eng:[fɚmɛnt] ×160 + spa:ferment ×347"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_classic_plain_metadata_format_is_unchanged() {
        let sources = vec![
            new!(ResolvedSource {
                language: "cmn".to_owned(),
                weight: 347,
                word: "uan".to_owned(),
                ipa: None,
            }),
            new!(ResolvedSource {
                language: "eng".to_owned(),
                weight: 160,
                word: "ekspekt".to_owned(),
                ipa: None,
            }),
        ];

        assert_eq!(
            gimfihi_metadata_description("nanpe", &sources, GimfihiScorer::Classic),
            "nanpe = cmn:uan ×347 + eng:ekspekt ×160"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_metadata_describes_nondefault_scorer() {
        let mut state = GimfihiWebState::default();
        state.scorer = GimfihiScorer::Phonetic;

        let meta = blocking::build_computed_page_meta("", &WebRoute::Gimfihi(state.clone()));

        assert!(meta.description.contains("phonetic scoring"));
        // With no source words there is nothing to generate, so the route
        // reports the same thing.
        assert_eq!(meta, build_route_page_meta("", &WebRoute::Gimfihi(state)));
        assert!(meta.canonical_url.contains("scorer=phonetic"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gimfihi_metadata_falls_back_to_winner_for_invalid_highlight() {
        let state = gimfihi_sample_state(Some("zzzzz"));
        let meta = blocking::build_computed_page_meta("", &WebRoute::Gimfihi(state));

        assert_eq!(meta.title, "kanpe - jbotci gimfi'i");
        assert!(meta.description.starts_with("kanpe = "));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cukta_route_parses_section_index_and_search_shapes() {
        let root = parse_cukta_web_route("/cukta/", "");
        assert_eq!(
            cukta_web_url("", &root),
            "/cukta/section/section-what-is-lojban"
        );

        let section = parse_cukta_web_route("/cukta/section/section-what-is-lojban", "");
        assert_eq!(
            cukta_web_url("", &section),
            "/cukta/section/section-what-is-lojban"
        );

        let index = parse_cukta_web_route("/cukta/index", "");
        assert_eq!(cukta_web_url("", &index), "/cukta/index");

        let search = parse_cukta_web_route(
            "/cukta/search",
            "?mode=valsi&q=lojban&count=40&target=section,example",
        );
        let CuktaWebView::Search(search_state) = search.view else {
            panic!("expected search state");
        };
        assert_eq!(search_state.mode, CuktaWebMode::Word);
        assert_eq!(search_state.query, "lojban");
        assert_eq!(search_state.count, 40);
        assert_eq!(
            search_state.targets,
            vec![CuktaSearchTarget::Section, CuktaSearchTarget::Example]
        );

        // The query travels as written and is folded where it is searched.
        let cyrillic = parse_cukta_web_route("/cukta/search", "?mode=valsi&q=ложбан");
        let folded = normalize_cukta_state(&cyrillic);
        let CuktaWebView::Search(search_state) = cyrillic.view else {
            panic!("expected search state");
        };
        assert_eq!(search_state.mode, CuktaWebMode::Word);
        assert_eq!(search_state.query, "ложбан");
        let CuktaWebView::Search(folded_state) = folded.view else {
            panic!("expected search state");
        };
        assert_eq!(folded_state.query, "lojban");

        let cyrillic_glide =
            normalize_cukta_state(&parse_cukta_web_route("/cukta/search", "?mode=valsi&q=шой"));
        let CuktaWebView::Search(search_state) = cyrillic_glide.view else {
            panic!("expected search state");
        };
        assert_eq!(search_state.mode, CuktaWebMode::Word);
        assert_eq!(search_state.query, "coi");

        let zbalermorna = normalize_cukta_state(&parse_cukta_web_route(
            "/cukta/search",
            "?mode=valsi&q=\u{ed84}\u{eda3}\u{ed96}\u{ed90}\u{eda0}\u{ed97}",
        ));
        let CuktaWebView::Search(search_state) = zbalermorna.view else {
            panic!("expected search state");
        };
        assert_eq!(search_state.mode, CuktaWebMode::Word);
        assert_eq!(search_state.query, "lojban");

        let zbalermorna_glide = normalize_cukta_state(&parse_cukta_web_route(
            "/cukta/search",
            "?mode=valsi&q=\u{ed86}\u{eda8}",
        ));
        let CuktaWebView::Search(search_state) = zbalermorna_glide.view else {
            panic!("expected search state");
        };
        assert_eq!(search_state.mode, CuktaWebMode::Word);
        assert_eq!(search_state.query, "coi");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn routes_carry_editable_text_exactly() {
        // A link must open on the state it was made from: surrounding
        // whitespace, an explicitly emptied optional field, non-Latin orthography
        // and URL-reserved characters all survive the round trip untouched.
        for (text, dialect) in [
            ("  mi klama  ", Some("  (cbm)  ")),
            ("mi klama", Some("")),
            ("ta gerku\n .i mi klama", None),
            ("zo'e & do = mi + ko #1 100% ¿lo?", Some("(cbm) & (xbm)")),
            ("клама шой", Some("")),
            ("\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}", None),
            ("\u{1f600} mi klama", None),
        ] {
            let state = GentufaWebState {
                text: text.to_owned(),
                dialect: dialect.map(str::to_owned),
                view_mode: GentufaWebViewMode::Tree,
                output: GentufaTextOutput::Groups,
                show_elided: true,
                show_glosses: false,
                show_compounds: false,
            };
            let url = gentufa_web_url("/jbotci", &state);
            let query = url.split_once('?').map(|(_, query)| query).unwrap_or("");
            let parsed = parse_gentufa_web_route("/jbotci/gentufa", query);
            assert_eq!(parsed, state, "{url}");
            assert_eq!(
                parsed.dialect.is_some(),
                dialect.is_some(),
                "an explicitly empty dialect stays explicit: {url}"
            );
        }
        // Normalization is still available, and is what analysis uses.
        let padded = GentufaWebState {
            text: "  mi klama  ".to_owned(),
            dialect: Some("   ".to_owned()),
            ..GentufaWebState::default()
        };
        let normalized = normalize_gentufa_state(&padded);
        assert_eq!(normalized.text, "mi klama");
        assert_eq!(normalized.dialect, None);

        // The same exactness holds for the other linked tools' queries.
        let vlacku = VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Meaning,
            query: "  going & coming  ".to_owned(),
            count: 40,
            word_types: vec!["brivla".to_owned()],
        };
        let url = vlacku_web_url("", &vlacku);
        assert_eq!(
            parse_vlacku_web_route("/vlacku", url.split_once('?').expect("query").1),
            vlacku,
            "{url}"
        );
        let cukta = CuktaWebState {
            view: CuktaWebView::Search(CuktaWebSearchState {
                mode: CuktaWebMode::Word,
                query: "  tanru & ke  ".to_owned(),
                count: 40,
                targets: vec![CuktaSearchTarget::Example],
            }),
        };
        let url = cukta_web_url("", &cukta);
        assert_eq!(
            parse_cukta_web_route("/cukta/search", url.split_once('?').expect("query").1),
            cukta,
            "{url}"
        );
        let gimfihi = GimfihiWebState {
            preset: Some(GimfihiPreset::Ilmen6),
            sources: vec![GimfihiWebSource {
                language: "eng".to_owned(),
                weight: Some("5".to_owned()),
                word: "go".to_owned(),
            }],
            ..GimfihiWebState::default()
        };
        let url = gimfihi_web_url("", &gimfihi);
        assert_eq!(
            parse_gimfihi_web_route("/gimfihi", url.split_once('?').expect("query").1),
            gimfihi,
            "{url}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_route_round_trips_primary_url_state() {
        assert!(!GentufaWebState::default().show_glosses);
        assert!(!GentufaWebOptions::default().show_glosses);

        let state = parse_gentufa_web_route(
            "/gentufa",
            "?text=mi+klama&dialect=%28cbm%29&view=tree&glosses=true&elided=true",
        );

        assert_eq!(state.text, "mi klama");
        assert_eq!(state.dialect.as_deref(), Some("(cbm)"));
        assert_eq!(state.view_mode, GentufaWebViewMode::Tree);
        assert!(state.show_glosses);
        assert!(state.show_elided);
        assert_eq!(
            gentufa_web_url("/jbotci", &state),
            "/jbotci/gentufa?text=mi+klama&dialect=%28cbm%29&view=tree&glosses=true&elided=true"
        );

        let ipa_state = parse_gentufa_web_route("/gentufa", "?view=ipa");
        assert_eq!(ipa_state.view_mode, GentufaWebViewMode::Blocks);
        assert_eq!(ipa_state.output, GentufaTextOutput::Ipa);
        assert_eq!(gentufa_web_url("", &ipa_state), "/gentufa?output=ipa");

        let padded_ipa = parse_gentufa_web_route("/gentufa", "?view=%20ipa");
        assert_eq!(padded_ipa.output, GentufaTextOutput::Ipa);
        let last_view = parse_gentufa_web_route("/gentufa", "?view=ipa&view=tree");
        assert_eq!(last_view.view_mode, GentufaWebViewMode::Tree);
        assert_eq!(last_view.output, GentufaTextOutput::Groups);
        let explicit_groups = parse_gentufa_web_route("/gentufa", "?view=ipa&output=groups");
        assert_eq!(explicit_groups.output, GentufaTextOutput::Groups);
        assert_eq!(GentufaTextOutput::Ipa.tab_label(), "IPA");
        assert_eq!(GentufaTextOutput::Ipa.query_value(), "ipa");

        let plain_state = parse_gentufa_web_route("/gentufa", "?output=plain");
        assert_eq!(plain_state.output, GentufaTextOutput::Plain);
        assert_eq!(gentufa_web_url("", &plain_state), "/gentufa?output=plain");
        assert_eq!(
            parse_gentufa_web_route("/gentufa", "?output=plain"),
            plain_state
        );
        let mekso_state = parse_gentufa_web_route("/gentufa", "?output=mekso");
        assert_eq!(mekso_state.output, GentufaTextOutput::Mekso);
        assert_eq!(mekso_state.output.tab_label(), "mekso");
        assert_eq!(
            mekso_state.output.tab_title(),
            "Normalized text with inline math"
        );
        assert_eq!(gentufa_web_url("", &mekso_state), "/gentufa?output=mekso");
        assert_eq!(
            parse_gentufa_web_route("/gentufa", "?output=mekso"),
            mekso_state
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn gentufa_export_route_round_trips_export_url_state() {
        let request = parse_gentufa_web_export_request(
            "?text=mi+klama&dialect=%28cbm%29&view=tree&glosses=true&elided=true&script=cyrillic",
        );
        assert_eq!(request.state.text, "mi klama");
        assert_eq!(request.state.dialect.as_deref(), Some("(cbm)"));
        assert_eq!(request.state.view_mode, GentufaWebViewMode::Blocks);
        assert!(request.state.show_glosses);
        assert!(request.state.show_elided);
        assert_eq!(request.orthography, GentufaOrthography::Cyrillic);
        assert_eq!(
            gentufa_export_url(
                "/jbotci",
                &request.state,
                GentufaExportFormat::Svg,
                request.orthography
            ),
            "/jbotci/gentufa.svg?text=mi+klama&dialect=%28cbm%29&glosses=true&elided=true&script=cyrillic"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn web_route_and_metadata_follow_v0_page_details() {
        let route = parse_web_route("/vlacku/klama", "");
        assert_eq!(web_route_url("/jbotci", &route), "/jbotci/vlacku/klama");
        let meta = blocking::build_computed_page_meta("/jbotci", &route);
        assert_eq!(meta.title, "klama - jbotci vlacku");
        assert!(
            meta.description.contains("comes/goes"),
            "{}",
            meta.description
        );
        assert_eq!(meta.canonical_url, "/jbotci/vlacku/klama");
        assert!(meta.image.is_none());

        let blank_vlacku = blocking::build_computed_page_meta("", &parse_web_route("/vlacku", ""));
        assert_eq!(blank_vlacku.title, "jbotci vlacku");

        let rafsi =
            blocking::build_computed_page_meta("", &parse_web_route("/vlacku", "mode=rafsi&q=kla"));
        assert_eq!(rafsi.title, "kla - jbotci vlacku");
        assert!(
            rafsi.description.contains("comes/goes"),
            "{}",
            rafsi.description
        );

        let gentufa = blocking::build_computed_page_meta(
            "",
            &WebRoute::Gentufa(GentufaWebState {
                text: "mi klama".to_owned(),
                dialect: None,
                view_mode: GentufaWebViewMode::Blocks,
                output: GentufaTextOutput::Groups,
                show_elided: false,
                show_glosses: false,
                show_compounds: true,
            }),
        );
        assert_eq!(gentufa.title, "mi klama - jbotci gentufa");
        assert!(!gentufa.description.starts_with("Parse succeeded:"));
        assert!(!gentufa.description.trim().is_empty());
        let image = gentufa.image.as_ref().expect("gentufa social image");
        assert_eq!(image.href, "/gentufa.png?text=mi+klama");
        assert!(image.width > 0);
        assert!(image.height > 0);

        let failure = blocking::build_computed_page_meta(
            "",
            &WebRoute::Gentufa(GentufaWebState {
                text: "perhaps".to_owned(),
                dialect: None,
                view_mode: GentufaWebViewMode::Blocks,
                output: GentufaTextOutput::Groups,
                show_elided: false,
                show_glosses: false,
                show_compounds: true,
            }),
        );
        assert!(
            failure
                .description
                .starts_with("error morphology.invalid-apostrophe")
        );
        assert!(failure.description.contains("\nwhile parsing "));
        assert!(failure.description.contains("\nreason:"));
        assert!(failure.image.is_none());

        let first_cukta =
            blocking::build_computed_page_meta("", &parse_web_route("/cukta/section/1.1", ""));
        assert!(
            first_cukta.title.contains("Chapter 1."),
            "{}",
            first_cukta.title
        );
        assert!(first_cukta.image.is_some());
        let later_cukta =
            blocking::build_computed_page_meta("", &parse_web_route("/cukta/section/1.2", ""));
        assert!(
            later_cukta.title.contains("Chapter 1."),
            "{}",
            later_cukta.title
        );
        assert!(later_cukta.image.is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn page_head_assets_follow_metadata_canonical_base_path() {
        let meta =
            blocking::build_computed_page_meta("/jbotci", &parse_web_route("/vlacku/klama", ""));
        let head = build_page_head(&meta);

        assert_eq!(head.title, "klama - jbotci vlacku");
        assert_eq!(head.canonical_url, "/jbotci/vlacku/klama");
        assert_eq!(head.manifest_href, "/jbotci/assets/manifest.webmanifest");
        assert_eq!(head.icon_href, "/jbotci/assets/icons/jbotci-icon-192.png");
        assert_eq!(
            head.apple_touch_icon_href,
            "/jbotci/assets/icons/apple-touch-icon.png"
        );
        assert_eq!(head.twitter_card, "summary");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn page_head_metadata_block_escapes_text_and_attributes() {
        let meta = page_meta(
            "A & <B>".to_owned(),
            "Quote \" & <desc>".to_owned(),
            "/jbotci/gentufa?text=a&b=\"".to_owned(),
            Some(social_image(
                "/jbotci/assets/social/image\".png".to_owned(),
                1200,
                630,
            )),
        );
        let block = render_page_head_metadata_block(Some("https://example.test"), &meta, true);

        assert!(block.contains(META_BLOCK_START));
        assert!(block.contains("<title>A &amp; &lt;B&gt;</title>"));
        assert!(block.contains("content=\"Quote &quot; &amp; &lt;desc&gt;\""));
        assert!(
            block.contains("content=\"https://example.test/jbotci/gentufa?text=a&amp;b=&quot;\"")
        );
        assert!(block.contains("name=\"twitter:card\" content=\"summary_large_image\""));
        assert!(
            block.contains("content=\"https://example.test/jbotci/assets/social/image&quot;.png\"")
        );
        assert!(block.contains(META_BLOCK_END));

        // Each tag except the title has the mark, so the page can replace it.
        let tags = block
            .lines()
            .filter(|line| line.starts_with("<meta ") || line.starts_with("<link "))
            .collect::<Vec<_>>();
        assert_eq!(tags.len() + 3, block.trim().lines().count(), "{block}");
        for tag in tags {
            let mark = tag.split(' ').nth(1);
            assert_eq!(mark, Some(PAGE_HEAD_MARK_ATTRIBUTE), "{tag}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn erased_gentufa_input_keeps_a_success_without_a_pronunciation() {
        for text in ["mi si", "do su", ".", "y", "mi klama sa y"] {
            let state = GentufaWebState {
                text: text.to_owned(),
                ..GentufaWebState::default()
            };
            let request = GentufaWebRequest {
                text: text.to_owned(),
                options: GentufaWebOptions::default(),
            };
            let response = run_web_compute_request(WebComputeRequest::GentufaPage {
                base_path: String::new(),
                state: state.clone(),
                request: request.clone(),
            })
            .unwrap_or_else(|error| panic!("compute {text:?}: {error}"));
            let WebComputeResponse::GentufaPage { result, meta } = response else {
                panic!("expected gentufa page for {text:?}");
            };
            let GentufaWebResult::Success(success) = &result else {
                panic!("expected success for {text:?}, got {result:?}");
            };
            assert_eq!(success.surface_text, text, "{text:?}");
            assert_eq!(success.brackets_text, "", "{text:?}");
            assert!(success.blocks_layout.blocks.is_empty(), "{text:?}");
            assert!(success.tree_rows.is_empty(), "{text:?}");
            assert!(
                success.diagnostics.is_empty(),
                "{text:?} {:?}",
                success.diagnostics
            );
            assert!(
                matches!(success.ipa_text.as_data(), GentufaIpaTextData::Absence),
                "{text:?} {:?}",
                success.ipa_text
            );
            let route = WebRoute::Gentufa(state.clone());
            let route_meta = build_route_page_meta("", &route);
            assert_eq!(meta, route_meta, "{text:?}");
            let direct =
                parse_gentufa_indexed_for_web(&IndexedSource::borrowed(text), &request.options);
            assert_eq!(result, direct, "{text:?}");
            assert_eq!(
                meta,
                build_gentufa_page_meta_from_result(
                    "",
                    &state,
                    &direct,
                    &IndexedSource::borrowed(text)
                ),
                "{text:?}"
            );
            assert_eq!(
                meta,
                blocking::build_computed_page_meta("", &route),
                "{text:?}"
            );
            if text == "mi si" {
                assert_eq!(meta.title, "mi si - jbotci gentufa");
                assert_eq!(meta.canonical_url, "/gentufa?text=mi+si");
                assert_eq!(meta.description, GENTUFA_DEFAULT_METADATA_DESCRIPTION);
                assert!(meta.image.is_none());
            }
        }

        let state = GentufaWebState {
            text: "mi si".to_owned(),
            ..GentufaWebState::default()
        };
        let request_json = serde_json::to_string(&WebComputeRequest::GentufaPage {
            base_path: String::new(),
            state: state.clone(),
            request: GentufaWebRequest {
                text: state.text.clone(),
                options: GentufaWebOptions::default(),
            },
        })
        .expect("request json");
        let response_json = run_web_compute_request_json(&request_json).expect("json compute");
        let response_value: serde_json::Value =
            serde_json::from_str(&response_json).expect("response json");
        assert_eq!(response_value["type"], "gentufa-page");
        assert_eq!(response_value["result"]["status"], "success");
        assert!(response_value["result"]["ipa-text"].is_null());
        let response: WebComputeResponse =
            serde_json::from_str(&response_json).expect("response round trip");
        let WebComputeResponse::GentufaPage { result, .. } = response else {
            panic!("expected gentufa page");
        };
        let GentufaWebResult::Success(success) = result else {
            panic!("expected success");
        };
        assert!(matches!(
            success.ipa_text.as_data(),
            GentufaIpaTextData::Absence
        ));

        let pronunciation = new!(GentufaIpaText::Pronunciation("mi ˈkla.ma".to_owned()));
        let pronunciation_json = serde_json::to_string(&pronunciation).expect("pronunciation json");
        assert_eq!(pronunciation_json, "\"mi ˈkla.ma\"");
        assert_eq!(
            serde_json::from_str::<GentufaIpaText>(&pronunciation_json).expect("pronunciation"),
            pronunciation
        );
        let absence = new!(GentufaIpaText::Absence);
        assert_eq!(
            serde_json::to_string(&absence).expect("absence json"),
            "null"
        );
        assert_eq!(
            serde_json::from_str::<GentufaIpaText>("null").expect("absence"),
            absence
        );
        let ipa_error = new!(GentufaIpaText::Error {
            message: "failed to render IPA: no pronounceable words".to_owned(),
        });
        let error_json = serde_json::to_string(&ipa_error).expect("error json");
        assert_eq!(
            error_json,
            "{\"message\":\"failed to render IPA: no pronounceable words\"}"
        );
        assert_eq!(
            serde_json::from_str::<GentufaIpaText>(&error_json).expect("ipa error"),
            ipa_error
        );

        assert_eq!(
            parse_gentufa_indexed_for_web(
                &IndexedSource::borrowed(" \n "),
                &GentufaWebOptions::default()
            ),
            GentufaWebResult::Blank
        );

        let empty_state = GentufaWebState::default();
        let sample = GentufaWebResult::Success(parse_success(DEFAULT_GENTUFA_TEXT));
        let sample_meta = build_gentufa_page_meta_from_result(
            "",
            &empty_state,
            &sample,
            &IndexedSource::borrowed(DEFAULT_GENTUFA_TEXT),
        );
        assert_eq!(
            sample_meta,
            build_route_page_meta("", &WebRoute::Gentufa(empty_state))
        );
        assert_eq!(
            sample_meta.description,
            GENTUFA_DEFAULT_METADATA_DESCRIPTION
        );
        assert!(sample_meta.image.is_none());

        let ordinary = blocking::build_computed_page_meta(
            "",
            &WebRoute::Gentufa(GentufaWebState {
                text: "mi klama".to_owned(),
                ..GentufaWebState::default()
            }),
        );
        let image = ordinary.image.as_ref().expect("ordinary gentufa image");
        assert_eq!(image.href, "/gentufa.png?text=mi+klama");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn web_compute_gentufa_metadata_ignores_a_parse_of_text_the_route_lacks() {
        // The default gentufa view parses a sample so the page is not blank
        // while its URL stays bare, which is exactly the payload the client
        // sends: empty route state, non-empty parse request. Metadata describes
        // the route, so the sample's bracket preview and social image stay out
        // of it - a gentufa.png naming no text is not even a valid export.
        let state = GentufaWebState::default();
        assert!(state.text.is_empty());
        let request = GentufaWebRequest {
            text: DEFAULT_GENTUFA_TEXT.to_owned(),
            options: GentufaWebOptions::default(),
        };

        let response = run_web_compute_request(WebComputeRequest::GentufaPage {
            base_path: "/jbotci".to_owned(),
            state: state.clone(),
            request,
        })
        .expect("gentufa compute succeeds");

        let WebComputeResponse::GentufaPage { result, meta } = response else {
            panic!("expected gentufa page response");
        };
        assert!(
            matches!(result, GentufaWebResult::Success(_)),
            "the default sample parses, so only the route keeps its parse out of the metadata"
        );
        assert_eq!(
            meta,
            build_route_page_meta("/jbotci", &WebRoute::Gentufa(state))
        );
        assert_eq!(meta.canonical_url, "/jbotci/gentufa");
        assert_eq!(meta.description, GENTUFA_DEFAULT_METADATA_DESCRIPTION);
        assert!(meta.image.is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn web_compute_gentufa_matches_direct_builder() {
        let state = GentufaWebState {
            text: "mi klama".to_owned(),
            dialect: None,
            view_mode: GentufaWebViewMode::Blocks,
            output: GentufaTextOutput::Groups,
            show_elided: false,
            show_glosses: false,
            show_compounds: true,
        };
        let request = GentufaWebRequest {
            text: state.text.clone(),
            options: GentufaWebOptions::default(),
        };

        let response = run_web_compute_request(WebComputeRequest::GentufaPage {
            base_path: "/jbotci".to_owned(),
            state: state.clone(),
            request: request.clone(),
        })
        .expect("gentufa compute succeeds");

        let WebComputeResponse::GentufaPage { result, meta } = response else {
            panic!("expected gentufa page response");
        };
        let direct = parse_gentufa_indexed_for_web(
            &jbotci_source::IndexedSource::borrowed(&request.text),
            &request.options,
        );
        assert_eq!(result, direct);
        assert_eq!(
            meta,
            build_gentufa_page_meta_from_result(
                "/jbotci",
                &state,
                &direct,
                &IndexedSource::borrowed(&request.text)
            )
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn web_compute_diagnostic_metadata_uses_the_request_coordinates() {
        let state = GentufaWebState {
            text: " \nzoi gy. 😀".to_owned(),
            ..GentufaWebState::default()
        };
        let request = GentufaWebRequest {
            text: state.text.clone(),
            options: GentufaWebOptions::default(),
        };
        let response = run_web_compute_request(WebComputeRequest::GentufaPage {
            base_path: "/jbotci".to_owned(),
            state,
            request,
        })
        .unwrap();
        let WebComputeResponse::GentufaPage { result, meta } = response else {
            panic!("expected gentufa page response");
        };
        assert!(matches!(result, GentufaWebResult::Error(_)));
        assert_eq!(
            meta.description,
            "error morphology.unterminated-zoi-quote 2:9:\nunterminated ZOI quote\nwhile parsing ZOI quote\nmorphology detail: unterminated ZOI quote (gy)\nreason: expected closing delimiter",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn web_compute_cukta_and_vlacku_match_direct_builders() {
        let cukta_state = CuktaWebState::default();
        let cukta_response = run_web_compute_request(WebComputeRequest::CuktaPage {
            base_path: String::new(),
            state: cukta_state.clone(),
        })
        .expect("cukta compute succeeds");
        let WebComputeResponse::CuktaPage { page, meta } = cukta_response else {
            panic!("expected cukta page response");
        };
        assert_eq!(page, build_cukta_web_page("", &cukta_state));
        assert_eq!(
            meta,
            build_route_page_meta("", &WebRoute::Cukta(cukta_state.clone()))
        );

        let vlacku_state = VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "klama".to_owned(),
            count: 10,
            word_types: Vec::new(),
        };
        let vlacku_response = run_web_compute_request(WebComputeRequest::VlackuPage {
            base_path: String::new(),
            state: vlacku_state.clone(),
        })
        .expect("vlacku compute succeeds");
        let WebComputeResponse::VlackuPage { result, meta } = vlacku_response else {
            panic!("expected vlacku page response");
        };
        assert_eq!(result, build_vlacku_web_result(&vlacku_state));
        assert_eq!(meta, build_vlacku_page_meta_from_result("", &result));
        // The exact description comes out of the search the worker already ran,
        // so it matches what a blocking caller gets from its own search.
        assert_eq!(
            meta,
            blocking::build_computed_page_meta("", &WebRoute::Vlacku(vlacku_state))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn web_compute_json_round_trips_embedding_corpus_response() {
        let request =
            serde_json::to_string(&WebComputeRequest::EmbeddingCorpusJson).expect("valid request");
        let response_json = run_web_compute_request_json(&request).expect("compute succeeds");
        let response =
            serde_json::from_str::<WebComputeResponse>(&response_json).expect("valid response");
        let WebComputeResponse::EmbeddingCorpusJson { json } = response else {
            panic!("expected embedding corpus response");
        };
        assert!(json.contains(jbotci_embedding_inputs::DEFAULT_MODEL_KEY));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cukta_chapter_metadata_uses_available_chapter_image() {
        let site = embedded_cll_site().expect("embedded CLL site");
        let (section_id, expected_file_name) = site
            .chapters
            .iter()
            .find_map(|chapter| {
                let file_name = chapter
                    .prelude_blocks
                    .iter()
                    .find_map(|block| match block {
                        CllBlock::Media { src, .. } => src.rsplit('/').next().map(str::to_owned),
                        _ => None,
                    })?;
                let section_id = chapter.root_section_ids.first()?.clone();
                Some((section_id, file_name))
            })
            .expect("at least one CLL chapter image");

        let meta = blocking::build_computed_page_meta(
            "/jbotci",
            &WebRoute::Cukta(CuktaWebState {
                view: CuktaWebView::Section {
                    reference: section_id,
                },
            }),
        );
        let image = meta.image.as_ref().expect("chapter image metadata");
        assert!(image.href.ends_with(&expected_file_name));
        assert!(image.href.starts_with("/jbotci/assets/cll/media/"));
        assert!(image.width > 0);
        assert!(image.height > 0);
    }

    /// The IDs of the examples and the targets of the section and example links
    /// in `value`, the JSON of a part of a page. This reads every value of the
    /// JSON, so it finds a name that a walk over the model could miss.
    #[requires(true)]
    #[ensures(true)]
    fn collect_json_page_names(
        value: &serde_json::Value,
        example_ids: &mut BTreeSet<String>,
        link_targets: &mut BTreeSet<String>,
    ) {
        match value {
            serde_json::Value::Object(fields) => {
                if let Some(example_id) = fields
                    .get("example")
                    .and_then(|example| example.get("example_id"))
                    .and_then(serde_json::Value::as_str)
                {
                    example_ids.insert(example_id.to_owned());
                }
                if let Some(link) = fields.get("link")
                    && matches!(link["kind"].as_str(), Some("section" | "example"))
                {
                    let target = link["target"].as_str().expect("a link has a target");
                    link_targets.insert(target.to_owned());
                }
                for field in fields.values() {
                    collect_json_page_names(field, example_ids, link_targets);
                }
            }
            serde_json::Value::Array(items) => {
                for item in items {
                    collect_json_page_names(item, example_ids, link_targets);
                }
            }
            _ => {}
        }
    }

    /// The cukta page that the compute worker returns for `view`, after its
    /// round trip through JSON.
    #[requires(true)]
    #[ensures(true)]
    fn cukta_page_of_the_worker(base_path: &str, view: CuktaWebView) -> (CuktaPageData, PageMeta) {
        let request = serde_json::to_string(&WebComputeRequest::CuktaPage {
            base_path: base_path.to_owned(),
            state: CuktaWebState { view },
        })
        .expect("the request serializes");
        let response = run_web_compute_request_json(&request).expect("the worker answers");
        match serde_json::from_str(&response).expect("the response reads back") {
            WebComputeResponse::CuktaPage { page, meta } => (page, meta),
            other => panic!("expected a cukta page, got {other:?}"),
        }
    }

    #[requires(!reference.is_empty())]
    #[ensures(true)]
    fn cukta_section_view(reference: &str) -> CuktaWebView {
        CuktaWebView::Section {
            reference: reference.to_owned(),
        }
    }

    /// The reply for each page of the book holds what a reader with the whole
    /// book would look up: each example, and the href of each link to a place
    /// in the book. It holds nothing else.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn each_cukta_reply_holds_every_example_and_internal_href_of_its_page() {
        let site = embedded_cll_site().expect("embedded CLL site");
        let mut shown_examples = BTreeSet::new();
        let mut linked_targets = BTreeSet::new();
        let views = site
            .section_order
            .iter()
            .map(|section_id| cukta_section_view(section_id))
            .chain([CuktaWebView::Index]);
        for view in views {
            let direct = build_cukta_web_page("/jbotci", &CuktaWebState { view: view.clone() });
            let (page, _) = cukta_page_of_the_worker("/jbotci", view.clone());
            assert_eq!(page, direct, "{view:?}: the round trip changes the page");

            let content = serde_json::to_value(&page.page_kind).expect("the page serializes");
            let mut example_ids = BTreeSet::new();
            let mut link_targets = BTreeSet::new();
            collect_json_page_names(&content, &mut example_ids, &mut link_targets);
            let mut unread = example_ids.iter().cloned().collect::<Vec<_>>();
            while let Some(example_id) = unread.pop() {
                let example = &site.examples_by_id[&example_id];
                let blocks = serde_json::to_value(&example.blocks).expect("the blocks serialize");
                let mut nested = BTreeSet::new();
                collect_json_page_names(&blocks, &mut nested, &mut link_targets);
                unread.extend(
                    nested
                        .into_iter()
                        .filter(|id| example_ids.insert(id.clone())),
                );
            }
            let expected_examples = example_ids
                .iter()
                .map(|id| (id.clone(), site.examples_by_id[id].clone()))
                .collect::<BTreeMap<_, _>>();
            let expected_hrefs = link_targets
                .iter()
                .map(|target| {
                    let kind = jbotci_cll::CllLinkKind::Example;
                    (
                        target.clone(),
                        jbotci_cll::cll_link_href(site, kind, target),
                    )
                })
                .collect::<BTreeMap<_, _>>();
            assert_eq!(page.references.examples(), &expected_examples, "{view:?}");
            assert_eq!(
                page.references.internal_hrefs(),
                &expected_hrefs,
                "{view:?}"
            );
            shown_examples.extend(example_ids);
            linked_targets.extend(link_targets);
        }
        assert!(
            shown_examples.iter().eq(site.examples_by_id.keys()),
            "every example of the book is on a page"
        );
        assert!(!linked_targets.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cukta_reply_holds_the_example_and_the_alias_that_its_page_names() {
        let (page, _) =
            cukta_page_of_the_worker("/jbotci", cukta_section_view("section-mi-series"));
        assert_eq!(page.references.examples()["c7e2d1"].label, "Example 7.5");

        let (page, _) = cukta_page_of_the_worker("/jbotci", cukta_section_view("section-sets"));
        assert_eq!(
            page.references.internal_hrefs()["example-random-id-x6Ca"],
            "section/section-sets#c6e4d5"
        );
    }

    /// A title and an index term can hold a link, although the book has no such
    /// link now.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cukta_page_names_the_links_in_its_heading_and_its_index_terms() {
        let site = embedded_cll_site().expect("embedded CLL site");
        let link = |target: &str| jbotci_cll::CllInline::Link {
            target: target.to_owned(),
            inlines: vec![jbotci_cll::CllInline::Text(target.to_owned())],
            kind: jbotci_cll::CllLinkKind::Section,
        };
        let path = |target: &str| {
            new!(CllIndexPath {
                terms: vec![new!(struct jbotci_cll::CllIndexTerm {
                    inlines: vec![link(target)],
                    language: None,
                    sort_text: target.to_owned(),
                })],
            })
        };
        let heading = CuktaPageKind::Section {
            section_heading: new!(CuktaSectionHeading {
                number: None,
                title_inlines: vec![link("section-sets")],
            }),
            section_parse_href: None,
            chapter_title: None,
            previous_section: None,
            next_section: None,
            chapter_prelude_blocks: Vec::new(),
            blocks: Vec::new(),
        };
        let index = CuktaPageKind::Index {
            entries: vec![new!(CuktaIndexEntry {
                anchor_id: None,
                path: path("section-bridi"),
                target: new!(CuktaIndexTarget::See {
                    path: path("section-mi-series"),
                    href: None,
                }),
            })],
        };
        for (page_kind, targets) in [
            (heading, vec!["section-sets"]),
            (index, vec!["section-bridi", "section-mi-series"]),
        ] {
            let page = CuktaPageData::from_site(site, Vec::new(), None, page_kind)
                .expect("the book has each target");
            let expected = targets
                .into_iter()
                .map(|target| (target.to_owned(), format!("section/{target}")))
                .collect::<BTreeMap<_, _>>();
            assert_eq!(page.references.internal_hrefs(), &expected);
        }
    }

    /// Search results and messages show no text of the book, so they take
    /// nothing from it. A page without the field has none either.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cukta_page_without_book_text_has_no_references() {
        let search = CuktaWebState {
            view: CuktaWebView::Search(CuktaWebSearchState {
                mode: CuktaWebMode::Word,
                query: "lojban".to_owned(),
                ..CuktaWebSearchState::default()
            }),
        };
        let hit = CuktaSemanticSearchHit {
            chunk_index: 0,
            score: 0.75,
        };
        let pages = [
            build_cukta_web_page("", &search),
            build_cukta_semantic_web_page_with_loading("", &search, &[hit], None, false),
            CuktaPageData::message(Vec::new(), "Loading CLL page.".to_owned()),
        ];
        for page in &pages {
            assert!(page.references.is_empty());
            let mut json = serde_json::to_value(page).expect("the page serializes");
            let fields = json.as_object_mut().expect("a page is an object");
            fields
                .remove("references")
                .expect("the reply has the field");
            assert_eq!(
                &serde_json::from_value::<CuktaPageData>(json).expect("the field has a default"),
                page
            );
        }

        // A search page with an example is not a valid reply.
        let (section, _) = cukta_page_of_the_worker("", cukta_section_view("section-mi-series"));
        let mut json = serde_json::to_value(&pages[0]).expect("the page serializes");
        json["references"] = serde_json::to_value(&section.references).expect("they serialize");
        assert!(serde_json::from_value::<CuktaPageData>(json).is_err());
    }

    /// The metadata before the worker answers names the same URL as the finished
    /// metadata. For the index and a search it is already finished. A reference
    /// that the book does not have returns a missing-section page with no
    /// selected section, and its finished metadata says that the section is
    /// missing.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn provisional_cukta_metadata_waits_only_for_the_section() {
        let provisional = |view: &CuktaWebView| {
            build_provisional_page_meta(
                "/jbotci",
                &WebRoute::Cukta(CuktaWebState { view: view.clone() }),
            )
        };
        let search = CuktaWebView::Search(CuktaWebSearchState {
            query: " klama ".to_owned(),
            ..CuktaWebSearchState::default()
        });
        for view in [CuktaWebView::Index, search] {
            let (_, finished) = cukta_page_of_the_worker("/jbotci", view.clone());
            assert_eq!(provisional(&view), finished);
        }

        let view = cukta_section_view(" section-what-is-lojban ");
        let (_, finished) = cukta_page_of_the_worker("/jbotci", view.clone());
        assert!(
            finished
                .title
                .starts_with("The Contemporary Lojban Language - Chapter 1."),
            "{}",
            finished.title
        );
        assert_eq!(
            provisional(&view),
            new!(PageMeta {
                title: "jbotci CLL".to_owned(),
                description: "The requested section of The Contemporary Lojban Language."
                    .to_owned(),
                canonical_url: finished.canonical_url.clone(),
                image: None,
            })
        );

        for reference in ["99.99", "no-such-section"] {
            let missing = cukta_section_view(reference);
            let (page, finished) = cukta_page_of_the_worker("/jbotci", missing.clone());
            assert_eq!(page.page_kind, CuktaPageKind::MissingSection);
            assert_eq!(page.current_section_id, None);
            assert!(page.references.is_empty());
            assert!(!page.toc.is_empty());
            assert!(!toc_has_current(&page.toc));
            assert_eq!(
                finished,
                new!(PageMeta {
                    title: "jbotci CLL - missing section".to_owned(),
                    description: "The requested CLL section was not found.".to_owned(),
                    canonical_url: format!("/jbotci/cukta/section/{reference}"),
                    image: None,
                })
            );
            assert_eq!(provisional(&missing).canonical_url, finished.canonical_url);

            // A missing-section page cannot carry a current section ID or references.
            let mut with_id = serde_json::to_value(&page).expect("missing page serializes");
            with_id["current-section-id"] = serde_json::json!(DEFAULT_CUKTA_SECTION_ID);
            assert!(serde_json::from_value::<CuktaPageData>(with_id).is_err());

            let (section, _) =
                cukta_page_of_the_worker("/jbotci", cukta_section_view("section-mi-series"));
            let mut with_refs = serde_json::to_value(&page).expect("missing page serializes");
            with_refs["references"] =
                serde_json::to_value(&section.references).expect("references serialize");
            assert!(serde_json::from_value::<CuktaPageData>(with_refs).is_err());
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn toc_has_current(nodes: &[CuktaTocNode]) -> bool {
        nodes
            .iter()
            .any(|node| node.current || toc_has_current(&node.children))
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cukta_defaults_and_aliases_resolve_to_expected_sections() {
        let default_route = parse_cukta_web_route("/cukta", "");
        let blank = CuktaWebState {
            view: CuktaWebView::Section {
                reference: "   ".to_owned(),
            },
        };
        let one_one = CuktaWebState {
            view: CuktaWebView::Section {
                reference: "1.1".to_owned(),
            },
        };
        let c2 = CuktaWebState {
            view: CuktaWebView::Section {
                reference: "c2".to_owned(),
            },
        };

        for (label, state, expected_id) in [
            ("/cukta", default_route, "section-what-is-lojban"),
            ("blank", blank, "section-what-is-lojban"),
            ("1.1", one_one, "section-what-is-lojban"),
            ("c2", c2, "section-bridi"),
        ] {
            let page = build_cukta_web_page("/jbotci", &state);
            assert!(
                matches!(page.page_kind, CuktaPageKind::Section { .. }),
                "{label}: expected section page"
            );
            assert_eq!(
                page.current_section_id.as_deref(),
                Some(expected_id),
                "{label}"
            );
            let meta = build_cukta_page_meta("/jbotci", &state);
            assert_ne!(meta.title, "jbotci CLL - missing section", "{label}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cukta_builds_section_word_search_and_semantic_pages() {
        let section_page = build_cukta_web_page("", &CuktaWebState::default());
        assert!(section_page.current_section_id.is_some());
        assert!(matches!(
            section_page.page_kind,
            CuktaPageKind::Section { .. }
        ));

        let word_page = build_cukta_web_page(
            "",
            &CuktaWebState {
                view: CuktaWebView::Search(CuktaWebSearchState {
                    mode: CuktaWebMode::Word,
                    query: "lojban".to_owned(),
                    count: 3,
                    targets: default_cukta_target_values(),
                }),
            },
        );
        let CuktaPageKind::Search {
            results,
            message,
            has_more,
            ..
        } = word_page.into_data().page_kind
        else {
            panic!("expected word search page");
        };
        assert!(message.is_none(), "{message:?}");
        assert!(has_more);
        assert_eq!(
            results.first().map(|card| card.label.as_str()),
            Some("4.3. brivla")
        );

        let cyrillic_word_page = build_cukta_web_page(
            "",
            &CuktaWebState {
                view: CuktaWebView::Search(CuktaWebSearchState {
                    mode: CuktaWebMode::Word,
                    query: "ложбан".to_owned(),
                    count: 3,
                    targets: default_cukta_target_values(),
                }),
            },
        );
        let CuktaPageKind::Search {
            state,
            results,
            message,
            ..
        } = cyrillic_word_page.into_data().page_kind
        else {
            panic!("expected Cyrillic word search page");
        };
        assert_eq!(state.query, "lojban");
        assert!(message.is_none(), "{message:?}");
        assert_eq!(
            results.first().map(|card| card.label.as_str()),
            Some("4.3. brivla")
        );
        assert_eq!(
            cukta_web_url(
                "",
                &CuktaWebState {
                    view: CuktaWebView::Search(state)
                }
            ),
            "/cukta/search?mode=valsi&q=lojban&count=3"
        );

        let zbalermorna_word_page = build_cukta_web_page(
            "",
            &CuktaWebState {
                view: CuktaWebView::Search(CuktaWebSearchState {
                    mode: CuktaWebMode::Word,
                    query: "\u{ed84}\u{eda3}\u{ed96}\u{ed90}\u{eda0}\u{ed97}".to_owned(),
                    count: 3,
                    targets: default_cukta_target_values(),
                }),
            },
        );
        let CuktaPageKind::Search {
            state,
            results,
            message,
            ..
        } = zbalermorna_word_page.into_data().page_kind
        else {
            panic!("expected zbalermorna word search page");
        };
        assert_eq!(state.query, "lojban");
        assert!(message.is_none(), "{message:?}");
        assert_eq!(
            results.first().map(|card| card.label.as_str()),
            Some("4.3. brivla")
        );

        let meaning_state = CuktaWebState {
            view: CuktaWebView::Search(CuktaWebSearchState {
                mode: CuktaWebMode::Meaning,
                query: "lojban".to_owned(),
                count: 3,
                targets: default_cukta_target_values(),
            }),
        };
        let meaning_page = build_cukta_semantic_web_page_with_loading(
            "",
            &meaning_state,
            &[CuktaSemanticSearchHit {
                chunk_index: 0,
                score: 0.75,
            }],
            None,
            false,
        );
        let CuktaPageKind::Search {
            results,
            message,
            mode_options,
            ..
        } = meaning_page.into_data().page_kind
        else {
            panic!("expected meaning search page");
        };
        assert!(message.is_none(), "{message:?}");
        assert_eq!(
            results
                .first()
                .map(|result| result.similarity_label.as_deref()),
            Some(Some("75%"))
        );
        assert!(mode_options.iter().all(|option| !option.disabled));

        let loading_meaning_page =
            build_cukta_semantic_web_page_with_loading("", &meaning_state, &[], None, true);
        let CuktaPageKind::Search {
            results, message, ..
        } = loading_meaning_page.into_data().page_kind
        else {
            panic!("expected loading meaning search page");
        };
        assert!(results.is_empty());
        assert!(message.is_none(), "{message:?}");

        let empty_meaning_page =
            build_cukta_semantic_web_page_with_loading("", &meaning_state, &[], None, false);
        let CuktaPageKind::Search {
            results, message, ..
        } = empty_meaning_page.into_data().page_kind
        else {
            panic!("expected empty meaning search page");
        };
        assert!(results.is_empty());
        assert_eq!(message.as_deref(), Some("No matches found."));

        // The hits are chosen by chunk kind rather than by position, so the
        // case does not depend on how many paragraphs the book's first
        // sections happen to have: the best hit is a paragraph, which the
        // section-only filter drops, and two section hits remain for a
        // one-result page, so there is more to page through.
        let chunks = &jbotci_cll::embedded_cll_site()
            .expect("embedded CLL should load")
            .search_chunks;
        let mut section_indexes = chunks
            .iter()
            .enumerate()
            .filter(|(_, chunk)| chunk.kind == CllSearchChunkKind::Section)
            .map(|(index, _)| index);
        let first_section = section_indexes.next().expect("a section chunk");
        let second_section = section_indexes.next().expect("a second section chunk");
        let paragraph = chunks
            .iter()
            .position(|chunk| chunk.kind == CllSearchChunkKind::Paragraph)
            .expect("a paragraph chunk");
        let section_only_page = build_cukta_semantic_web_page_with_loading(
            "",
            &CuktaWebState {
                view: CuktaWebView::Search(CuktaWebSearchState {
                    mode: CuktaWebMode::Meaning,
                    query: "lojban".to_owned(),
                    count: 1,
                    targets: vec![CuktaSearchTarget::Section],
                }),
            },
            &[
                CuktaSemanticSearchHit {
                    chunk_index: paragraph,
                    score: 0.99,
                },
                CuktaSemanticSearchHit {
                    chunk_index: first_section,
                    score: 0.75,
                },
                CuktaSemanticSearchHit {
                    chunk_index: second_section,
                    score: 0.74,
                },
            ],
            None,
            false,
        );
        let CuktaPageKind::Search {
            results, has_more, ..
        } = section_only_page.into_data().page_kind
        else {
            panic!("expected section-only meaning search page");
        };
        assert!(has_more);
        assert_eq!(results.len(), 1);
        assert_eq!(results[0].kind, CllSearchChunkKind::Section);
        assert_eq!(results[0].rank, 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_grouped_word_types_follow_v0_filter_shape() {
        let options = vlacku_word_type_options(&[]);
        let values = options
            .iter()
            .map(|option| option.value.as_str())
            .collect::<Vec<_>>();

        assert_eq!(
            values,
            vec![
                "brivla", "gismu", "lujvo", "fu'ivla", "cmavo", "letteral", "cmevla", "phrase"
            ]
        );

        let brivla_children = toggle_vlacku_word_type_selection(&[], "brivla");
        assert_eq!(
            brivla_children,
            vec!["gismu".to_owned(), "lujvo".to_owned(), "fu'ivla".to_owned()]
        );
        assert!(!brivla_children.iter().any(|value| value == "phrase"));
        assert!(!brivla_children.iter().any(|value| value == "letteral"));
        assert!(!vlacku_brivla_filter_indeterminate(&brivla_children));

        let letteral_only = toggle_vlacku_word_type_selection(&[], "letteral");
        assert_eq!(letteral_only, vec!["letteral".to_owned()]);
        assert!(!vlacku_brivla_filter_indeterminate(&letteral_only));

        let gismu_only = toggle_vlacku_word_type_selection(&[], "gismu");
        assert_eq!(gismu_only, vec!["gismu".to_owned()]);
        assert!(vlacku_brivla_filter_indeterminate(&gismu_only));

        assert!(toggle_vlacku_word_type_selection(&brivla_children, "brivla").is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_word_search_returns_cards() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "klama".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("klama")
        );
        assert!(
            result
                .cards
                .first()
                .is_some_and(|card| matches!(card.votes, VlackuVoteDisplay::Known(_)))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_invalid_word_search_returns_card_with_morphology_warning() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: new!(VlackuVoteFilter::Any),
            mode: VlackuWebMode::Word,
            query: "fa'onai".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        let card = result
            .cards
            .iter()
            .find(|card| card.word == "fa'onai")
            .unwrap_or_else(|| {
                panic!(
                    "web card for fa'onai: state {:?}, errors {:?}, cards {:?}",
                    result.state, result.errors, result.cards
                )
            });
        assert!(card.invalid_lojban_word);
        assert!(card.decomposition.is_empty());
        assert_eq!(result.errors, ["Invalid Lojban word: fa'onai"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rafsi_web_adapter_preserves_original_spelling() {
        let dictionary = dictionary_with_forms(leak(vec![
            Rafsi {
                form: ",",
                standing: RafsiClaimKind::Experimental,
            },
            Rafsi {
                form: "\u{ed89}",
                standing: RafsiClaimKind::Experimental,
            },
        ]));
        for query in [",", "\u{ed89}"] {
            assert_eq!(normalize_vlacku_search_query(query), query);
            let result = build_vlacku_web_result_with_dictionary(
                &VlackuWebState {
                    min_votes: Default::default(),
                    mode: VlackuWebMode::Rafsi,
                    query: query.to_owned(),
                    count: 20,
                    word_types: Vec::new(),
                },
                dictionary,
            );
            assert_eq!(result.cards.len(), 1, "{query:?}");
            assert_eq!(result.cards[0].word, "klama");
            assert_eq!(
                result.errors,
                [format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}{query}")]
            );
        }
        let missing = build_vlacku_web_result_with_dictionary(
            &VlackuWebState {
                min_votes: Default::default(),
                mode: VlackuWebMode::Rafsi,
                query: "!".to_owned(),
                count: 20,
                word_types: Vec::new(),
            },
            dictionary,
        );
        assert!(missing.cards.is_empty());
        assert!(missing.message.is_none());
        assert_eq!(
            missing.errors,
            [format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}!")]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rafsi_state_normalization_trims_once_for_every_consumer() {
        for mode in [
            VlackuWebMode::Word,
            VlackuWebMode::Rafsi,
            VlackuWebMode::Sound,
            VlackuWebMode::Meaning,
        ] {
            let state = VlackuWebState {
                mode,
                query: " kla ".to_owned(),
                ..VlackuWebState::default()
            };
            assert_eq!(normalize_vlacku_state(&state).query, "kla");
        }

        let blank = VlackuWebState {
            mode: VlackuWebMode::Rafsi,
            query: "   ".to_owned(),
            ..VlackuWebState::default()
        };
        let normalized_blank = normalize_vlacku_state(&blank);
        assert_eq!(normalized_blank.query, "");
        assert_eq!(vlacku_web_url("", &normalized_blank), "/vlacku?mode=rafsi");
        let blank_result = build_vlacku_web_result(&blank);
        assert!(blank_result.dictionary_info.is_some());
        let blank_meta = blocking::build_computed_page_meta("", &WebRoute::Vlacku(blank));
        assert_eq!(blank_meta.title, "jbotci vlacku");
        assert_eq!(blank_meta.canonical_url, "/vlacku?mode=rafsi");

        let kla = VlackuWebState {
            mode: VlackuWebMode::Rafsi,
            query: " kla ".to_owned(),
            ..VlackuWebState::default()
        };
        let kla_result = build_vlacku_web_result(&kla);
        assert_eq!(kla_result.state.query, "kla");
        assert_eq!(
            vlacku_web_url("", &kla_result.state),
            "/vlacku?mode=rafsi&q=kla"
        );
        let kla_meta = blocking::build_computed_page_meta("", &WebRoute::Vlacku(kla));
        assert_eq!(kla_meta.canonical_url, "/vlacku?mode=rafsi&q=kla");

        let comma = VlackuWebState {
            mode: VlackuWebMode::Rafsi,
            query: " , ".to_owned(),
            ..VlackuWebState::default()
        };
        let dictionary = dictionary_with_forms(leak(vec![Rafsi {
            form: ",",
            standing: RafsiClaimKind::Experimental,
        }]));
        let comma_result = build_vlacku_web_result_with_dictionary(&comma, dictionary);
        assert_eq!(comma_result.state.query, ",");
        assert_eq!(comma_result.cards.len(), 1);
        assert_eq!(comma_result.cards[0].word, "klama");
        let comma_meta = build_vlacku_page_meta_from_result("", &comma_result);
        assert_eq!(comma_meta.description, "test definition");
        assert_eq!(comma_meta.canonical_url, "/vlacku?mode=rafsi&q=%2C");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_filtered_fallback_keeps_typed_missing_behavior() {
        let low_votes = build_vlacku_web_result(&VlackuWebState {
            query: "fa'onai".to_owned(),
            ..VlackuWebState::default()
        });
        assert!(low_votes.cards.is_empty());
        assert!(low_votes.hidden_by_vote_filter);
        assert!(low_votes.message.is_none());
        assert_eq!(low_votes.errors, ["Invalid Lojban word: fa'onai"]);

        let wrong_type = build_vlacku_web_result(&VlackuWebState {
            min_votes: new!(VlackuVoteFilter::Any),
            mode: VlackuWebMode::Word,
            query: "fa'onai".to_owned(),
            count: 20,
            word_types: vec!["gismu".to_owned()],
        });
        assert!(wrong_type.cards.is_empty());
        assert!(!wrong_type.hidden_by_vote_filter);
        assert_eq!(wrong_type.message.as_deref(), Some("No matches found."));
        assert_eq!(wrong_type.errors, ["Invalid Lojban word: fa'onai"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn dictionary_tooltip_keeps_the_missing_morphology_flag() {
        for word in ["fa'onai", "ciztolnei"] {
            let card = dictionary_tooltip_for_word("", word).expect("fallback tooltip");
            assert!(card.known, "{word}");
            assert!(card.invalid_lojban_word, "{word}");
            assert!(card.ipa.is_none(), "{word}");
            assert!(card.decomposition.is_empty(), "{word}");
            assert!(card.components.is_empty(), "{word}");
            assert!(!card.can_add_to_jvozba, "{word}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_key_cards_keep_entry_specific_morphology() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: new!(VlackuVoteFilter::Any),
            mode: VlackuWebMode::Word,
            query: "prulamdeÍ".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });
        let card = result
            .cards
            .iter()
            .find(|card| card.word == "prulamdei")
            .expect("valid prulamdei card");
        assert!(!card.invalid_lojban_word);
        assert!(!card.decomposition.is_empty());
        assert!(card.can_add_to_jvozba);
        let tooltip = dictionary_tooltip_for_word("", "prulamdeÍ").expect("valid tooltip");
        assert!(!tooltip.invalid_lojban_word);
        assert!(!tooltip.decomposition.is_empty());
        assert!(tooltip.can_add_to_jvozba);

        let klama = build_vlacku_web_result(&VlackuWebState {
            min_votes: new!(VlackuVoteFilter::Any),
            mode: VlackuWebMode::Word,
            query: "klamÁ".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });
        let klama_card = klama
            .cards
            .iter()
            .find(|card| card.word == "klama")
            .expect("valid klama card");
        assert!(!klama_card.invalid_lojban_word);
        assert!(klama_card.can_add_to_jvozba);
        let klama_tooltip = dictionary_tooltip_for_word("", "klamÁ").expect("klama tooltip");
        assert!(!klama_tooltip.invalid_lojban_word);
        assert!(klama_tooltip.can_add_to_jvozba);

        for (query, invalid_word) in [("xa", "xa!"), ("ma;u", "ma;u")] {
            let result = build_vlacku_web_result(&VlackuWebState {
                min_votes: new!(VlackuVoteFilter::Any),
                mode: VlackuWebMode::Word,
                query: query.to_owned(),
                count: 20,
                word_types: Vec::new(),
            });
            let invalid = result
                .cards
                .iter()
                .find(|card| card.word == invalid_word)
                .unwrap_or_else(|| panic!("{query}: {:?}", result.cards));
            assert!(invalid.invalid_lojban_word, "{query}");
            assert!(invalid.ipa.is_none(), "{query}");
            assert!(!invalid.can_add_to_jvozba, "{query}");
        }
        let invalid_text =
            dictionary_tooltip_for_word("", "zo si si zei fa'o").expect("invalid text tooltip");
        assert!(invalid_text.invalid_lojban_word);
        assert!(invalid_text.ipa.is_none());
        assert!(invalid_text.components.is_empty());
        assert!(!invalid_text.can_add_to_jvozba);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_word_search_source_backs_fuhivla_lujvo_component() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "jenjigu'ydi'e".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("jenjigu'ydi'e")
        );
        assert!(result.cards.iter().any(|card| card.word == "jenjigu"));
        assert!(result.cards.iter().any(|card| card.word == "dirce"));

        let headword = result.cards.first().expect("headword card");
        let jenjigu_piece = headword
            .decomposition
            .iter()
            .find(|piece| piece.surface == "jenjigu")
            .expect("jenjigu component");
        assert_eq!(
            jenjigu_piece
                .sources
                .first()
                .map(|source| source.word.as_str()),
            Some("jenjigu")
        );
        assert!(!jenjigu_piece.sources[0].href.is_empty());
        assert!(jenjigu_piece.sources[0].is_surface);

        let dirce_piece = headword
            .decomposition
            .iter()
            .find(|piece| piece.sources.first().map(|source| source.word.as_str()) == Some("dirce"))
            .expect("dirce component");
        assert!(!dirce_piece.sources[0].is_surface);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_word_search_allows_fuhivla_self_core_for_jvozba() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "jenjigu".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert!(
            result
                .cards
                .first()
                .is_some_and(|card| card.word == "jenjigu" && card.can_add_to_jvozba)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_word_search_accepts_cyrillic_exact_query() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "клама".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.state.query, "клама");
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("klama")
        );
        let url = vlacku_web_url("", &result.state);
        assert!(!url.contains('?'), "default word links stay short");
        assert_eq!(parse_vlacku_web_route(&url, "").query, "клама");

        let glide_result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "шой".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(glide_result.errors.is_empty(), "{:?}", glide_result.errors);
        assert_eq!(glide_result.state.query, "шой");
        assert_eq!(
            glide_result.cards.first().map(|card| card.word.as_str()),
            Some("coi")
        );
        let url = vlacku_web_url("", &glide_result.state);
        assert!(!url.contains('?'), "default word links stay short");
        assert_eq!(parse_vlacku_web_route(&url, "").query, "шой");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_word_search_accepts_zbalermorna_exact_query() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(
            result.state.query,
            "\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}"
        );
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("klama")
        );
        let url = vlacku_web_url("", &result.state);
        assert!(!url.contains('?'), "default word links stay short");
        assert_eq!(
            parse_vlacku_web_route(&url, "").query,
            "\u{ed82}\u{ed84}\u{eda0}\u{ed87}\u{eda0}"
        );

        let glide_result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "\u{ed86}\u{eda8}".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(glide_result.errors.is_empty(), "{:?}", glide_result.errors);
        assert_eq!(glide_result.state.query, "\u{ed86}\u{eda8}");
        assert_eq!(
            glide_result.cards.first().map(|card| card.word.as_str()),
            Some("coi")
        );
        let url = vlacku_web_url("", &glide_result.state);
        assert!(!url.contains('?'), "default word links stay short");
        assert_eq!(parse_vlacku_web_route(&url, "").query, "\u{ed86}\u{eda8}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_rafsi_search_accepts_cyrillic_exact_query() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Rafsi,
            query: "кла".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.state.query, "кла");
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("klama")
        );
        assert_eq!(
            vlacku_web_url("", &result.state),
            "/vlacku?mode=rafsi&q=%D0%BA%D0%BB%D0%B0"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_rafsi_search_accepts_zbalermorna_exact_query() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Rafsi,
            query: "\u{ed82}\u{ed84}\u{eda0}".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.state.query, "\u{ed82}\u{ed84}\u{eda0}");
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("klama")
        );
        assert_eq!(
            vlacku_web_url("", &result.state),
            "/vlacku?mode=rafsi&q=%EE%B6%82%EE%B6%84%EE%B6%A0"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_word_pattern_search_preserves_query_syntax() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: " klam@ ".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.state.query, "klam@");
        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("klama")
        );
        assert_eq!(vlacku_web_url("", &result.state), "/vlacku/klam%40");

        let regex = parse_vlacku_web_route("/vlacku", "?mode=valsi&q=%2FKLAMA%2F");
        assert_eq!(regex.mode, VlackuWebMode::Word);
        assert_eq!(regex.query, "/KLAMA/");
        assert_eq!(vlacku_web_url("", &regex), "/vlacku/%2FKLAMA%2F");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_rafsi_pattern_search_preserves_query_syntax() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Rafsi,
            query: " kl@ ".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.state.query, "kl@");
        assert!(result.cards.iter().any(|card| card.word == "klama"));
        assert_eq!(
            vlacku_web_url("", &result.state),
            "/vlacku?mode=rafsi&q=kl%40"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_word_search_segments_multiword_query_like_v0() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "mi klama".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(
            result
                .cards
                .iter()
                .map(|card| card.word.as_str())
                .collect::<Vec<_>>(),
            vec!["mi", "klama"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_word_search_shows_the_exact_phrase_before_each_word() {
        // Owner ruling for #1130 (2026-11-27): a query with a space shows the
        // exact phrase match first, then the result for each word on its own,
        // as the CLI does.
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "ca ma".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(
            result
                .cards
                .iter()
                .map(|card| card.word.as_str())
                .collect::<Vec<_>>(),
            vec!["ca ma", "ca", "ma"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_word_search_filters_segmented_components_after_lookup() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "mi klama".to_owned(),
            count: 20,
            word_types: vec!["gismu".to_owned()],
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(
            result
                .cards
                .iter()
                .map(|card| card.word.as_str())
                .collect::<Vec<_>>(),
            vec!["klama"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_word_search_does_not_return_partial_segmented_results() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "mi brodau".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.cards.is_empty(), "{:?}", result.cards);
        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert_eq!(result.message.as_deref(), Some("No matches found."));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_punctuation_only_word_search_reports_invalid_query() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "!!!".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.cards.is_empty(), "{:?}", result.cards);
        let expected = format!("{INVALID_LOJBAN_WORD_MESSAGE_PREFIX}!!!");
        assert_eq!(
            result.errors.first().map(String::as_str),
            Some(expected.as_str())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_segmented_word_lookup_does_not_apply_to_rafsi_mode() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Rafsi,
            query: "kla bau".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        assert!(result.cards.is_empty(), "{:?}", result.cards);
        assert_eq!(result.message.as_deref(), Some("No matches found."));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_blank_query_returns_dictionary_info_and_semantic_results_render() {
        let blank = build_vlacku_web_result(&VlackuWebState::default());
        let info = blank
            .dictionary_info
            .as_ref()
            .expect("blank vlacku result should include dictionary metadata");
        assert_eq!(info.lensisku_created_date, "2026-12-26");
        assert_eq!(info.lensisku_created_at, "2026-12-26T16:08:25Z");
        assert_eq!(info.total_count, 31_943);
        assert!(!info.count_tree.is_empty());

        let dictionary = jbotci_dictionary_data::english();
        let klama_index = dictionary
            .entries()
            .iter()
            .position(|entry| entry.word == "klama")
            .expect("klama exists");
        let meaning = build_vlacku_semantic_web_result_with_loading(
            &VlackuWebState {
                min_votes: Default::default(),
                mode: VlackuWebMode::Meaning,
                query: "go somewhere".to_owned(),
                count: 20,
                word_types: Vec::new(),
            },
            &[VlackuSemanticSearchHit {
                entry_index: klama_index,
                score: 0.91,
            }],
            None,
            false,
        );
        assert_eq!(
            meaning.cards.first().map(|card| card.word.as_str()),
            Some("klama")
        );
        assert_eq!(
            meaning.cards.first().and_then(|card| card.similarity),
            Some(0.91)
        );

        let missing = build_vlacku_semantic_web_result_with_loading(
            &VlackuWebState {
                min_votes: Default::default(),
                mode: VlackuWebMode::Meaning,
                query: "klama".to_owned(),
                count: 20,
                word_types: Vec::new(),
            },
            &[],
            Some("Open Settings".to_owned()),
            false,
        );
        assert_eq!(missing.message.as_deref(), Some("Open Settings"));

        let loading = build_vlacku_semantic_web_result_with_loading(
            &VlackuWebState {
                min_votes: Default::default(),
                mode: VlackuWebMode::Meaning,
                query: "nonsense".to_owned(),
                count: 20,
                word_types: Vec::new(),
            },
            &[],
            None,
            true,
        );
        assert!(loading.cards.is_empty());
        assert!(loading.errors.is_empty(), "{:?}", loading.errors);
        assert!(loading.message.is_none(), "{:?}", loading.message);

        let empty = build_vlacku_semantic_web_result_with_loading(
            &VlackuWebState {
                min_votes: Default::default(),
                mode: VlackuWebMode::Meaning,
                query: "nonsense".to_owned(),
                count: 20,
                word_types: Vec::new(),
            },
            &[],
            None,
            false,
        );
        assert!(empty.cards.is_empty());
        assert_eq!(empty.message.as_deref(), Some("No matches found."));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_dictionary_info_reports_ordered_lensisku_count_tree() {
        let info = build_vlacku_dictionary_info();

        assert_eq!(
            dictionary_count_node_labels(&info.count_tree),
            vec![
                "cmavo",
                "brivla",
                "cmevla",
                "letterals",
                "cmavo compounds",
                "phrases",
                // Lensisku's untyped catch-all; one entry as of the
                // 2026-09-01 snapshot (issue #881).
                "untyped",
            ]
        );

        let cmavo = dictionary_count_node(&info.count_tree, "cmavo");
        assert_eq!(cmavo.count, 1_725);
        assert_eq!(
            dictionary_count_node_labels(&cmavo.children),
            vec!["regular", "experimental", "obsolete"]
        );
        let regular_cmavo = dictionary_count_node(&cmavo.children, "regular");
        assert_eq!(regular_cmavo.count, 599);
        assert_eq!(
            dictionary_count_node(&regular_cmavo.children, "rafsi").count,
            115
        );
        assert_eq!(
            dictionary_count_node(&cmavo.children, "experimental").count,
            1_123
        );
        assert_eq!(dictionary_count_node(&cmavo.children, "obsolete").count, 3);
        assert_eq!(
            dictionary_count_node(&info.count_tree, "cmavo compounds").count,
            747
        );

        let brivla = dictionary_count_node(&info.count_tree, "brivla");
        assert_eq!(brivla.count, 28_720);
        assert_eq!(
            dictionary_count_node_labels(&brivla.children),
            vec!["gismu", "lujvo", "fu'ivla"]
        );
        let gismu = dictionary_count_node(&brivla.children, "gismu");
        assert_eq!(gismu.count, 2_143);
        assert_eq!(
            dictionary_count_node(&gismu.children, "experimental").count,
            805
        );
        // Counts include selected structured claims and the 30 retained
        // extracted forms. The 2026-12-24 refresh adds three unique gismu
        // rafsi forms: `boc`, `jvu`, and `kog`.
        assert_eq!(dictionary_count_node(&gismu.children, "rafsi").count, 1_545);
        assert_eq!(
            dictionary_count_node(
                &dictionary_count_node(&gismu.children, "experimental").children,
                "rafsi",
            )
            .count,
            114
        );

        let lujvo = dictionary_count_node(&brivla.children, "lujvo");
        assert_eq!(lujvo.count, 13_395);
        assert_eq!(
            dictionary_count_node_labels(&lujvo.children),
            vec!["zei-lujvo", "obsolete zei-lujvo"]
        );
        assert_eq!(
            dictionary_count_node(&lujvo.children, "zei-lujvo").count,
            164
        );
        assert_eq!(
            dictionary_count_node(&lujvo.children, "obsolete zei-lujvo").count,
            4
        );

        let fuivla = dictionary_count_node(&brivla.children, "fu'ivla");
        assert_eq!(fuivla.count, 13_182);
        assert_eq!(
            dictionary_count_node(&fuivla.children, "obsolete").count,
            373
        );

        let cmevla = dictionary_count_node(&info.count_tree, "cmevla");
        assert_eq!(cmevla.count, 630);
        assert_eq!(
            dictionary_count_node(&cmevla.children, "obsolete").count,
            33
        );
        assert_eq!(
            dictionary_count_node(&info.count_tree, "letterals").count,
            61
        );
        assert_eq!(dictionary_count_node(&info.count_tree, "phrases").count, 59);
        assert_eq!(dictionary_count_node(&info.count_tree, "untyped").count, 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_semantic_nonsense_result_set_renders() {
        let dictionary = jbotci_dictionary_data::english();
        let hit_words = [
            ("nonselsmu", 0.67),
            ("smucau", 0.58),
            ("nonselra'u", 0.54),
            ("nonselkosmu", 0.54),
            ("ko'o'o'o'o", 0.54),
            ("snafu", 0.53),
            ("postmo", 0.52),
            ("roflma'o", 0.52),
            ("narplixau", 0.51),
            ("nunbebna", 0.49),
            ("kosmycau", 0.49),
            ("selterselxeliumadbro", 0.48),
            ("terckasu", 0.48),
            ("bebna", 0.47),
            ("zo si si zei fa'o", 0.47),
            ("selbebna", 0.47),
            ("gleua", 0.46),
            ("nalzungi", 0.46),
            ("nalra'a", 0.46),
            ("tolmencre", 0.46),
        ];
        let hits = hit_words
            .iter()
            .map(|(word, score)| VlackuSemanticSearchHit {
                entry_index: dictionary
                    .entries()
                    .iter()
                    .position(|entry| entry.word == *word)
                    .unwrap_or_else(|| panic!("missing dictionary entry {word}")),
                score: *score,
            })
            .collect::<Vec<_>>();

        let result = build_vlacku_semantic_web_result_with_loading(
            &VlackuWebState {
                min_votes: Default::default(),
                mode: VlackuWebMode::Meaning,
                query: "nonsense".to_owned(),
                count: 20,
                word_types: Vec::new(),
            },
            &hits,
            None,
            false,
        );
        let result_json = serde_json::to_string(&result).expect("semantic result serializes");

        assert_eq!(
            result.cards.first().map(|card| card.word.as_str()),
            Some("nonselsmu")
        );
        assert!(result.cards.iter().any(|card| card.word == "ko'o'o'o'o"));
        assert!(
            result
                .cards
                .iter()
                .any(|card| card.word == "zo si si zei fa'o")
        );
        assert!(result.message.is_none(), "{:?}", result.message);
        assert!(result_json.contains("nonselsmu"));
        serde_json::from_str::<VlackuWebResult>(&result_json)
            .expect("semantic result deserializes");
        dictionary_tooltip_for_word("", "zo si si zei fa'o")
            .expect("multi-word dictionary entry tooltip renders");
        for word in ["si", "fa'o"] {
            let tooltip = dictionary_tooltip_for_word("", word).expect("cmavo tooltip renders");
            assert!(tooltip.ipa.is_none(), "{word} should not render blank IPA");
        }

        let response_json = run_web_compute_request_json(
            &serde_json::to_string(&WebComputeRequest::VlackuSemanticPage {
                base_path: "/jbotci".to_owned(),
                state: VlackuWebState {
                    min_votes: Default::default(),
                    mode: VlackuWebMode::Meaning,
                    query: "nonsense".to_owned(),
                    count: 20,
                    word_types: Vec::new(),
                },
                hits,
                message: None,
                loading: false,
            })
            .expect("compute request serializes"),
        )
        .expect("compute request succeeds");
        let response = serde_json::from_str::<WebComputeResponse>(&response_json)
            .expect("response deserializes");
        let WebComputeResponse::VlackuPage { result, .. } = response else {
            panic!("expected vlacku page response");
        };
        assert!(
            result
                .cards
                .iter()
                .any(|card| card.word == "zo si si zei fa'o")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_exact_missing_card_keeps_lujvo_decomposition() {
        let result = build_vlacku_web_result(&VlackuWebState {
            min_votes: Default::default(),
            mode: VlackuWebMode::Word,
            query: "brodau".to_owned(),
            count: 20,
            word_types: Vec::new(),
        });

        assert!(result.errors.is_empty(), "{:?}", result.errors);
        let card = result
            .cards
            .first()
            .expect("expected missing-word headword card");
        assert_eq!(card.word, "brodau");
        assert_eq!(card.word_type_key.as_deref(), Some("lujvo"));
        assert!(card.definition.is_empty());
        assert!(card.glosses.is_empty());
        assert!(!card.decomposition.is_empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_rich_text_parses_math_and_dictionary_links() {
        let spans = parse_vlacku_inline_text(
            jbotci_dictionary_data::english(),
            "$x_1$ refers to {valsi}; unmatched $ stays and {two words} stays.",
        );

        let first = spans.first().expect("expected leading math span");
        let data!(VlackuInline::Math(math)) = first.as_data() else {
            panic!("expected leading math span, got {first:?}");
        };
        assert_eq!(math.source, "x_1");
        assert!(math.markup.starts_with("<math"));
        assert!(math.markup.contains("<msub>"));
        assert!(math.markup.contains("<mi>x</mi>"));
        assert!(math.markup.contains("<mn>1</mn>"));
        assert!(spans.iter().any(|span| matches!(
            span.as_data(),
            data!(VlackuInline::WordRef { label, can_add_to_jvozba, .. })
                if label == "valsi" && *can_add_to_jvozba
        )));
        assert!(spans.iter().any(|span| matches!(
            span.as_data(),
            data!(VlackuInline::Text(text)) if text.contains("$ stays")
        )));
        assert!(spans.iter().any(|span| matches!(
            span.as_data(),
            data!(VlackuInline::Text(text)) if text.contains("{two words}")
        )));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_headword_links_do_not_offer_jvozba() {
        let spans = parse_vlacku_inline_text(
            jbotci_dictionary_data::english(),
            "{lengua} {djanua} {klama}",
        );
        for span in &spans {
            let data!(VlackuInline::WordRef {
                label,
                can_add_to_jvozba,
                ..
            }) = span.as_data()
            else {
                continue;
            };
            let expected = label == "klama";
            assert_eq!(*can_add_to_jvozba, expected, "{label}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_rich_text_renders_broader_latex_math() {
        for (source, snippets) in [
            ("A^T", &["<msup>", "<mi>A</mi>", "<mi>T</mi>"][..]),
            ("10^{-2}", &["<msup>", "<mn>10</mn>", "<mn>2</mn>"]),
            ("N_{A}", &["<msub>", "<mi>N</mi>", "<mi>A</mi>"]),
            (
                r"\frac1{\sqrt{1-|X|^2}}",
                &["<mfrac>", "<msqrt>", "<mi>X</mi>"],
            ),
            (
                r"\sum_{i = 0}^{\infty}{x_i}",
                &["∑", "∞", "<msub><mi>x</mi><mi>i</mi></msub>"],
            ),
            (
                r"\alpha \approx 7.2973525698(\dots)*10^{(-3)}",
                &["α", "≈", "<mn>7.2973525698</mn>"],
            ),
            (
                r"A \subseteq O, A^{c} = O \setminus A",
                &["⊆", "∖", "<msup><mi>A</mi><mi>c</mi></msup>"],
            ),
            (
                r"a_1 \circ a_2 \circ \dots \circ a_n",
                &["∘", "<msub><mi>a</mi><mn>1</mn></msub>"],
            ),
        ] {
            assert_vlacku_math_markup_contains(source, snippets);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_rich_text_renders_parseable_currency_span_as_math() {
        let spans = parse_vlacku_inline_text(
            jbotci_dictionary_data::english(),
            "a single bill worth 20.00$ can be exchanged for four bills each of which are worth 5.00$;",
        );
        let matches = spans
            .iter()
            .filter_map(|span| match span.as_data() {
                data!(VlackuInline::Math(math)) => Some(math.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let [math] = matches.as_slice() else {
            panic!("expected exactly one math span, got {spans:?}");
        };

        assert_eq!(
            math.source,
            " can be exchanged for four bills each of which are worth 5.00"
        );
        assert!(math.markup.starts_with("<math"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_rich_text_keeps_unrenderable_math_literal() {
        let spans =
            parse_vlacku_inline_text(jbotci_dictionary_data::english(), "before $a & b$ after");

        assert!(spans.iter().any(|span| matches!(
            span.as_data(),
            data!(VlackuInline::Text(text)) if text.contains("$a & b$")
        )));
        assert!(
            !spans
                .iter()
                .any(|span| matches!(span.as_data(), data!(VlackuInline::Math(_))))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_rich_text_escapes_generated_mathml() {
        let script = single_vlacku_math_span(r"<script>alert(1)</script>");
        assert!(!script.markup.contains("<script>"));
        assert!(!script.markup.contains("</script>"));
        assert!(script.markup.contains("&lt;"));

        let image = single_vlacku_math_span(r"\text{<img src=x onerror=alert(1)>}");
        assert!(!image.markup.contains("<img"));
        assert!(image.markup.contains("&lt;img"));
    }

    #[requires(!source.contains('$'))]
    #[ensures(ret.source == source)]
    fn single_vlacku_math_span(source: &str) -> VlackuMath {
        let text = format!("before ${source}$ after");
        let spans = parse_vlacku_inline_text(jbotci_dictionary_data::english(), &text);
        let matches = spans
            .iter()
            .filter_map(|span| match span.as_data() {
                data!(VlackuInline::Math(math)) => Some(math.clone()),
                _ => None,
            })
            .collect::<Vec<_>>();
        let [math] = matches.as_slice() else {
            panic!("expected exactly one math span for {source:?}, got {spans:?}");
        };
        math.clone()
    }

    #[requires(!source.is_empty())]
    #[requires(snippets.iter().all(|snippet| !snippet.is_empty()))]
    #[ensures(true)]
    fn assert_vlacku_math_markup_contains(source: &str, snippets: &[&str]) {
        let math = single_vlacku_math_span(source);
        assert_eq!(math.source, source);
        assert!(math.markup.starts_with("<math"));
        assert!(
            math.markup.ends_with("</math>"),
            "expected MathML root for {source:?}, got {}",
            math.markup
        );
        for snippet in snippets {
            assert!(
                math.markup.contains(snippet),
                "expected MathML for {source:?} to contain {snippet:?}, got {}",
                math.markup
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_rich_text_marks_fuivla_links_by_jvozba_capability() {
        let spans = parse_vlacku_inline_text(jbotci_dictionary_data::english(), "{jenjigu}");

        let [span] = spans.as_slice() else {
            panic!("expected one word reference span, got {spans:?}");
        };
        assert!(matches!(
            span.as_data(),
            data!(VlackuInline::WordRef { label, can_add_to_jvozba, .. })
                if label == "jenjigu" && *can_add_to_jvozba
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_jvozba_builds_in_browser_model() {
        let output = build_vlacku_jvozba_output(
            VlackuJvozbaMode::Lujvo,
            &[
                VlackuJvozbaItem {
                    entry_index: None,
                    kind: VlackuJvozbaItemKind::Word,
                    value: "lojbo".to_owned(),
                    source: None,
                    indent_level: 0,
                },
                VlackuJvozbaItem {
                    entry_index: None,
                    kind: VlackuJvozbaItemKind::Word,
                    value: "bangu".to_owned(),
                    source: None,
                    indent_level: 0,
                },
            ],
        );

        assert!(matches!(
            output,
            VlackuJvozbaOutput::Success { ref word, .. } if word == "jbobau"
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_jvozba_builds_every_entry_of_a_shared_lookup_key() {
        // `onji` and `.onji` share one lookup key. Each entry builds in the
        // pane, with the same result as the word in the command line.
        let dictionary = jbotci_dictionary_data::english();
        let item = |entry_index, value: &str| VlackuJvozbaItem {
            entry_index,
            kind: VlackuJvozbaItemKind::Word,
            value: value.to_owned(),
            source: None,
            indent_level: 0,
        };
        let entries = dictionary
            .lookup_words(&jbotci_dictionary::LookupKey::from_stored("onji"))
            .collect::<Vec<_>>();
        assert_eq!(entries.len(), 2);
        let expected = build_best_jvozba_detailed(
            JvozbaMode::Lujvo,
            dictionary,
            &[
                JvozbaSourceInput::Word(".onji".to_owned()),
                JvozbaSourceInput::Word("klama".to_owned()),
            ],
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("the command line builds from .onji")
        .word
        .clone();
        for entry in entries {
            let index = dictionary.entry_index_for_entry(entry);
            assert!(index.is_some());
            let output = build_vlacku_jvozba_output(
                VlackuJvozbaMode::Lujvo,
                &[item(index, entry.word), item(None, "klama")],
            );
            assert!(
                matches!(output, VlackuJvozbaOutput::Success { ref word, .. } if *word == expected),
                "{}: {output:?}",
                entry.word
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_jvozba_pane_names_a_lujvo_part_with_no_source() {
        // The pane admits such a word (owner ruling for #1149), and its build
        // shows the error that names the rafsi, as the command line does.
        let dictionary = jbotci_dictionary_data::english();
        let item = |entry_index, value: &str| VlackuJvozbaItem {
            entry_index,
            kind: VlackuJvozbaItemKind::Word,
            value: value.to_owned(),
            source: None,
            indent_level: 0,
        };
        let golfyjvi = dictionary
            .lookup_word_index(&jbotci_dictionary::LookupKey::from_stored("golfyjvi"))
            .expect("golfyjvi entry");
        // Under #1161 `golfyjvi` builds in the pane as it does on the
        // command line: `golf` is a pinned long rafsi.
        let built = build_vlacku_jvozba_output(
            VlackuJvozbaMode::Lujvo,
            &[item(Some(golfyjvi), "golfyjvi"), item(None, "klama")],
        );
        assert!(
            matches!(&built, VlackuJvozbaOutput::Success { word, .. } if word == "golfyjvikla"),
            "{built:?}"
        );
        for (items, word, part) in [
            (
                vec![item(None, "bajra"), item(None, "lefkroli")],
                "lefkroli",
                "lef",
            ),
            (
                vec![item(None, "lefkroli"), item(None, "bajra")],
                "lefkroli",
                "lef",
            ),
        ] {
            let output = build_vlacku_jvozba_output(VlackuJvozbaMode::Lujvo, &items);
            let VlackuJvozbaOutput::Error { message } = &output else {
                panic!("{items:?}: {output:?}");
            };
            assert!(
                message.starts_with("The rafsi `")
                    && message.contains(&format!("` in `{word}` names no dictionary word.")),
                "{message}"
            );
            if !part.is_empty() {
                assert_eq!(
                    message,
                    &format!("The rafsi `{part}` in `{word}` names no dictionary word.")
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_jvozba_output_names_the_no_form_cause_in_json() {
        let item = |value: &str| VlackuJvozbaItem {
            entry_index: None,
            kind: VlackuJvozbaItemKind::Word,
            value: value.to_owned(),
            source: None,
            indent_level: 0,
        };
        for (mode, second) in [
            (VlackuJvozbaMode::Lujvo, "zei"),
            (VlackuJvozbaMode::Cmevla, "zei"),
            (VlackuJvozbaMode::Lujvo, "abu zei sance"),
            (VlackuJvozbaMode::Cmevla, "abu zei sance"),
        ] {
            let output = build_vlacku_jvozba_output(mode, &[item("klama"), item(second)]);
            let VlackuJvozbaOutput::Error { message } = &output else {
                panic!("{mode:?} {second}: {output:?}");
            };
            assert_eq!(
                message,
                &format!(
                    "The dictionary word `{second}` gives no form that can end a word, so jvozba cannot use it."
                )
            );
            let json = serde_json::to_value(&output).expect("jvozba output serializes");
            assert!(
                json.to_string()
                    .contains("gives no form that can end a word"),
                "{json}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_web_card_for_a_classless_card_has_no_word_type_in_json() {
        let output = run_vlacku_requests(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("blable fa'o")],
            &VlackuSearchOptions::default(),
        )
        .expect("the test token stays clear");
        let card = output
            .cards
            .first()
            .expect("a modifier-changed missing word yields a card");
        assert!(!card.known && card.word_type.is_none(), "{card:?}");
        let web_card = web_card_from_search_card(1, card.clone());
        assert_eq!(web_card.word_type, None);
        assert_eq!(web_card.word_type_key, None);
        let json = serde_json::to_value(&web_card).expect("web card serializes");
        assert!(json.get("word-type").is_none(), "{json}");
        assert!(json.get("word-type-key").is_none(), "{json}");
        // A coupled state with a class but no key cannot be built.
        let output = run_vlacku_requests(
            jbotci_dictionary_data::english(),
            &[VlackuRequest::valsi("blable")],
            &VlackuSearchOptions::default(),
        )
        .expect("the test token stays clear");
        let card = output
            .cards
            .first()
            .expect("a plain missing word yields a card");
        let web_card = web_card_from_search_card(1, card.clone());
        assert_eq!(web_card.word_type.as_deref(), Some("lujvo"));
        let data = web_card.into_data();
        assert!(
            VlackuWebCard::try_from_data(data!(VlackuWebCard {
                word_type_key: None,
                ..data
            }))
            .is_err()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_jvozba_pane_builds_the_issue_1161_rows_like_the_cli() {
        // The web pane and the CLI share `build_best_jvozba_detailed`, so
        // the #1161 rows give the same words in the pane.
        let item = |value: &str| VlackuJvozbaItem {
            entry_index: None,
            kind: VlackuJvozbaItemKind::Word,
            value: value.to_owned(),
            source: None,
            indent_level: 0,
        };
        for (values, expected) in [
            (vec!["bajra", "aktyiismu"], "bajy'aktyiismu"),
            (vec!["bajra", "klalefmo"], "bajyklalefmo"),
            (vec!["lojbangu", "klama"], "lojbangykla"),
            (vec!["klama", "lojbangu"], "klalojbangu"),
            (vec!["lefmo", "bajra"], "lefmybajra"),
        ] {
            let items = values.iter().map(|value| item(value)).collect::<Vec<_>>();
            let output = build_vlacku_jvozba_output(VlackuJvozbaMode::Lujvo, &items);
            assert!(
                matches!(&output, VlackuJvozbaOutput::Success { word, .. } if word == expected),
                "{values:?}: {output:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_jvozba_keeps_name_joint_links_and_b_heads() {
        for (kind, values, expected, parts) in [
            (
                VlackuJvozbaItemKind::FixedRafsi,
                ["spageti", "enr"],
                "spageti'y'enr",
                vec!["spageti", "'y'", "enr"],
            ),
            (
                VlackuJvozbaItemKind::Word,
                ["se", "klama'ybajra"],
                "selyklama'ybajr",
                vec!["sel", "y", "klama", "'y", "bajr"],
            ),
        ] {
            let items = values.map(|value| VlackuJvozbaItem {
                entry_index: None,
                kind,
                value: value.to_owned(),
                source: None,
                indent_level: 0,
            });
            let output = build_vlacku_jvozba_output(VlackuJvozbaMode::Cmevla, &items);
            let VlackuJvozbaOutput::Success { word, segments } = output else {
                panic!("{values:?}: {output:?}")
            };
            assert_eq!(word, expected);
            assert_eq!(
                segments
                    .iter()
                    .map(|part| part.text.as_str())
                    .collect::<Vec<_>>(),
                parts
            );
            assert_eq!(segments[1].kind, VlackuJvozbaSegmentKind::Hyphen);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_jvozba_builds_fuhivla_self_core_in_browser_model() {
        let output = build_vlacku_jvozba_output(
            VlackuJvozbaMode::Lujvo,
            &[
                VlackuJvozbaItem {
                    entry_index: None,
                    kind: VlackuJvozbaItemKind::Word,
                    value: "jenjigu".to_owned(),
                    source: None,
                    indent_level: 0,
                },
                VlackuJvozbaItem {
                    entry_index: None,
                    kind: VlackuJvozbaItemKind::Word,
                    value: "dirce".to_owned(),
                    source: None,
                    indent_level: 0,
                },
            ],
        );

        assert!(matches!(
            output,
            VlackuJvozbaOutput::Success { ref word, .. } if word == "jenjigu'ydi'e"
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn embedding_worker_corpus_json_uses_browser_worker_schema() {
        let json = embedding_worker_corpus_json().expect("embedding worker corpus JSON");
        let value = serde_json::from_str::<serde_json::Value>(&json)
            .expect("embedding worker corpus should be valid JSON");

        assert_eq!(
            value.get("modelKey").and_then(serde_json::Value::as_str),
            Some(jbotci_embedding_inputs::DEFAULT_MODEL_KEY)
        );
        assert!(value.get("model-key").is_none());
        assert!(value.get("model_key").is_none());
        assert!(
            value
                .get("dictionary")
                .and_then(serde_json::Value::as_array)
                .is_some_and(|items| !items.is_empty())
        );
        let dictionary = value
            .get("dictionary")
            .and_then(serde_json::Value::as_array)
            .expect("dictionary rows");
        let klama = dictionary
            .iter()
            .find(|item| {
                item.get("input")
                    .and_then(serde_json::Value::as_str)
                    .is_some_and(|input| input.contains("title: klama | text:"))
            })
            .expect("klama dictionary row");
        assert_eq!(
            klama.get("kind").and_then(serde_json::Value::as_str),
            Some("gismu")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_jvozba_segments_match_cli_coloring_rules() {
        let segments = vec![
            new!(JvozbaSegment {
                kind: JvozbaSegmentKind::Rafsi,
                text: "cme".to_owned(),
            }),
            new!(JvozbaSegment {
                kind: JvozbaSegmentKind::Rafsi,
                text: "vlas".to_owned(),
            }),
        ];

        let rendered = render_jvozba_segments(&segments);
        assert_eq!(
            rendered,
            vec![
                VlackuJvozbaSegment {
                    kind: VlackuJvozbaSegmentKind::Rafsi,
                    text: "cme".to_owned(),
                    tone: VlackuJvozbaSegmentTone::RafsiA,
                },
                VlackuJvozbaSegment {
                    kind: VlackuJvozbaSegmentKind::Rafsi,
                    text: "vlas".to_owned(),
                    tone: VlackuJvozbaSegmentTone::RafsiB,
                },
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_jvozba_segments_render_added_cmevla_suffix_as_hyphen() {
        let segments = vec![
            new!(JvozbaSegment {
                kind: JvozbaSegmentKind::Rafsi,
                text: "zba".to_owned(),
            }),
            new!(JvozbaSegment {
                kind: JvozbaSegmentKind::Hyphen,
                text: "s".to_owned(),
            }),
        ];

        let rendered = render_jvozba_segments(&segments);
        assert_eq!(
            rendered,
            vec![
                VlackuJvozbaSegment {
                    kind: VlackuJvozbaSegmentKind::Rafsi,
                    text: "zba".to_owned(),
                    tone: VlackuJvozbaSegmentTone::RafsiA,
                },
                VlackuJvozbaSegment {
                    kind: VlackuJvozbaSegmentKind::Hyphen,
                    text: "s".to_owned(),
                    tone: VlackuJvozbaSegmentTone::Hyphen,
                },
            ]
        );
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_vote_filter_url_values_are_bounded_and_canonical() {
        for (raw, expected, suffix) in [
            ("50", Some(20), "?q=klama&minVotes=20"),
            ("-50", Some(-10), "?q=klama&minVotes=-10"),
            ("any", None, "?q=klama&minVotes=any"),
            ("bad", Some(1), "/klama"),
            ("", Some(1), "/klama"),
            ("%2B5", Some(5), "?q=klama&minVotes=5"),
            ("0", Some(0), "?q=klama&minVotes=0"),
            ("-3", Some(-3), "?q=klama&minVotes=-3"),
            ("1", Some(1), "/klama"),
            (
                "99999999999999999999999999999999999",
                Some(20),
                "?q=klama&minVotes=20",
            ),
            (
                "-99999999999999999999999999999999999",
                Some(-10),
                "?q=klama&minVotes=-10",
            ),
            ("99999999999999999999999999999999999x", Some(1), "/klama"),
        ] {
            let state = parse_vlacku_web_route("/vlacku", &format!("q=klama&minVotes={raw}"));
            assert_eq!(state.min_votes.as_search_min_votes(), expected, "{raw}");
            let url = vlacku_web_url("", &state);
            assert_eq!(url, format!("/vlacku{suffix}"), "{raw}");
            let (path, query) = url.split_once('?').unwrap_or((&url, ""));
            assert_eq!(parse_vlacku_web_route(path, query), state, "{raw}");
            assert_eq!(normalize_vlacku_state(&state).min_votes, state.min_votes);
        }
        for key in ["min-votes", "min_votes"] {
            assert_eq!(
                parse_vlacku_web_route("/vlacku", &format!("{key}=0"))
                    .min_votes
                    .as_search_min_votes(),
                Some(0)
            );
        }
        let old: VlackuWebState =
            serde_json::from_str(r#"{"mode":"word","query":"klama","count":20,"word-types":[]}"#)
                .expect("old state");
        assert_eq!(old.min_votes, VlackuVoteFilter::default());
        assert!(serde_json::from_str::<VlackuVoteFilter>(r#"{"at-least":{"votes":50}}"#).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_vote_filter_keeps_literal_magic_words() {
        for word in [
            "me'oi", "ma'oi", "zo'oi", "lo'ai", "zo", "zoi", "lo'u", "la'o", "le'u", "si", "sa",
            "su", "zei", "bu", "fa'o", "y",
        ] {
            let state = VlackuWebState {
                query: word.to_owned(),
                min_votes: new!(VlackuVoteFilter::AtLeast { votes: 20 }),
                ..VlackuWebState::default()
            };
            let result = build_vlacku_web_result(&state);
            let card = result
                .cards
                .iter()
                .find(|card| card.word == word)
                .unwrap_or_else(|| panic!("{word}: {:?}", result.cards));
            assert!(!card.invalid_lojban_word, "{word}");
            assert!(result.errors.is_empty(), "{word}: {:?}", result.errors);
            assert!(!result.hidden_by_vote_filter, "{word}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_vote_exemption_preserves_original_spelling_and_boundaries() {
        for (query, expected) in [
            ("lo.jban.girzu", None),
            ("LOjbangirzu", Some("lojbangirzu")),
            ("me.hoi", None),
            ("ло.жбан.гирзу", None),
            (
                "\u{ed84}\u{eda3}.\u{ed96}\u{ed90}\u{eda0}\u{ed97}.\u{ed92}\u{eda2}\u{ed94}\u{ed95}\u{eda4}",
                None,
            ),
            (".klama.", Some("klama")),
            (" klama ", Some("klama")),
            ("LojbangIrzu", Some("lojbangirzu")),
            ("lo,jban,girzu", Some("lojbangirzu")),
            ("mehoi", Some("me'oi")),
            ("ложбангирзу", Some("lojbangirzu")),
            (
                "\u{ed84}\u{eda3}\u{ed96}\u{ed90}\u{eda0}\u{ed97}\u{ed92}\u{eda2}\u{ed94}\u{ed95}\u{eda4}",
                Some("lojbangirzu"),
            ),
        ] {
            let state = VlackuWebState {
                query: query.to_owned(),
                min_votes: new!(VlackuVoteFilter::AtLeast { votes: 20 }),
                ..VlackuWebState::default()
            };
            let result = build_vlacku_web_result(&state);
            assert_eq!(result.state.query, query.trim());
            match expected {
                Some(word) => assert!(result.cards.iter().any(|card| card.word == word), "{query}"),
                None => assert!(result.cards.is_empty(), "{query}: {:?}", result.cards),
            }
            let url = vlacku_web_url("", &result.state);
            let (path, query_string) = url.split_once('?').unwrap_or((&url, ""));
            let reloaded = build_vlacku_web_result(&parse_vlacku_web_route(path, query_string));
            assert_eq!(reloaded.cards, result.cards, "reload: {query}");
            assert_eq!(reloaded.state.query, result.state.query);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_vote_filter_steps_cover_all_stops_and_saturate() {
        let mut filter = new!(VlackuVoteFilter::Any);
        assert_eq!(filter.step_down(), filter);
        for votes in -10..=20 {
            filter = filter.step_up();
            assert_eq!(filter.as_search_min_votes(), Some(votes));
        }
        assert_eq!(filter.step_up(), filter);
        assert_eq!(filter.step_by(i32::MIN).as_search_min_votes(), None);
        assert_eq!(filter.step_by(i32::MAX).as_search_min_votes(), Some(20));
        for votes in (-10..20).rev() {
            filter = filter.step_down();
            assert_eq!(filter.as_search_min_votes(), Some(votes));
        }
        assert_eq!(filter.step_down().as_search_min_votes(), None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_vote_filter_applies_to_all_modes_and_reports_hidden_matches() {
        let dictionary = jbotci_dictionary_data::english();
        let entry = dictionary
            .entries()
            .iter()
            .find(|entry| entry.score.get() == 0.0 && !entry.word.is_empty())
            .expect("zero-vote entry");
        let index = dictionary
            .entries()
            .iter()
            .position(|candidate| std::ptr::eq(candidate, entry))
            .expect("entry index");
        let state = VlackuWebState {
            mode: VlackuWebMode::Meaning,
            query: "test".to_owned(),
            ..VlackuWebState::default()
        };
        let hits = [VlackuSemanticSearchHit {
            entry_index: index,
            score: 0.8,
        }];
        let hidden = build_vlacku_semantic_web_result_with_loading(&state, &hits, None, false);
        assert!(hidden.cards.is_empty());
        assert!(hidden.hidden_by_vote_filter);
        let any = VlackuWebState {
            min_votes: new!(VlackuVoteFilter::Any),
            ..state.clone()
        };
        assert_eq!(
            build_vlacku_semantic_web_result_with_loading(&any, &hits, None, false)
                .cards
                .len(),
            1
        );
        assert!(
            !build_vlacku_semantic_web_result_with_loading(&state, &[], None, false)
                .hidden_by_vote_filter
        );
        assert!(
            !build_vlacku_semantic_web_result_with_loading(&state, &hits, None, true)
                .hidden_by_vote_filter
        );
        assert!(
            !build_vlacku_semantic_web_result_with_loading(
                &state,
                &hits,
                Some("Loading".to_owned()),
                false
            )
            .hidden_by_vote_filter
        );
        for mode in [
            VlackuWebMode::Word,
            VlackuWebMode::Rafsi,
            VlackuWebMode::Sound,
        ] {
            let query = match mode {
                VlackuWebMode::Word => "/.*/",
                VlackuWebMode::Rafsi => "*",
                _ => "klama",
            };
            let result = build_vlacku_web_result(&VlackuWebState {
                mode,
                query: query.to_owned(),
                min_votes: new!(VlackuVoteFilter::AtLeast { votes: 20 }),
                ..VlackuWebState::default()
            });
            assert!(
                !result.cards.is_empty(),
                "official entries survive {mode:?}"
            );
            assert!(
                result.cards.iter().all(|card| match &card.votes {
                    VlackuVoteDisplay::Hidden => false,
                    VlackuVoteDisplay::Unknown => true,
                    VlackuVoteDisplay::Known(votes) =>
                        votes == "∞" || votes.parse::<i32>().is_ok_and(|votes| votes >= 20),
                }),
                "{mode:?}"
            );
        }
        let empty = VlackuWebState {
            query: "/^lojbangirzu$/".to_owned(),
            min_votes: new!(VlackuVoteFilter::AtLeast { votes: 20 }),
            ..VlackuWebState::default()
        };
        assert!(build_vlacku_web_result(&empty).hidden_by_vote_filter);
        let exact = VlackuWebState {
            query: "lojbangirzu".to_owned(),
            ..empty
        };
        assert!(!build_vlacku_web_result(&exact).cards.is_empty());
        assert!(!build_vlacku_web_result(&VlackuWebState::default()).hidden_by_vote_filter);
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vlacku_semantic_eligibility_uses_the_shared_vote_and_word_type_predicate() {
        let state = VlackuWebState {
            mode: VlackuWebMode::Meaning,
            query: "test".to_owned(),
            word_types: vec!["gismu".to_owned()],
            min_votes: new!(VlackuVoteFilter::AtLeast { votes: 20 }),
            ..VlackuWebState::default()
        };
        let eligibility = vlacku_semantic_entry_eligibility(&state);
        let json = serde_json::to_value(&eligibility).expect("eligibility transport");
        assert!(json["eligible"].is_array());
        assert!(json["withoutVoteFilter"].is_array());
        assert_eq!(
            serde_json::from_value::<VlackuSemanticEligibility>(json)
                .expect("eligibility round trip"),
            eligibility
        );
        let options = VlackuSearchOptions::default()
            .with_data(data! { word_types: vec![WordTypeFilter::Gismu], min_votes: Some(20) });
        for (index, entry) in jbotci_dictionary_data::english()
            .entries()
            .iter()
            .enumerate()
        {
            assert_eq!(
                eligibility.eligible.contains(&index),
                dictionary_entry_passes_vlacku_entry_filters(entry, &options)
            );
            assert_eq!(
                eligibility.without_vote_filter.contains(&index),
                WordTypeFilter::Gismu.matches_word_type(entry.word_type)
            );
        }
        assert!(
            eligibility
                .eligible
                .is_subset(&eligibility.without_vote_filter)
        );
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|text| text.len() <= limit.get()) || ret.is_err())]
pub fn render_page_head_metadata_block_with_limit(
    origin: Option<&str>,
    meta: &PageMeta,
    include_title: bool,
    limit: jbotci_output::budget::ByteLimit,
) -> Result<String, jbotci_output::budget::OutputLimitError> {
    let budget = jbotci_output::budget::OutputBudget::new(limit);
    for field in [&meta.title, &meta.description, &meta.canonical_url]
        .into_iter()
        .chain(meta.image.iter().map(|image| &image.href))
    {
        budget.charge(field.len())?;
    }
    let scope = jbotci_output::budget::TextScope::new(limit);
    scope.finish(render_page_head_metadata_block_in_scope(
        origin,
        meta,
        include_title,
        &scope,
    ))
}
#[requires(true)]
#[ensures(true)]
fn escape_html_text_in_scope(input: &str, scope: &jbotci_output::budget::TextScope) -> String {
    let mut output = scope.buffer();
    for character in input.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            character => output.push(character),
        }
    }
    output.into_piece()
}
#[requires(true)]
#[ensures(true)]
fn escape_html_attr_in_scope(input: &str, scope: &jbotci_output::budget::TextScope) -> String {
    let mut output = scope.buffer();
    for character in input.chars() {
        match character {
            '&' => output.push_str("&amp;"),
            '<' => output.push_str("&lt;"),
            '>' => output.push_str("&gt;"),
            '"' => output.push_str("&quot;"),
            '\'' => output.push_str("&#39;"),
            character => output.push(character),
        }
    }
    output.into_piece()
}

#[requires(true)]
#[ensures(
    !words.is_empty()
        || matches!(ret, Ok(ref ipa) if matches!(ipa.as_data(), GentufaIpaTextData::Absence))
)]
fn render_ipa_for_web_with_limits(
    words: &[WordLike],
    source: &str,
    limits: Option<jbotci_output::budget::RenderLimits>,
) -> Result<GentufaIpaText, WebComputeError> {
    if words.is_empty() {
        return Ok(new!(GentufaIpaText::Absence));
    }
    let limit = limits.map(|limits| limits.text).unwrap_or_else(|| {
        jbotci_output::budget::ByteLimit::new(usize::MAX).expect("positive unlimited limit")
    });
    match jbotci_output::ipa_morphology_text_with_limit(words, source, limit) {
        Ok(text) if text.is_empty() => Ok(new!(GentufaIpaText::Absence)),
        Ok(text) => Ok(new!(GentufaIpaText::Pronunciation(text))),
        Err(error) => match web_compute_error_for_output(&error) {
            Some(web_error) => Err(web_error),
            None => {
                let message = jbotci_output::budget::bounded_format(format_args!("{error}"), limit)
                    .map_err(|_| WebComputeError::output_limit())?;
                Ok(new!(GentufaIpaText::Error { message }))
            }
        },
    }
}

#[cfg(test)]
mod blocks_acceptance_tests;

#[cfg(test)]
mod orthography_serde_tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    /// The `orthography` fields keep the serialized name `script`, so saved
    /// options and worker messages read the same after the rename (#1438).
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn web_and_block_options_and_export_requests_keep_the_serialized_name_script() {
        let options = GentufaWebOptions {
            orthography: GentufaOrthography::Zbalermorna,
            ..GentufaWebOptions::default()
        };
        let value = serde_json::to_value(&options).unwrap();
        assert_eq!(value["script"], "zbalermorna");
        assert!(value.get("orthography").is_none(), "{value}");
        assert_eq!(
            serde_json::from_value::<GentufaWebOptions>(value).unwrap(),
            options
        );

        let blocks = jbotci_gentufa::GentufaBlockOptions {
            orthography: GentufaOrthography::Zbalermorna,
            ..jbotci_gentufa::GentufaBlockOptions::default()
        };
        let value = serde_json::to_value(blocks).unwrap();
        assert_eq!(value["script"], "zbalermorna");
        assert!(value.get("orthography").is_none(), "{value}");
        assert_eq!(
            serde_json::from_value::<jbotci_gentufa::GentufaBlockOptions>(value).unwrap(),
            blocks
        );

        let response = run_web_compute_request(WebComputeRequest::GentufaPage {
            base_path: "/jbotci".to_owned(),
            state: GentufaWebState {
                text: "mi klama".to_owned(),
                dialect: None,
                view_mode: GentufaWebViewMode::Blocks,
                output: GentufaTextOutput::Groups,
                show_elided: false,
                show_glosses: false,
                show_compounds: true,
            },
            request: GentufaWebRequest {
                text: "mi klama".to_owned(),
                options: GentufaWebOptions::default(),
            },
        })
        .expect("gentufa compute succeeds");
        let WebComputeResponse::GentufaPage {
            result: GentufaWebResult::Success(success),
            ..
        } = response
        else {
            panic!("expected a parsed gentufa page");
        };
        for request in [
            WebComputeRequest::GentufaBlocksSvg {
                layout: success.blocks_layout.clone(),
                show_glosses: false,
                orthography: GentufaOrthography::Cyrillic,
            },
            WebComputeRequest::GentufaBlocksPng {
                layout: success.blocks_layout,
                show_glosses: false,
                orthography: GentufaOrthography::Cyrillic,
            },
        ] {
            let value = serde_json::to_value(&request).unwrap();
            assert_eq!(value["script"], "cyrillic");
            assert!(value.get("orthography").is_none());
            assert_eq!(
                serde_json::from_value::<WebComputeRequest>(value).unwrap(),
                request
            );
        }
    }
}
