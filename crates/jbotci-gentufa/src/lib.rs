//! Shared gentufa block layout and SVG/PNG export support.

#![recursion_limit = "1024"]

mod compounds;
#[cfg(any(test, feature = "fixture-test-support"))]
pub mod fixture_test_support;
mod render;
#[cfg(any(test, feature = "fixture-test-support"))]
use compounds::AppliedCompoundTrace;
pub use compounds::{
    AppliedGentufaCompound, GentufaCompoundExpectation, GentufaCompoundExpectationData,
    GentufaCompoundKind, GentufaCompoundLayout, GentufaCompoundMember,
    GentufaCompoundNonApplication, GentufaCompoundNonApplicationReason, GentufaCompoundSpec,
};
use compounds::{
    BlockLeafOrigin, BlockLeafOriginData, CompositeKind, node_compound_kind, part_compound_kind,
    rewrite_compounds,
};
#[cfg(any(test, feature = "fixture-test-support"))]
use fixture_test_support::{
    BlocksProjectionTrace, BlocksProjectionTraceData, BlocksWorkCounts, capture_bare_tree_trace,
};

use std::cmp::Reverse;
use std::collections::HashMap;
use std::fmt;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::num::NonZeroUsize;
use std::str::FromStr;

#[allow(unused_imports)]
use bityzba::{
    contract_trait, data, ensures, expensive_ensures, expensive_invariant, invariant, new,
    requires, try_new,
};
pub use jbotci_morphology::WordKind;
#[cfg(test)]
use jbotci_morphology::segment_words_with_modifiers;
use jbotci_morphology::{
    LeadingPauseContext, LeadingPauseVowelMode, NodeRef as MorphologyNodeRef, PhonemeRenderOptions,
    TreeNode as MorphologyTreeNode, Verbatim, Word, WordKey, WordLike,
    word_needs_leading_pause_in_context,
};
pub use jbotci_orthography::{
    LojbanOrthography as GentufaOrthography, render_latin_word_surface_for_orthography,
    render_loose_latin_text_for_orthography,
};
pub use jbotci_output::{
    GlideMark, ReferenceLabelWord, ReferenceLabelWordData, ReferenceSlotWord,
    ReferenceSlotWordData, StressMark,
};
use jbotci_output::{
    ReferenceAnnotationSource, ReferenceAnnotationSourceData, ReferenceDisplayModel,
    ReferenceName as OutputReferenceName, ReferenceSlotName as OutputReferenceSlotName,
    RichReferenceAnnotation, fai_slot_display_text, phoneme_render_options_for_orthography,
    supplied_terminator,
};
use jbotci_semantics::references::{GeneratedSyntaxIndex, RawSyntaxNodeId};
use jbotci_source::SourceSpan;
use jbotci_syntax::generated_model::recovered::{
    AtomRef as RecoveredSyntaxAtomRef, NodeRef as RecoveredSyntaxNodeRef,
    TextSyntax as RecoveredTextSyntax, TreeNode as RecoveredSyntaxTreeNode,
};
use jbotci_syntax::generated_model::{
    self, AtomRef as GeneratedSyntaxAtomRef, NodeRef as GeneratedSyntaxNodeRef,
    TextSyntax as GeneratedTextSyntax, TreeNode as GeneratedSyntaxTreeNode,
};
use jbotci_syntax::tree::Token;
use jbotci_syntax::{WithIndicators, WithIndicatorsData};
use jbotci_tree::{RecoveryItemState, RecoveryProjection, TreeVisitor};
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub use render::{
    DEFAULT_GENTUFA_PNG_SCALE, EmbeddedGentufaFonts, GentufaExportError, GentufaFontData,
    GentufaLimit, GentufaLimitData, GentufaPngOptions, GentufaRasterPlan, GentufaRenderLimits,
    GentufaSvgOptions, checked_svg_raster_plan, render_gentufa_blocks_png,
    render_gentufa_blocks_png_with_limits, render_gentufa_blocks_svg,
    render_gentufa_blocks_svg_with_limits,
};

#[invariant(byte_start <= byte_end, "byte range must be ordered")]
#[invariant(char_start <= char_end, "character range must be ordered")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct WebSourceRange {
    pub byte_start: usize,
    pub byte_end: usize,
    pub char_start: usize,
    pub char_end: usize,
}

/// A reference label. `stem` is the start of a Latin word, and `stem_kind`
/// is the kind of that word. The stem is Latin in every view. A view writes
/// it in its own orthography with [`reference_stem_display_text`]. A label is
/// only text. Two references can have the same label, and
/// [`ReferenceMarkerKey`] tells them apart.
#[invariant(!stem.is_empty(), "reference labels must have a non-empty stem")]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ReferenceLabel {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub choice: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub join: Option<jbotci_output::JoinLabel>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub alternative: Option<jbotci_output::SlotAlternative>,
    pub stem: String,
    pub stem_kind: WordKind,
    pub occurrence: Option<NonZeroUsize>,
    pub slot: Option<ReferenceSlotLabel>,
}

impl ReferenceLabel {
    #[requires(true)]
    #[ensures(ret.stem == stem && ret.stem_kind == stem_kind)]
    pub fn new(
        stem: &str,
        stem_kind: WordKind,
        occurrence: Option<NonZeroUsize>,
        slot: Option<ReferenceSlotLabel>,
    ) -> Self {
        new!(ReferenceLabel {
            choice: None,
            join: None,
            alternative: None,
            stem: stem.to_owned(),
            stem_kind,
            occurrence,
            slot,
        })
    }

    /// The label as plain Latin text, such as `k1<2>`.
    #[requires(true)]
    #[ensures(ret.starts_with(&self.stem))]
    pub fn latin_text(&self) -> String {
        let mut text = self.stem.clone();
        if let Some(occurrence) = self.occurrence {
            text.push_str(&occurrence.to_string());
        }
        if let Some(slot) = &self.slot {
            text.push('<');
            text.push_str(&slot.text());
            text.push('>');
        }
        if self.choice.is_some() {
            text.push('?');
        }
        text
    }
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(::Numbered(_) => true)]
#[invariant(::Modal(_) => true)]
#[invariant(::PlaceQuestion => true)]
#[invariant(::Fai => true)]
pub enum ReferenceSlotLabel {
    Numbered(u8),
    Modal(Vec<ReferenceSlotWord>),
    PlaceQuestion,
    Fai,
}

impl ReferenceSlotLabel {
    /// The Latin slot text. It does not depend on the orthography of a view.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn text(&self) -> String {
        match self {
            Self::Numbered(place) => place.to_string(),
            Self::Modal(words) if words.is_empty() => "modal".to_owned(),
            Self::Modal(words) => words
                .iter()
                .map(|word| reference_label_plain_text(word.text()))
                .collect::<Vec<_>>()
                .join(" "),
            Self::PlaceQuestion => "place-question".to_owned(),
            Self::Fai => "fai".to_owned(),
        }
    }
}

/// The stem of `label` as a view in `orthography` shows it.
#[requires(true)]
#[ensures(!ret.is_empty())]
pub fn reference_stem_display_text(
    label: &ReferenceLabel,
    orthography: GentufaOrthography,
) -> String {
    reference_stem_spelling(&label.stem, label.stem_kind, orthography)
}

/// How a diagram in `orthography` writes `stem`, the Latin start of a word of
/// the given kind. The reference model uses the same spelling to find the
/// stems that look the same.
///
/// A Latin stem uses math italic letters and has no stress or glide marks.
/// Another orthography has no math letters, so the stem is the plain word
/// start in that orthography. It also has no stress mark. Glides stay,
/// because Cyrillic and Zbalermorna write a glide as its own letter.
#[requires(!stem.is_empty())]
#[ensures(!ret.is_empty())]
#[expensive_ensures(orthography == GentufaOrthography::Latin -> ret == math_alphanumeric_stem(stem))]
pub fn reference_stem_spelling(
    stem: &str,
    kind: WordKind,
    orthography: GentufaOrthography,
) -> String {
    if orthography == GentufaOrthography::Latin {
        math_alphanumeric_stem(stem)
    } else {
        render_latin_word_surface_for_orthography(
            orthography,
            kind,
            &reference_label_unstressed_text(stem),
        )
    }
}

/// The slot text of a label as a view in `orthography` shows it.
///
/// The words of a modal tag and the cmavo `fai` are Lojban words, so a view
/// writes them in its orthography, like the stem. Place numbers, the source
/// text of a tag without word tokens, and the English slot names keep the
/// Latin form, in math sans-serif letters.
#[requires(true)]
#[ensures(!ret.is_empty())]
#[expensive_ensures(orthography == GentufaOrthography::Latin -> ret == math_sans_alphanumeric_text(&slot.text()))]
pub fn reference_slot_display_text(
    slot: &ReferenceSlotLabel,
    orthography: GentufaOrthography,
) -> String {
    match slot {
        ReferenceSlotLabel::Modal(words)
            if orthography != GentufaOrthography::Latin && !words.is_empty() =>
        {
            words
                .iter()
                .map(|word| match word.as_data() {
                    data!(ReferenceSlotWord::Word(word)) => {
                        render_latin_word_surface_for_orthography(
                            orthography,
                            word.kind,
                            &reference_label_unstressed_text(&word.text),
                        )
                    }
                    data!(ReferenceSlotWord::SourceText(text)) => {
                        math_sans_alphanumeric_text(&reference_label_plain_text(text))
                    }
                })
                .collect::<Vec<_>>()
                .join(" ")
        }
        ReferenceSlotLabel::Fai if orthography != GentufaOrthography::Latin => {
            fai_slot_display_text(orthography, PhonemeRenderOptions::default())
        }
        _ => math_sans_alphanumeric_text(&slot.text()),
    }
}

#[expensive_invariant(
    blocks.iter().all(|block| {
        block.col < *max_col
            && block.row < *max_row
            && block.col + block.col_span <= *max_col
            && block.row + block.row_span <= *max_row
    }),
    "all blocks must fit inside the declared layout grid"
)]
#[expensive_invariant(
    blocks.iter().all(|block| block.role.is_error() == block.error_index.is_some()),
    "only recovered error blocks carry diagnostic indices"
)]
#[expensive_invariant(blocks.iter().filter(|block| block.is_leaf && block.role.is_normal()).all(|block| block.row + block.row_span == *max_row), "normal leaves reach the bottom row")]
#[expensive_invariant(blocks.iter().enumerate().all(|(index, block)| blocks[index + 1..].iter().all(|other|
    block.row + block.row_span <= other.row || other.row + other.row_span <= block.row
        || block.col + block.col_span <= other.col || other.col + other.col_span <= block.col)), "block rectangles never overlap")]
// Together with containment and non-overlap, equal area means every grid cell
// is covered exactly once, without scanning every cell against every block.
#[expensive_invariant(
    max_col.checked_mul(*max_row).is_some_and(|grid_area| {
        blocks.iter().try_fold(0usize, |area, block| {
            area.checked_add(block.col_span.checked_mul(block.row_span)?)
        }) == Some(grid_area)
    }),
    "block rectangles must cover every grid cell exactly once"
)]
#[expensive_invariant(
    blocks.iter().filter(|block| block.parent_block_id.is_none()).count() == usize::from(!blocks.is_empty()),
    "a non-empty layout has exactly one root block"
)]
#[expensive_invariant(
    blocks.iter().all(|block| {
        block.parent_block_id.as_ref().is_none_or(|parent_id| {
            blocks.iter().any(|parent| {
                &parent.block_id == parent_id
                    && parent.row < block.row
                    && parent.col <= block.col
                    && block.col + block.col_span <= parent.col + parent.col_span
            })
        })
    }),
    "every block's parent is a block above it whose columns enclose its own"
)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GentufaBlocksLayout<Tooltip = (), ReferenceTooltip = ()> {
    pub blocks: Vec<GentufaBlock<Tooltip, ReferenceTooltip>>,
    pub max_col: usize,
    pub max_row: usize,
}

#[invariant(*col_span > 0, "block column span must be positive")]
#[invariant(*row_span > 0, "block row span must be positive")]
#[invariant(
    span.as_ref().is_none_or(|span| {
        span.byte_start <= span.byte_end && span.char_start <= span.char_end
    }),
    "block source ranges must be ordered"
)]
#[invariant(
    role.is_error() == error_index.is_some(),
    "error blocks must carry exactly one diagnostic index"
)]
#[invariant(
    !role.is_error() || *is_leaf,
    "error blocks must be layout leaves"
)]
#[invariant(
    !role.is_error()
        || !raw_text.is_empty()
        || span.as_ref().is_some_and(|span| {
            span.byte_start == span.byte_end && span.char_start == span.char_end
        }),
    "empty error markers must have zero-width source ranges"
)]
#[invariant(compound_kind.is_none() || (*is_leaf && role.is_normal() && *col_span >= 2))]
#[invariant(match compound_kind {Some(GentufaCompoundKind::CmavoSequence) => *token_kind == Some(WordKind::Cmavo), Some(GentufaCompoundKind::Zei) => token_kind.is_none(), None => true})]
#[invariant(
    parent_block_id.as_ref().is_none_or(|parent| parent != block_id),
    "a block is never its own parent"
)]
#[invariant(word_key.as_ref().is_none_or(|key| *is_leaf && !role.is_error() && *token_kind == Some(key.kind)))]
#[invariant(!role.is_elided() || word_key.as_ref().is_none_or(|key| key.kind == WordKind::Cmavo))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct GentufaBlock<Tooltip = (), ReferenceTooltip = ()> {
    pub block_id: String,
    /// The enclosing block in the parse hierarchy: the block one level up
    /// whose column range contains this one. `None` only for the root. This
    /// is the tree structure itself; the grid position alone cannot recover
    /// it, because the grid groups blocks by depth, not by parent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_block_id: Option<String>,
    pub node_ids: Vec<usize>,
    pub label: String,
    pub is_leaf: bool,
    #[serde(default, skip_serializing_if = "GentufaBlockRole::is_normal")]
    pub role: GentufaBlockRole,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error_index: Option<usize>,
    pub token_kind: Option<WordKind>,
    /// Parsed identity keeps words that share a dialect source range distinct.
    /// An elided leaf has the identity of the cmavo that the grammar supplies,
    /// so a dictionary lookup does not depend on `display_text`. The key of an
    /// elided leaf is absent when the producer already attached its card.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word_key: Option<WordKey>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compound_kind: Option<GentufaCompoundKind>,
    pub ref_markers: Vec<ReferenceMarker<ReferenceTooltip>>,
    pub span: Option<WebSourceRange>,
    pub node_types: Vec<String>,
    pub ancestors: Vec<String>,
    pub col: usize,
    pub col_span: usize,
    pub row: usize,
    pub row_span: usize,
    pub color: String,
    pub raw_text: String,
    pub display_text: String,
    pub glosses: Vec<String>,
    pub definition: Option<String>,
    pub tooltip: Option<Tooltip>,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GentufaBlockRole {
    #[default]
    Normal,
    Elided,
    Error,
}

impl GentufaBlockRole {
    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Normal))]
    pub const fn is_normal(&self) -> bool {
        matches!(self, Self::Normal)
    }

    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Elided))]
    pub const fn is_elided(self) -> bool {
        matches!(self, Self::Elided)
    }

    #[requires(true)]
    #[ensures(ret == matches!(self, Self::Error))]
    pub const fn is_error(self) -> bool {
        matches!(self, Self::Error)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub enum ReferenceMarkerRole {
    Reference,
    Referent,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub enum ReferenceMarkerKind {
    Reference,
    Sumti,
}

impl ReferenceMarkerKind {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Reference => "reference",
            Self::Sumti => "sumti",
        }
    }
}

/// One visible reference label of a box.
///
/// A box has one marker for each direction, source node and slot. If several
/// records of the reference analysis have the same three, the marker carries
/// all of them in `sources`, so the reader sees one label and no link is lost.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct ReferenceMarker<Tooltip = ()> {
    pub role: ReferenceMarkerRole,
    pub kind: ReferenceMarkerKind,
    pub label: ReferenceLabel,
    pub sources: Vec<ReferenceMarkerSource>,
    pub tooltip: Option<Tooltip>,
}

#[invariant(::PlaceFrame { display_word, lookup_word, .. } => !display_word.is_empty() && !lookup_word.is_empty())]
#[invariant(::PlaceAssignment { display_word, lookup_word, .. } => !display_word.is_empty() && !lookup_word.is_empty())]
#[invariant(::DiscourseEdge { display_word, lookup_word, .. } => !display_word.is_empty() && !lookup_word.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case", tag = "kind")]
pub enum ReferenceMarkerSource {
    PlaceFrame {
        frame: usize,
        source_node: usize,
        display_word: String,
        lookup_word: String,
    },
    PlaceAssignment {
        frame: usize,
        assignment: usize,
        source_node: usize,
        target_node: usize,
        display_word: String,
        lookup_word: String,
    },
    DiscourseEdge {
        edge: usize,
        source_node: usize,
        target_node: usize,
        display_word: String,
        lookup_word: String,
    },
}

impl<Tooltip> ReferenceMarker<Tooltip> {
    /// The identity of this marker. A marker without a source has none, and
    /// a view draws it as text that nothing can follow.
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|key| key.role() == self.role && key.ends.len() == self.sources.len()))]
    pub fn key(&self) -> Option<ReferenceMarkerKey> {
        let ends = self
            .sources
            .iter()
            .map(|source| ReferenceLinkEnd::new(self.role, source))
            .collect::<Option<Vec<_>>>()?;
        try_new!(ReferenceMarkerKey { ends }).ok()
    }
}

/// The identity of a reference marker within one parse: the link ends that
/// the marker carries.
///
/// The text of the label takes no part, so references with equal labels stay
/// apart. All the markers of one source node are a family.
#[invariant(ends.first().is_some_and(|first| ends.iter().all(|end| end.role() == first.role() && end.source_node() == first.source_node())), "a marker has at least one link end, and all its ends have one role and one source node")]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct ReferenceMarkerKey {
    pub ends: Vec<ReferenceLinkEnd>,
}

impl ReferenceMarkerKey {
    #[requires(true)]
    #[ensures(true)]
    pub fn role(&self) -> ReferenceMarkerRole {
        self.ends[0].role()
    }

    /// The syntax node that refers. It names the family of the marker.
    #[requires(true)]
    #[ensures(true)]
    pub fn source_node(&self) -> usize {
        self.ends[0].source_node()
    }

    /// Whether an arrow goes from this marker to `target`. Two markers have
    /// one arrow, even if several links join them.
    #[requires(true)]
    #[ensures(ret -> self.role() == ReferenceMarkerRole::Reference && target.role() == ReferenceMarkerRole::Referent)]
    #[ensures(ret -> self.source_node() == target.source_node())]
    pub fn points_to(&self, target: &Self) -> bool {
        self.ends
            .iter()
            .any(|end| target.ends.iter().any(|other| end.points_to(*other)))
    }

    /// Whether a view highlights `other` while the user points at this
    /// marker. A source selects its family. A target selects itself and the
    /// source that points to it.
    #[requires(true)]
    #[ensures(ret -> self.source_node() == other.source_node())]
    #[ensures(self == other -> ret)]
    pub fn selects(&self, other: &Self) -> bool {
        match self.role() {
            ReferenceMarkerRole::Reference => self.source_node() == other.source_node(),
            ReferenceMarkerRole::Referent => self == other || other.points_to(self),
        }
    }
}

/// The form of a key in a DOM attribute. [`FromStr`] reads it back.
impl fmt::Display for ReferenceMarkerKey {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for (index, end) in self.ends.iter().enumerate() {
            if index > 0 {
                formatter.write_str(" ")?;
            }
            write!(formatter, "{end}")?;
        }
        Ok(())
    }
}

impl FromStr for ReferenceMarkerKey {
    type Err = ReferenceMarkerKeyParseError;

    #[requires(true)]
    #[ensures(ret.is_ok() -> text.contains(':'))]
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let ends = text
            .split(' ')
            .map(str::parse)
            .collect::<Result<Vec<ReferenceLinkEnd>, _>>()?;
        try_new!(ReferenceMarkerKey { ends }).map_err(|_| ReferenceMarkerKeyParseError)
    }
}

/// One end of one link: of a place assignment to its frame, or of a discourse
/// edge.
///
/// The reference analysis numbers its syntax nodes, place frames, place
/// assignments and discourse edges, and the end holds those numbers.
#[invariant(::Frame { .. } => true)]
#[invariant(::Assignment { .. } => true)]
#[invariant(::EdgeSource { .. } => true)]
#[invariant(::EdgeTarget { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ReferenceLinkEnd {
    /// The selbri end of a place frame.
    Frame { source_node: usize, frame: usize },
    /// The sumti end of one place assignment of a frame.
    Assignment {
        source_node: usize,
        frame: usize,
        assignment: usize,
    },
    /// The end of a discourse edge that refers.
    EdgeSource { source_node: usize, edge: usize },
    /// The end of a discourse edge that the other end refers to.
    EdgeTarget { source_node: usize, edge: usize },
}

impl ReferenceLinkEnd {
    /// The end that a marker with this role has for this source. A place frame
    /// has only an outgoing end, and a place assignment has only an incoming
    /// end, so the other combinations have no end.
    #[requires(true)]
    #[ensures(ret.is_none_or(|end| end.role() == role))]
    pub fn new(role: ReferenceMarkerRole, source: &ReferenceMarkerSource) -> Option<Self> {
        match (role, source.as_data()) {
            (
                ReferenceMarkerRole::Reference,
                data!(ReferenceMarkerSource::PlaceFrame {
                    frame,
                    source_node,
                    ..
                }),
            ) => Some(Self::Frame {
                source_node: *source_node,
                frame: *frame,
            }),
            (
                ReferenceMarkerRole::Referent,
                data!(ReferenceMarkerSource::PlaceAssignment {
                    frame,
                    assignment,
                    source_node,
                    ..
                }),
            ) => Some(Self::Assignment {
                source_node: *source_node,
                frame: *frame,
                assignment: *assignment,
            }),
            (
                ReferenceMarkerRole::Reference,
                data!(ReferenceMarkerSource::DiscourseEdge {
                    edge,
                    source_node,
                    ..
                }),
            ) => Some(Self::EdgeSource {
                source_node: *source_node,
                edge: *edge,
            }),
            (
                ReferenceMarkerRole::Referent,
                data!(ReferenceMarkerSource::DiscourseEdge {
                    edge,
                    source_node,
                    ..
                }),
            ) => Some(Self::EdgeTarget {
                source_node: *source_node,
                edge: *edge,
            }),
            (ReferenceMarkerRole::Referent, data!(ReferenceMarkerSource::PlaceFrame { .. }))
            | (
                ReferenceMarkerRole::Reference,
                data!(ReferenceMarkerSource::PlaceAssignment { .. }),
            ) => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub const fn role(self) -> ReferenceMarkerRole {
        match self {
            Self::Frame { .. } | Self::EdgeSource { .. } => ReferenceMarkerRole::Reference,
            Self::Assignment { .. } | Self::EdgeTarget { .. } => ReferenceMarkerRole::Referent,
        }
    }

    /// The syntax node that refers. It names the family of the end.
    #[requires(true)]
    #[ensures(true)]
    pub const fn source_node(self) -> usize {
        match self {
            Self::Frame { source_node, .. }
            | Self::Assignment { source_node, .. }
            | Self::EdgeSource { source_node, .. }
            | Self::EdgeTarget { source_node, .. } => source_node,
        }
    }

    /// Whether this end and `target` are the two ends of one link.
    #[requires(true)]
    #[ensures(ret -> self.role() == ReferenceMarkerRole::Reference && target.role() == ReferenceMarkerRole::Referent)]
    #[ensures(ret -> self.source_node() == target.source_node())]
    pub fn points_to(self, target: Self) -> bool {
        self.source_node() == target.source_node()
            && match (self, target) {
                (
                    Self::Frame { frame, .. },
                    Self::Assignment {
                        frame: target_frame,
                        ..
                    },
                ) => frame == target_frame,
                (
                    Self::EdgeSource { edge, .. },
                    Self::EdgeTarget {
                        edge: target_edge, ..
                    },
                ) => edge == target_edge,
                _ => false,
            }
    }
}

/// The form of a link end in a DOM attribute. [`FromStr`] reads it back.
impl fmt::Display for ReferenceLinkEnd {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Frame { source_node, frame } => write!(formatter, "frame:{source_node}:{frame}"),
            Self::Assignment {
                source_node,
                frame,
                assignment,
            } => write!(formatter, "assignment:{source_node}:{frame}:{assignment}"),
            Self::EdgeSource { source_node, edge } => {
                write!(formatter, "edge-source:{source_node}:{edge}")
            }
            Self::EdgeTarget { source_node, edge } => {
                write!(formatter, "edge-target:{source_node}:{edge}")
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
#[error("the text is not a reference marker key")]
#[invariant(true)]
pub struct ReferenceMarkerKeyParseError;

impl FromStr for ReferenceLinkEnd {
    type Err = ReferenceMarkerKeyParseError;

    #[requires(true)]
    #[ensures(ret.is_ok() -> text.contains(':'))]
    fn from_str(text: &str) -> Result<Self, Self::Err> {
        let (kind, numbers) = text.split_once(':').ok_or(ReferenceMarkerKeyParseError)?;
        let numbers = numbers
            .split(':')
            .map(str::parse::<usize>)
            .collect::<Result<Vec<_>, _>>()
            .map_err(|_| ReferenceMarkerKeyParseError)?;
        match (kind, numbers.as_slice()) {
            ("frame", &[source_node, frame]) => Ok(Self::Frame { source_node, frame }),
            ("assignment", &[source_node, frame, assignment]) => Ok(Self::Assignment {
                source_node,
                frame,
                assignment,
            }),
            ("edge-source", &[source_node, edge]) => Ok(Self::EdgeSource { source_node, edge }),
            ("edge-target", &[source_node, edge]) => Ok(Self::EdgeTarget { source_node, edge }),
            _ => Err(ReferenceMarkerKeyParseError),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub struct GentufaBlockAnnotation<Tooltip = ()> {
    pub target: GentufaAnnotationTarget,
    pub glosses: Vec<String>,
    pub definition: Option<String>,
    pub tooltip: Option<Tooltip>,
}

#[invariant(::Word { text, .. } => !text.is_empty())]
#[invariant(::SourceRange { text, .. } => text.as_ref().is_none_or(|text| !text.is_empty()))]
#[invariant(::Block { block_id, text, .. } => !block_id.is_empty() && text.as_ref().is_none_or(|text| !text.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GentufaAnnotationTarget {
    Word {
        range: WebSourceRange,
        key: WordKey,
        text: String,
    },
    SourceRange {
        range: WebSourceRange,
        text: Option<String>,
    },
    Block {
        block_id: String,
        range: Option<WebSourceRange>,
        text: Option<String>,
    },
}

impl<Tooltip> GentufaBlockAnnotation<Tooltip> {
    #[requires(true)]
    #[ensures(true)]
    pub fn range(&self) -> Option<WebSourceRange> {
        match self.target.as_data() {
            data!(GentufaAnnotationTarget::SourceRange { range, .. })
            | data!(GentufaAnnotationTarget::Word { range, .. }) => Some(*range),
            data!(GentufaAnnotationTarget::Block { range, .. }) => *range,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn text(&self) -> Option<&str> {
        match self.target.as_data() {
            data!(GentufaAnnotationTarget::SourceRange { text, .. }) => text.as_deref(),
            data!(GentufaAnnotationTarget::Word { text, .. }) => Some(text),
            data!(GentufaAnnotationTarget::Block { text, .. }) => text.as_deref(),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct GentufaBlockOptions {
    // The serialized name stays `script`, so the wire format does not change.
    #[serde(rename = "script")]
    pub orthography: GentufaOrthography,
    pub show_elided: bool,
    pub phonemes: PhonemeRenderOptions,
}

impl GentufaBlockOptions {
    /// The phoneme options that the blocks write their words with, in their
    /// orthography. See [`phoneme_render_options_for_orthography`].
    #[requires(true)]
    #[ensures(ret == phoneme_render_options_for_orthography(self.orthography, self.phonemes))]
    pub fn view_phonemes(&self) -> PhonemeRenderOptions {
        phoneme_render_options_for_orthography(self.orthography, self.phonemes)
    }
}

impl Default for GentufaBlockOptions {
    #[requires(true)]
    #[ensures(ret.orthography == GentufaOrthography::Latin)]
    fn default() -> Self {
        Self {
            orthography: GentufaOrthography::Latin,
            show_elided: false,
            phonemes: PhonemeRenderOptions::default(),
        }
    }
}

#[requires(true)]
#[ensures(true)]
#[allow(dead_code)]
fn is_emitted_block_id(block_id: &str) -> bool {
    block_id
        .strip_prefix('n')
        .is_some_and(|suffix| suffix.parse::<usize>().is_ok())
}

#[requires(true)]
#[expensive_ensures(ret.max_col >= ret.blocks.iter().map(|block| block.col + block.col_span).max().unwrap_or(0))]
#[expensive_ensures(ret.blocks.iter().all(|block| is_emitted_block_id(&block.block_id) && block.parent_block_id.as_deref().is_none_or(is_emitted_block_id)))]
pub fn generated_model_blocks_layout_with_references<Tooltip: Clone>(
    syntax: &GeneratedTextSyntax,
    source: &str,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    reference_model: Option<&ReferenceDisplayModel>,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    options: &GentufaBlockOptions,
) -> GentufaBlocksLayout<Tooltip> {
    let mut collector =
        GeneratedBlockCollector::<false>::new(source, options, syntax_index, reference_model);
    syntax.visit_in_order(&mut collector);
    finish_blocks_layout(collector, annotations, &[])
        .into_data()
        .layout
}

#[requires(true)]
#[expensive_ensures(ret.max_col >= ret.blocks.iter().map(|block| block.col + block.col_span).max().unwrap_or(0))]
#[expensive_ensures(ret.blocks.iter().all(|block| {
    block.error_index.is_none_or(|error_index| error_index < error_count)
}))]
#[expensive_ensures(ret.blocks.iter().all(|block| is_emitted_block_id(&block.block_id) && block.parent_block_id.as_deref().is_none_or(is_emitted_block_id)))]
pub fn recovered_generated_model_blocks_layout<Tooltip: Clone>(
    syntax: &RecoveredTextSyntax,
    source: &str,
    error_count: usize,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    options: &GentufaBlockOptions,
) -> GentufaBlocksLayout<Tooltip> {
    let mut collector = GeneratedBlockCollector::<true>::new(source, options, None, None);
    syntax.visit_in_order(&mut collector);
    finish_blocks_layout(collector, annotations, &[])
        .into_data()
        .layout
}

#[requires(true)]
#[ensures(ret.applied.len() + ret.unapplied.len() == specs.len())]
#[expensive_ensures(ret.layout.max_col >= ret.layout.blocks.iter().map(|block| block.col + block.col_span).max().unwrap_or(0))]
#[expensive_ensures(ret.layout.blocks.iter().all(|block| is_emitted_block_id(&block.block_id) && block.parent_block_id.as_deref().is_none_or(is_emitted_block_id)))]
pub fn generated_model_blocks_layout_with_compounds<Tooltip: Clone>(
    syntax: &GeneratedTextSyntax,
    source: &str,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    reference_model: Option<&ReferenceDisplayModel>,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    options: &GentufaBlockOptions,
    specs: &[GentufaCompoundSpec],
) -> GentufaCompoundLayout<Tooltip> {
    let mut collector =
        GeneratedBlockCollector::<false>::new(source, options, syntax_index, reference_model);
    syntax.visit_in_order(&mut collector);
    finish_blocks_layout(collector, annotations, specs)
}

#[requires(true)]
#[ensures(ret.applied.len() + ret.unapplied.len() == specs.len())]
#[expensive_ensures(ret.layout.max_col >= ret.layout.blocks.iter().map(|block| block.col + block.col_span).max().unwrap_or(0))]
#[expensive_ensures(ret.layout.blocks.iter().all(|block| block.error_index.is_none_or(|index| index < error_count)))]
#[expensive_ensures(ret.layout.blocks.iter().all(|block| is_emitted_block_id(&block.block_id) && block.parent_block_id.as_deref().is_none_or(is_emitted_block_id)))]
pub fn recovered_generated_model_blocks_layout_with_compounds<Tooltip: Clone>(
    syntax: &RecoveredTextSyntax,
    source: &str,
    error_count: usize,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    options: &GentufaBlockOptions,
    specs: &[GentufaCompoundSpec],
) -> GentufaCompoundLayout<Tooltip> {
    let mut collector = GeneratedBlockCollector::<true>::new(source, options, None, None);
    syntax.visit_in_order(&mut collector);
    finish_blocks_layout(collector, annotations, specs)
}

#[contract_trait]
pub(crate) trait BlocksLayoutSink {
    #[requires(true)]
    #[ensures(true)]
    fn is_tracing(&self) -> bool;

    #[requires(true)]
    #[ensures(true)]
    fn capture_bare_tree(&mut self, root: &BlockTreeNode);

    #[requires(!compound_block_id.is_empty() && member_part_ids.len() >= 2)]
    #[ensures(true)]
    #[allow(clippy::too_many_arguments)]
    fn record_applied_compound(
        &mut self,
        compound_block_id: String,
        compound_part_id: RawSyntaxNodeId,
        spec_index: usize,
        anchor_raw_id: RawSyntaxNodeId,
        inherited_field_label: Option<&'static str>,
        inherited_field_index: Option<usize>,
        member_part_ids: Vec<RawSyntaxNodeId>,
    );

    #[requires(true)]
    #[ensures(true)]
    fn record_collect_work(&mut self, node_visits: usize, leaf_visits: usize);

    #[requires(true)]
    #[ensures(true)]
    fn record_compound_rewrite_work(
        &mut self,
        flatten_node_visits: usize,
        flatten_leaf_visits: usize,
        lca_lifting_steps: usize,
        spec_member_lookups: usize,
        surviving_edge_links: usize,
        metadata_moves: usize,
    );

    #[requires(true)]
    #[ensures(true)]
    fn record_pipeline_work(
        &mut self,
        collapse_node_visits: usize,
        positioning_item_visits: usize,
        span_assignment_leaf_visits: usize,
        annotation_recipient_lookups: usize,
        metadata_comparisons: usize,
        metadata_moves: usize,
    );

    #[requires(true)]
    #[ensures(true)]
    fn emitted_leaf_parts_mut(&mut self) -> Option<&mut Vec<(String, RawSyntaxNodeId)>>;
}

#[contract_trait]
impl BlocksLayoutSink for () {
    #[inline(always)]
    fn is_tracing(&self) -> bool {
        false
    }

    #[inline(always)]
    fn capture_bare_tree(&mut self, _root: &BlockTreeNode) {}

    #[inline(always)]
    fn record_applied_compound(
        &mut self,
        _compound_block_id: String,
        _compound_part_id: RawSyntaxNodeId,
        _spec_index: usize,
        _anchor_raw_id: RawSyntaxNodeId,
        _inherited_field_label: Option<&'static str>,
        _inherited_field_index: Option<usize>,
        _member_part_ids: Vec<RawSyntaxNodeId>,
    ) {
    }

    #[inline(always)]
    fn record_collect_work(&mut self, _node_visits: usize, _leaf_visits: usize) {}

    #[inline(always)]
    fn record_compound_rewrite_work(
        &mut self,
        _flatten_node_visits: usize,
        _flatten_leaf_visits: usize,
        _lca_lifting_steps: usize,
        _spec_member_lookups: usize,
        _surviving_edge_links: usize,
        _metadata_moves: usize,
    ) {
    }

    #[inline(always)]
    fn record_pipeline_work(
        &mut self,
        _collapse_node_visits: usize,
        _positioning_item_visits: usize,
        _span_assignment_leaf_visits: usize,
        _annotation_recipient_lookups: usize,
        _metadata_comparisons: usize,
        _metadata_moves: usize,
    ) {
    }

    #[inline(always)]
    fn emitted_leaf_parts_mut(&mut self) -> Option<&mut Vec<(String, RawSyntaxNodeId)>> {
        None
    }
}

#[cfg(any(test, feature = "fixture-test-support"))]
#[contract_trait]
impl BlocksLayoutSink for Option<&mut BlocksProjectionTraceData> {
    fn is_tracing(&self) -> bool {
        self.is_some()
    }

    fn capture_bare_tree(&mut self, root: &BlockTreeNode) {
        if let Some(tr) = self.as_deref_mut() {
            capture_bare_tree_trace(root, &mut tr.bare_nodes, &mut tr.bare_leaves);
        }
    }

    fn record_applied_compound(
        &mut self,
        compound_block_id: String,
        compound_part_id: RawSyntaxNodeId,
        spec_index: usize,
        anchor_raw_id: RawSyntaxNodeId,
        inherited_field_label: Option<&'static str>,
        inherited_field_index: Option<usize>,
        member_part_ids: Vec<RawSyntaxNodeId>,
    ) {
        if let Some(tr) = self.as_deref_mut() {
            tr.applied_compounds.push(new!(AppliedCompoundTrace {
                compound_block_id,
                compound_part_id,
                spec_index,
                anchor_raw_id,
                inherited_field_label,
                inherited_field_index,
                member_part_ids,
            }));
        }
    }

    fn record_collect_work(&mut self, node_visits: usize, leaf_visits: usize) {
        if let Some(tr) = self.as_deref_mut() {
            let mut w = tr.work.into_data();
            w.collect_node_visits += node_visits;
            w.collect_leaf_visits += leaf_visits;
            tr.work = BlocksWorkCounts::from_data(w);
        }
    }

    fn record_compound_rewrite_work(
        &mut self,
        flatten_node_visits: usize,
        flatten_leaf_visits: usize,
        lca_lifting_steps: usize,
        spec_member_lookups: usize,
        surviving_edge_links: usize,
        metadata_moves: usize,
    ) {
        if let Some(tr) = self.as_deref_mut() {
            let mut w = tr.work.into_data();
            w.flatten_node_visits += flatten_node_visits;
            w.flatten_leaf_visits += flatten_leaf_visits;
            w.lca_lifting_steps += lca_lifting_steps;
            w.spec_member_lookups += spec_member_lookups;
            w.surviving_edge_links += surviving_edge_links;
            w.metadata_moves += metadata_moves;
            tr.work = BlocksWorkCounts::from_data(w);
        }
    }

    fn record_pipeline_work(
        &mut self,
        collapse_node_visits: usize,
        positioning_item_visits: usize,
        span_assignment_leaf_visits: usize,
        annotation_recipient_lookups: usize,
        metadata_comparisons: usize,
        metadata_moves: usize,
    ) {
        if let Some(tr) = self.as_deref_mut() {
            let mut w = tr.work.into_data();
            w.collapse_node_visits += collapse_node_visits;
            w.positioning_item_visits += positioning_item_visits;
            w.span_assignment_leaf_visits += span_assignment_leaf_visits;
            w.annotation_recipient_lookups += annotation_recipient_lookups;
            w.metadata_comparisons += metadata_comparisons;
            w.metadata_moves += metadata_moves;
            tr.work = BlocksWorkCounts::from_data(w);
        }
    }

    fn emitted_leaf_parts_mut(&mut self) -> Option<&mut Vec<(String, RawSyntaxNodeId)>> {
        self.as_deref_mut().map(|tr| &mut tr.emitted_leaf_parts)
    }
}

#[requires(true)]
#[ensures(ret.applied.len() + ret.unapplied.len() == specs.len())]
fn finish_blocks_layout<Tooltip: Clone, const RECOVERED: bool>(
    collector: GeneratedBlockCollector<'_, '_, '_, '_, RECOVERED>,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    specs: &[GentufaCompoundSpec],
) -> GentufaCompoundLayout<Tooltip> {
    finish_blocks_layout_with_sink(collector, annotations, specs, &mut ())
}

#[requires(true)]
#[ensures(ret.applied.len() + ret.unapplied.len() == specs.len())]
fn finish_blocks_layout_with_sink<Tooltip: Clone, const RECOVERED: bool, S: BlocksLayoutSink>(
    collector: GeneratedBlockCollector<'_, '_, '_, '_, RECOVERED>,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    specs: &[GentufaCompoundSpec],
    sink: &mut S,
) -> GentufaCompoundLayout<Tooltip> {
    let source = collector.source;
    let collect_node_visits = collector.collect_node_visits;
    let collect_leaf_visits = collector.collect_leaf_visits;
    let root = collector.finish();
    let result = finish_optional_root_blocks_layout(root, source, annotations, specs, sink);
    sink.record_collect_work(collect_node_visits, collect_leaf_visits);
    result
}

#[cfg(any(test, feature = "fixture-test-support"))]
#[requires(true)]
#[ensures(ret.applied.len() + ret.unapplied.len() == specs.len())]
pub(crate) fn finish_blocks_layout_with_trace<Tooltip: Clone, const RECOVERED: bool>(
    collector: GeneratedBlockCollector<'_, '_, '_, '_, RECOVERED>,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    specs: &[GentufaCompoundSpec],
    trace: Option<&mut BlocksProjectionTrace>,
) -> GentufaCompoundLayout<Tooltip> {
    let mut trace_data = trace.is_some().then(|| BlocksProjectionTraceData {
        bare_nodes: Vec::new(),
        bare_leaves: Vec::new(),
        applied_compounds: Vec::new(),
        emitted_leaf_parts: Vec::new(),
        work: BlocksWorkCounts::zero(),
    });
    let mut sink = trace_data.as_mut();
    let result = finish_blocks_layout_with_sink(collector, annotations, specs, &mut sink);
    if let (Some(out_trace), Some(data)) = (trace, trace_data) {
        *out_trace = BlocksProjectionTrace::from_data(data);
    }
    result
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret.0.applied.len() + ret.0.unapplied.len() == specs.len())]
pub(crate) fn finish_raw_root_blocks_layout_with_trace<Tooltip: Clone>(
    root: BlockTreeNode,
    source: &str,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    specs: &[GentufaCompoundSpec],
) -> (GentufaCompoundLayout<Tooltip>, BlocksProjectionTrace) {
    let mut trace_data = BlocksProjectionTraceData {
        bare_nodes: Vec::new(),
        bare_leaves: Vec::new(),
        applied_compounds: Vec::new(),
        emitted_leaf_parts: Vec::new(),
        work: BlocksWorkCounts::zero(),
    };
    let mut sink = Some(&mut trace_data);
    let res = finish_optional_root_blocks_layout(Some(root), source, annotations, specs, &mut sink);
    (res, BlocksProjectionTrace::from_data(trace_data))
}

#[requires(true)]
#[ensures(ret.applied.len() + ret.unapplied.len() == specs.len())]
fn finish_optional_root_blocks_layout<Tooltip: Clone, S: BlocksLayoutSink>(
    root: Option<BlockTreeNode>,
    source: &str,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    specs: &[GentufaCompoundSpec],
    sink: &mut S,
) -> GentufaCompoundLayout<Tooltip> {
    let Some(root) = root else {
        return empty_compound_layout(specs);
    };
    if sink.is_tracing() {
        sink.capture_bare_tree(&root);
    }
    let (root, applied, unapplied) = if specs.is_empty() {
        (root, Vec::new(), Vec::new())
    } else {
        rewrite_compounds(root, source, specs, sink)
    };
    let mut collapse_visits = 0usize;
    let mut meta_cmp = 0usize;
    let mut meta_mv = 0usize;
    let root = collapse_single_child_chains(root, &mut collapse_visits, &mut meta_mv);
    let root = collapse_safe_multi_child_parents(root, &mut collapse_visits);
    let root = assign_tree_depths_and_ancestors(root, &mut meta_cmp, &mut meta_mv);
    let max_depth = block_tree_max_depth(&root);
    let mut temp_blocks = Vec::new();
    let mut positioning_visits = 0usize;
    let max_col = push_positioned_blocks(
        &root,
        0,
        max_depth,
        None,
        &mut temp_blocks,
        sink.emitted_leaf_parts_mut(),
        &mut positioning_visits,
    );
    let mut span_visits = 0usize;
    let temp_blocks = assign_emitted_predecessor_spans(temp_blocks, &mut span_visits);
    let mut lookup_visits = 0usize;
    let blocks = annotate_blocks_counted(
        assign_block_colors(temp_blocks, max_depth),
        annotations,
        &mut lookup_visits,
    );
    sink.record_pipeline_work(
        collapse_visits,
        positioning_visits,
        span_visits,
        lookup_visits,
        meta_cmp,
        meta_mv,
    );
    new!(GentufaCompoundLayout {
        layout: new!(GentufaBlocksLayout {
            blocks,
            max_col,
            max_row: max_depth + 1
        }),
        applied,
        unapplied
    })
}

#[requires(true)]
#[ensures(ret.layout.blocks.is_empty() && ret.unapplied.len() == specs.len())]
fn empty_compound_layout<Tooltip>(specs: &[GentufaCompoundSpec]) -> GentufaCompoundLayout<Tooltip> {
    new!(GentufaCompoundLayout {
        layout: new!(GentufaBlocksLayout {
            blocks: Vec::new(),
            max_col: 0,
            max_row: 0
        }),
        applied: Vec::new(),
        unapplied: specs
            .iter()
            .enumerate()
            .map(|(spec_index, _)| GentufaCompoundNonApplication {
                spec_index,
                reason: GentufaCompoundNonApplicationReason::MissingOrAmbiguousMember
            })
            .collect(),
    })
}

#[requires(true)]
#[ensures(ret.is_none_or(|range| range.byte_start <= range.byte_end && range.char_start <= range.char_end))]
pub fn range_from_spans<'a, I>(spans: I) -> Option<WebSourceRange>
where
    I: IntoIterator<Item = &'a SourceSpan>,
{
    let mut iter = spans.into_iter();
    let first = iter.next()?;
    let mut byte_start = first.byte_start;
    let mut byte_end = first.byte_end;
    let mut char_start = first.char_start;
    let mut char_end = first.char_end;
    for span in iter {
        byte_start = byte_start.min(span.byte_start);
        byte_end = byte_end.max(span.byte_end);
        char_start = char_start.min(span.char_start);
        char_end = char_end.max(span.char_end);
    }
    Some(new!(WebSourceRange {
        byte_start,
        byte_end,
        char_start,
        char_end,
    }))
}

#[requires(span.byte_start <= span.byte_end)]
#[requires(span.char_start <= span.char_end)]
#[ensures(ret.byte_start == span.byte_start)]
pub fn range_from_span(span: &SourceSpan) -> WebSourceRange {
    new!(WebSourceRange {
        byte_start: span.byte_start,
        byte_end: span.byte_end,
        char_start: span.char_start,
        char_end: span.char_end,
    })
}

#[requires(true)]
#[ensures(ret.is_none_or(|range| range.byte_start <= range.byte_end && range.char_start <= range.char_end))]
fn merge_source_ranges(
    first: Option<WebSourceRange>,
    second: Option<WebSourceRange>,
) -> Option<WebSourceRange> {
    match (first, second) {
        (None, None) => None,
        (Some(range), None) | (None, Some(range)) => Some(range),
        (Some(first), Some(second)) => Some(new!(WebSourceRange {
            byte_start: first.byte_start.min(second.byte_start),
            byte_end: first.byte_end.max(second.byte_end),
            char_start: first.char_start.min(second.char_start),
            char_end: first.char_end.max(second.char_end),
        })),
    }
}

#[requires(true)]
#[ensures(ret.chars().count() >= stem.chars().count())]
pub fn math_alphanumeric_stem(stem: &str) -> String {
    let mut output = String::new();
    for ch in stem.chars() {
        push_math_alphanumeric_char(&mut output, ch);
    }
    output
}

#[requires(true)]
#[ensures(ret.len() >= text.len())]
#[expensive_ensures(ret.chars().count() == text.chars().count())]
pub fn math_sans_alphanumeric_text(text: &str) -> String {
    text.chars()
        .map(|ch| math_sans_alphanumeric_ascii_char(ch).unwrap_or(ch))
        .collect()
}

/// `text` without stress marks. Glide marks stay.
#[requires(true)]
#[ensures(ret.len() <= text.len())]
#[expensive_ensures(!ret.contains('\u{0301}'))]
fn reference_label_unstressed_text(text: &str) -> String {
    text.chars()
        .filter(|ch| *ch != '\u{0301}')
        .map(|ch| unstressed_reference_stem_char(ch).unwrap_or(ch))
        .collect()
}

#[requires(true)]
#[ensures(!ret.chars().any(is_reference_stem_combining_mark))]
pub fn reference_label_plain_text(text: &str) -> String {
    let mut output = String::with_capacity(text.len());
    for ch in text.chars() {
        if is_reference_stem_combining_mark(ch) {
            continue;
        }
        output.push(normalized_reference_stem_char(ch).unwrap_or(ch));
    }
    output
}

#[invariant(::Node(node) => !node.label.is_empty())]
#[invariant(::Leaf { field_label, .. } => field_label.is_none_or(|name| !name.is_empty()))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum BlockChildItem {
    Node(BlockTreeNode),
    Leaf {
        field_label: Option<&'static str>,
        field_index: Option<usize>,
        part: BlockLeafPart,
    },
}

impl BlockChildItem {
    #[requires(true)]
    #[ensures(ret == matches!(self.as_data(), data!(BlockChildItem::Node(_))))]
    fn is_node(&self) -> bool {
        matches!(self.as_data(), data!(BlockChildItem::Node(_)))
    }
}

#[derive(Debug, Default)]
#[invariant(true)]
struct GeneratedBlockPayload {
    items: Vec<BlockChildItem>,
    source_range: Option<WebSourceRange>,
}

impl GeneratedBlockPayload {
    #[requires(true)]
    #[ensures(true)]
    fn push_node(&mut self, node: BlockTreeNode) {
        self.source_range = merge_source_ranges(self.source_range, node.span);
        self.items.push(new!(BlockChildItem::Node(node)));
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_leaf_part(&mut self, part: BlockLeafPart) {
        if !part.role.is_elided() {
            self.source_range = merge_source_ranges(self.source_range, part.range);
        }
        self.items.push(new!(BlockChildItem::Leaf {
            field_label: None,
            field_index: None,
            part,
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn extend(&mut self, payload: GeneratedBlockPayload) {
        self.source_range = merge_source_ranges(self.source_range, payload.source_range);
        self.items.extend(payload.items);
    }
}

#[derive(Debug)]
#[invariant(true)]
struct GeneratedNodeFrame {
    id: RawSyntaxNodeId,
    label: String,
    ref_markers: Vec<ReferenceMarker>,
    payload: GeneratedBlockPayload,
}

#[derive(Debug)]
#[invariant(true)]
struct GeneratedFieldFrame {
    name: Option<&'static str>,
    index: usize,
    payload: GeneratedBlockPayload,
}

#[derive(Debug)]
#[invariant(::Node(_) => true)]
#[invariant(::Field(_) => true)]
#[invariant(::Collection(_) => true)]
#[invariant(::Chain(_) => true)]
enum GeneratedBlockFrame {
    Node(GeneratedNodeFrame),
    Field(GeneratedFieldFrame),
    Collection(GeneratedBlockPayload),
    Chain(GeneratedBlockPayload),
}

#[invariant(::Word { word, .. } => word.span().char_len() > 0)]
#[expensive_invariant(::Verbatim(verbatim) => verbatim.span.char_len() == verbatim.text.chars().count())]
#[derive(Debug, Clone, Copy)]
pub(crate) enum MorphologyBlockLeaf<'tree> {
    Word {
        word: &'tree Word,
        context: LeadingPauseContext,
    },
    Verbatim(&'tree Verbatim),
}

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
enum MorphologyBlockNode {
    Other,
    LerfuWord,
    PlainWord,
    BuLetterBasePlainWord,
}

#[invariant(fields.len() <= nodes.len(), "open morphology fields must belong to open nodes")]
#[derive(Debug, Default)]
pub(crate) struct MorphologyBlockLeafCollector<'tree> {
    leaves: Vec<MorphologyBlockLeaf<'tree>>,
    nodes: Vec<MorphologyBlockNode>,
    fields: Vec<jbotci_tree::FieldRef>,
}

impl<'tree> MorphologyBlockLeafCollector<'tree> {
    #[requires(true)]
    #[ensures(ret.nodes.is_empty() && ret.fields.is_empty() && ret.leaves.is_empty())]
    pub(crate) fn new() -> Self {
        Self::default()
    }

    #[requires(self.nodes.is_empty() && self.fields.is_empty())]
    #[ensures(ret.len() == old(self.leaves.len()))]
    pub(crate) fn finish(self) -> Vec<MorphologyBlockLeaf<'tree>> {
        self.into_data().leaves
    }
}

impl<'tree> TreeVisitor<'tree> for MorphologyBlockLeafCollector<'tree> {
    type Node = MorphologyNodeRef<'tree>;
    type Atom = jbotci_morphology::AtomRef<'tree>;

    #[requires(true)]
    #[ensures(self.nodes.len() == old(self.nodes.len()) + 1)]
    fn enter_node(&mut self, node: Self::Node) {
        let mut data = std::mem::take(self).into_data();
        let node = match node {
            MorphologyNodeRef::WordLikeLerfuWord(_) => MorphologyBlockNode::LerfuWord,
            MorphologyNodeRef::WordLikePlainWord(_)
                if matches!(data.nodes.last(), Some(MorphologyBlockNode::LerfuWord))
                    && data
                        .fields
                        .last()
                        .is_some_and(|field| field.name == Some("base")) =>
            {
                MorphologyBlockNode::BuLetterBasePlainWord
            }
            MorphologyNodeRef::WordLikePlainWord(_) => MorphologyBlockNode::PlainWord,
            MorphologyNodeRef::WordCmavo(word)
            | MorphologyNodeRef::WordGismu(word)
            | MorphologyNodeRef::WordLujvo(word)
            | MorphologyNodeRef::WordFuhivla(word)
            | MorphologyNodeRef::WordCmevla(word) => {
                let context = if matches!(
                    data.nodes.last(),
                    Some(MorphologyBlockNode::BuLetterBasePlainWord)
                ) {
                    LeadingPauseContext::BuLetterBase
                } else {
                    LeadingPauseContext::IndependentWord
                };
                data.leaves
                    .push(new!(MorphologyBlockLeaf::Word { word, context }));
                MorphologyBlockNode::Other
            }
            MorphologyNodeRef::Verbatim(verbatim) => {
                data.leaves
                    .push(new!(MorphologyBlockLeaf::Verbatim(verbatim)));
                MorphologyBlockNode::Other
            }
            _ => MorphologyBlockNode::Other,
        };
        data.nodes.push(node);
        *self = Self::from_data(data);
    }

    #[requires(self.fields.len() < self.nodes.len())]
    #[ensures(self.nodes.len() + 1 == old(self.nodes.len()))]
    fn exit_node(&mut self, _node: Self::Node) {
        let mut data = std::mem::take(self).into_data();
        data.nodes.pop();
        *self = Self::from_data(data);
    }

    #[requires(self.fields.len() < self.nodes.len())]
    #[ensures(self.fields.len() == old(self.fields.len()) + 1)]
    fn enter_field(&mut self, field: jbotci_tree::FieldRef) {
        let mut data = std::mem::take(self).into_data();
        data.fields.push(field);
        *self = Self::from_data(data);
    }

    #[requires(self.fields.last().is_some_and(|entered| *entered == field))]
    #[ensures(self.fields.len() + 1 == old(self.fields.len()))]
    fn exit_field(&mut self, field: jbotci_tree::FieldRef) {
        let mut data = std::mem::take(self).into_data();
        data.fields.pop();
        *self = Self::from_data(data);
    }
}

impl GeneratedBlockFrame {
    #[requires(true)]
    #[ensures(true)]
    fn payload_mut(&mut self) -> &mut GeneratedBlockPayload {
        match self {
            Self::Node(frame) => &mut frame.payload,
            Self::Field(frame) => &mut frame.payload,
            Self::Collection(payload) | Self::Chain(payload) => payload,
        }
    }
}

#[derive(Debug)]
#[invariant(true)]
pub(crate) struct GeneratedBlockCollector<'source, 'options, 'index, 'tree, const RECOVERED: bool> {
    source: &'source str,
    options: &'options GentufaBlockOptions,
    syntax_index: Option<&'index GeneratedSyntaxIndex<'tree>>,
    reference_model: Option<&'index ReferenceDisplayModel>,
    stack: Vec<GeneratedBlockFrame>,
    root: Option<BlockTreeNode>,
    next_id: usize,
    recovery_projection: RecoveryProjection,
    collect_node_visits: usize,
    collect_leaf_visits: usize,
}

impl<'source, 'options, 'index, 'tree, const RECOVERED: bool>
    GeneratedBlockCollector<'source, 'options, 'index, 'tree, RECOVERED>
{
    #[requires(true)]
    #[ensures(ret.source == source)]
    pub(crate) fn new(
        source: &'source str,
        options: &'options GentufaBlockOptions,
        syntax_index: Option<&'index GeneratedSyntaxIndex<'tree>>,
        reference_model: Option<&'index ReferenceDisplayModel>,
    ) -> Self {
        Self {
            source,
            options,
            syntax_index,
            reference_model,
            stack: Vec::new(),
            root: None,
            next_id: syntax_index
                .map(GeneratedSyntaxIndex::node_count)
                .unwrap_or(0),
            recovery_projection: RecoveryProjection::default(),
            collect_node_visits: 0,
            collect_leaf_visits: 0,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(self) -> Option<BlockTreeNode> {
        self.root
    }

    #[requires(true)]
    #[ensures(true)]
    fn allocate_id(&mut self) -> RawSyntaxNodeId {
        let id = RawSyntaxNodeId(self.next_id);
        self.next_id = self.next_id.saturating_add(1);
        id
    }

    #[requires(true)]
    #[ensures(true)]
    fn id_for_node(&mut self, node: GeneratedSyntaxNodeRef<'tree>) -> RawSyntaxNodeId {
        self.syntax_index
            .and_then(|index| index.id_of(node))
            .unwrap_or_else(|| self.allocate_id())
    }

    #[requires(true)]
    #[ensures(true)]
    fn reference_markers_for_id(&self, id: RawSyntaxNodeId) -> Vec<ReferenceMarker> {
        self.reference_model
            .map(|model| reference_markers_for_node(model, id))
            .unwrap_or_default()
    }

    #[requires(!label.is_empty())]
    #[ensures(self.stack.len() == old(self.stack.len()) + 1)]
    fn enter_node_frame(
        &mut self,
        id: RawSyntaxNodeId,
        label: String,
        ref_markers: Vec<ReferenceMarker>,
    ) {
        self.collect_node_visits += 1;
        self.stack
            .push(GeneratedBlockFrame::Node(GeneratedNodeFrame {
                id,
                label,
                ref_markers,
                payload: GeneratedBlockPayload::default(),
            }));
    }

    #[requires(matches!(self.stack.last(), Some(GeneratedBlockFrame::Node(_))))]
    #[ensures(self.stack.len() + 1 == old(self.stack.len()))]
    fn exit_node_frame(&mut self) {
        let Some(GeneratedBlockFrame::Node(frame)) = self.stack.pop() else {
            panic!("generated block collector exited a node without entering it");
        };
        let node = generated_block_tree_node_from_frame(frame, self.source);
        if let Some(node) = node {
            self.push_node(node);
        }
    }

    #[requires(true)]
    #[ensures(self.stack.len() == old(self.stack.len()) + 1)]
    fn enter_field_frame(&mut self, field: jbotci_tree::FieldRef) {
        self.stack
            .push(GeneratedBlockFrame::Field(GeneratedFieldFrame {
                name: field.name,
                index: field.index,
                payload: GeneratedBlockPayload::default(),
            }));
    }

    #[requires(matches!(self.stack.last(), Some(GeneratedBlockFrame::Field(_))))]
    #[ensures(self.stack.len() + 1 == old(self.stack.len()))]
    fn exit_field_frame(&mut self) {
        let Some(GeneratedBlockFrame::Field(frame)) = self.stack.pop() else {
            panic!("generated block collector exited a field without entering it");
        };
        let mut payload = frame.payload;
        let field_name = frame.name;
        let field_idx = frame.index;
        payload.items = payload
            .items
            .into_iter()
            .map(|item| match item.into_data() {
                data!(BlockChildItem::Node(child)) => {
                    let updated = if child.field_index.is_none() {
                        child.with_data(data! {
                            field_label: field_name,
                            field_index: Some(field_idx),
                        })
                    } else {
                        child
                    };
                    new!(BlockChildItem::Node(updated))
                }
                data!(BlockChildItem::Leaf {
                    field_label,
                    field_index,
                    part,
                }) => {
                    if field_index.is_none() {
                        new!(BlockChildItem::Leaf {
                            field_label: field_name,
                            field_index: Some(field_idx),
                            part,
                        })
                    } else {
                        new!(BlockChildItem::Leaf {
                            field_label,
                            field_index,
                            part,
                        })
                    }
                }
            })
            .collect();
        self.push_payload(payload);
    }

    #[requires(true)]
    #[ensures(self.stack.len() == old(self.stack.len()) + 1)]
    fn enter_sequence_frame(&mut self) {
        self.stack.push(GeneratedBlockFrame::Collection(
            GeneratedBlockPayload::default(),
        ));
    }

    #[requires(matches!(self.stack.last(), Some(GeneratedBlockFrame::Collection(_))))]
    #[ensures(self.stack.len() + 1 == old(self.stack.len()))]
    fn exit_sequence_frame(&mut self) {
        let Some(GeneratedBlockFrame::Collection(payload)) = self.stack.pop() else {
            panic!("generated block collector exited a sequence without entering it");
        };
        self.push_payload(payload);
    }

    #[requires(true)]
    #[ensures(self.stack.len() == old(self.stack.len()) + 1)]
    fn enter_chain_frame(&mut self) {
        self.stack
            .push(GeneratedBlockFrame::Chain(GeneratedBlockPayload::default()));
    }

    #[requires(matches!(self.stack.last(), Some(GeneratedBlockFrame::Chain(_))))]
    #[ensures(self.stack.len() + 1 == old(self.stack.len()))]
    fn exit_chain_frame(&mut self) {
        let Some(GeneratedBlockFrame::Chain(mut payload)) = self.stack.pop() else {
            panic!("generated block collector exited a chain without entering it");
        };
        payload.items =
            flatten_generated_chain_block_items(payload.items, self.source, &mut self.next_id);
        payload.source_range = generated_block_source_range(&payload.items);
        self.push_payload(payload);
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_payload(&mut self, payload: GeneratedBlockPayload) {
        if let Some(frame) = self.stack.last_mut() {
            frame.payload_mut().extend(payload);
            return;
        }
        if self.root.is_some() {
            assert!(
                payload.items.is_empty(),
                "generated block collector received more than one top-level payload"
            );
            return;
        }
        if payload.items.len() == 1 && payload.items[0].is_node() {
            let Some(item) = payload.items.into_iter().next() else {
                return;
            };
            if let data!(BlockChildItem::Node(node)) = item.into_data() {
                self.root = Some(node);
            }
            return;
        }
        self.root = self.synthetic_root_from_payload(payload);
    }

    #[requires(true)]
    #[ensures(true)]
    fn synthetic_root_from_payload(
        &mut self,
        payload: GeneratedBlockPayload,
    ) -> Option<BlockTreeNode> {
        if payload.items.is_empty() {
            return None;
        }
        let id = self.allocate_id();
        generated_block_tree_node_from_parts(
            id,
            None,
            None,
            vec![id],
            "GeneratedSyntaxRoot".to_owned(),
            GentufaBlockRole::Normal,
            None,
            None,
            Vec::new(),
            vec!["GeneratedSyntaxRoot".to_owned()],
            payload.items,
            self.source,
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_node(&mut self, node: BlockTreeNode) {
        if let Some(frame) = self.stack.last_mut() {
            frame.payload_mut().push_node(node);
        } else {
            self.root = Some(node);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_leaf_part(&mut self, part: BlockLeafPart) {
        self.collect_leaf_visits += 1;
        if let Some(frame) = self.stack.last_mut() {
            frame.payload_mut().push_leaf_part(part);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_token(&mut self, token: &Token) {
        self.push_with_indicators(token.as_indicators());
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_with_indicators(&mut self, value: &WithIndicators<WordLike>) {
        match value.as_data() {
            data!(WithIndicators::Plain(word_like)) => self.push_word_like(word_like),
            data!(WithIndicators::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            }) => {
                self.push_word(bahe);
                for bahe in extra_bahe {
                    self.push_word(bahe);
                }
                self.push_word_like(word_like);
            }
            data!(WithIndicators::WithIndicator {
                base,
                indicator_bahe,
                indicator,
                nai_bahe,
                nai,
            }) => {
                self.push_with_indicators(base);
                for bahe in indicator_bahe {
                    self.push_word(bahe);
                }
                self.push_word(indicator);
                for bahe in nai_bahe {
                    self.push_word(bahe);
                }
                if let Some(nai) = nai {
                    self.push_word(nai);
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_word_like(&mut self, word_like: &WordLike) {
        if let Some(word) = word_like.bare_word() {
            self.push_word(word);
            return;
        }
        let kind = if matches!(
            word_like.as_data(),
            data!(jbotci_morphology::WordLike::ZeiCompound { .. })
        ) {
            CompositeKind::Zei
        } else if matches!(
            word_like.as_data(),
            data!(jbotci_morphology::WordLike::LerfuWord { .. })
        ) {
            CompositeKind::Bu
        } else {
            CompositeKind::Quote
        };
        let group = RawSyntaxNodeId(self.next_id);
        let mut collector = MorphologyBlockLeafCollector::new();
        word_like.visit_in_order(&mut collector);
        for leaf in collector.finish() {
            match leaf.into_data() {
                data!(MorphologyBlockLeaf::Word { word, context }) => {
                    self.push_word_in_context(
                        word,
                        context,
                        Some(new!(BlockLeafOrigin::CompositeMember { group, kind })),
                    );
                }
                data!(MorphologyBlockLeaf::Verbatim(verbatim)) => self.push_verbatim(verbatim),
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_verbatim(&mut self, verbatim: &Verbatim) {
        let range = range_from_span(&verbatim.span);
        let raw_text = self
            .source
            .get(range.byte_start..range.byte_end)
            .unwrap_or(&verbatim.text)
            .to_owned();
        // Owner Ruling 2: keep empty ZOI bodies as normal zero-width Verbatim leaves!
        self.recovery_projection.separate();
        let id = self.allocate_id();
        self.push_leaf_part(new!(BlockLeafPart {
            id,
            range: Some(range),
            role: GentufaBlockRole::Normal,
            error_index: None,
            token_kind: None,
            word_key: None,
            raw_text: raw_text.clone(),
            display_text: raw_text,
            origin: new!(BlockLeafOrigin::Verbatim),
            columns: NonZeroUsize::MIN,
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_word_in_context(
        &mut self,
        word: &Word,
        context: LeadingPauseContext,
        origin: Option<BlockLeafOrigin>,
    ) {
        let span = word.span();
        let range = range_from_span(span);
        self.recovery_projection.separate();
        let id = self.allocate_id();
        self.push_leaf_part(new!(BlockLeafPart {
            id,
            range: Some(range),
            role: GentufaBlockRole::Normal,
            error_index: None,
            token_kind: Some(word.kind()),
            word_key: Some(word.key()),
            raw_text: source_text_for_range(self.source, Some(range)),
            display_text: render_word_in_context(word, self.options, context),
            origin: origin.unwrap_or_else(|| if word.kind() == WordKind::Cmavo {
                new!(BlockLeafOrigin::PlainCmavo {
                    canonical: word.canonical_phonemes()
                })
            } else {
                new!(BlockLeafOrigin::PlainOther)
            }),
            columns: NonZeroUsize::MIN,
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_word(&mut self, word: &Word) {
        self.push_word_in_context(word, LeadingPauseContext::IndependentWord, None);
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_elided_terminator(&mut self, field: jbotci_tree::FieldRef) {
        if !self.options.show_elided {
            return;
        }
        let Some(supplied) = supplied_terminator(field) else {
            return;
        };
        self.recovery_projection.separate();
        let id = self.allocate_id();
        self.push_leaf_part(new!(BlockLeafPart {
            id,
            range: None,
            role: GentufaBlockRole::Elided,
            error_index: None,
            token_kind: Some(WordKind::Cmavo),
            word_key: Some(supplied.key.clone()),
            raw_text: String::new(),
            display_text: supplied.text(self.options.orthography, self.options.phonemes),
            origin: new!(BlockLeafOrigin::Elided),
            columns: NonZeroUsize::MIN,
        }));
    }

    #[requires(item.recovery_error_index().is_some())]
    #[ensures(true)]
    fn push_recovered_error<E: RecoveryItemState>(&mut self, item: &E) {
        if !self.recovery_projection.include(item) {
            return;
        }
        let mut spans = Vec::new();
        item.visit_source_spans(&mut |span| spans.push(span.clone()));
        let Some(range) = range_from_spans(&spans) else {
            panic!("syntax recovery items must carry a source position");
        };
        let error_index = item
            .recovery_error_index()
            .expect("the recovery-item contract requires a diagnostic index");
        let raw_text = source_text_for_range(self.source, Some(range));
        let id = self.allocate_id();
        self.push_leaf_part(new!(BlockLeafPart {
            id,
            range: Some(range),
            role: GentufaBlockRole::Error,
            error_index: Some(error_index),
            token_kind: None,
            word_key: None,
            raw_text: raw_text.clone(),
            display_text: raw_text,
            origin: new!(BlockLeafOrigin::Error),
            columns: NonZeroUsize::MIN,
        }));
    }
}

impl<'tree> TreeVisitor<'tree> for GeneratedBlockCollector<'_, '_, '_, 'tree, false> {
    type Node = GeneratedSyntaxNodeRef<'tree>;
    type Atom = GeneratedSyntaxAtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        let id = self.id_for_node(node);
        let ref_markers = self.reference_markers_for_id(id);
        self.enter_node_frame(
            id,
            syntax_constructor_name(node.constructor_name()).to_owned(),
            ref_markers,
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        self.exit_node_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: jbotci_tree::FieldRef) {
        self.enter_field_frame(field);
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: jbotci_tree::FieldRef) {
        self.exit_field_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.enter_sequence_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        self.exit_sequence_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_chain(&mut self) {
        self.enter_chain_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_chain(&mut self) {
        self.exit_chain_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        match atom {
            GeneratedSyntaxAtomRef::Token(token) => self.push_token(token),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: jbotci_tree::FieldRef) {
        self.push_elided_terminator(field);
    }
}

impl<'tree> TreeVisitor<'tree> for GeneratedBlockCollector<'_, '_, '_, 'tree, true> {
    type Node = RecoveredSyntaxNodeRef<'tree>;
    type Atom = RecoveredSyntaxAtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        let id = self.allocate_id();
        self.enter_node_frame(
            id,
            syntax_constructor_name(node.constructor_name()).to_owned(),
            Vec::new(),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        self.exit_node_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_field(&mut self, field: jbotci_tree::FieldRef) {
        self.enter_field_frame(field);
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_field(&mut self, _field: jbotci_tree::FieldRef) {
        self.exit_field_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sequence(&mut self) {
        self.enter_sequence_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_sequence(&mut self) {
        self.exit_sequence_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_chain(&mut self) {
        self.enter_chain_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_chain(&mut self) {
        self.exit_chain_frame();
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        match atom {
            RecoveredSyntaxAtomRef::Token(token) => self.push_token(token),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: jbotci_tree::FieldRef) {
        self.push_elided_terminator(field);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.push_recovered_error(item);
    }
}

#[requires(!frame.label.is_empty())]
#[ensures(true)]
fn generated_block_tree_node_from_frame(
    frame: GeneratedNodeFrame,
    source: &str,
) -> Option<BlockTreeNode> {
    let GeneratedNodeFrame {
        id,
        label,
        ref_markers,
        payload,
    } = frame;
    generated_block_tree_node_from_parts(
        id,
        None,
        None,
        vec![id],
        label.clone(),
        GentufaBlockRole::Normal,
        None,
        None,
        ref_markers,
        vec![label],
        payload.items,
        source,
    )
}

#[requires(!label.is_empty())]
#[ensures(true)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn generated_block_tree_node_from_parts(
    id: RawSyntaxNodeId,
    field_label: Option<&'static str>,
    field_index: Option<usize>,
    node_ids: Vec<RawSyntaxNodeId>,
    label: String,
    role: GentufaBlockRole,
    error_index: Option<usize>,
    token_kind: Option<WordKind>,
    ref_markers: Vec<ReferenceMarker>,
    node_types: Vec<String>,
    items: Vec<BlockChildItem>,
    source: &str,
) -> Option<BlockTreeNode> {
    generated_block_tree_node_from_bags(
        id,
        field_label,
        field_index,
        MetadataBag::from_vec(node_ids),
        label,
        role,
        error_index,
        token_kind,
        MetadataBag::from_vec(ref_markers),
        MetadataBag::from_vec(node_types),
        items,
        source,
    )
}

#[requires(!label.is_empty())]
#[ensures(true)]
#[allow(clippy::too_many_arguments)]
pub(crate) fn generated_block_tree_node_from_bags(
    id: RawSyntaxNodeId,
    field_label: Option<&'static str>,
    field_index: Option<usize>,
    node_ids: MetadataBag<RawSyntaxNodeId>,
    label: String,
    role: GentufaBlockRole,
    error_index: Option<usize>,
    token_kind: Option<WordKind>,
    ref_markers: MetadataBag<ReferenceMarker>,
    node_types: MetadataBag<String>,
    items: Vec<BlockChildItem>,
    source: &str,
) -> Option<BlockTreeNode> {
    if items.is_empty() {
        return None;
    }
    let span = generated_block_source_range(&items);
    let summary = generated_block_leaf_summary(&items);
    let leaf_word = summary.leaf_word.map(str::to_owned);
    let leaf_token_kind = summary.token_kind;
    Some(new!(BlockTreeNode {
        keep_structural_host: false,
        id,
        field_label,
        field_index,
        node_ids,
        label,
        role,
        error_index,
        token_kind: leaf_token_kind.or(token_kind),
        ref_markers,
        span,
        items,
        node_types,
        ancestors: Vec::new(),
        depth: 0,
        raw_text: source_text_for_range(source, span),
        leaf_word,
    }))
}

#[invariant(leaf_word.as_ref().is_none_or(|word| !word.is_empty()))]
struct BlockLeafSummary<'part> {
    leaf_word: Option<&'part str>,
    token_kind: Option<WordKind>,
}

/// Construction and compound removal must classify the same surviving parts as leaves.
#[requires(true)]
#[ensures(true)]
fn generated_block_leaf_summary(items: &[BlockChildItem]) -> BlockLeafSummary<'_> {
    let part = match items {
        [item] => match item.as_data() {
            data!(BlockChildItem::Leaf { part, .. }) => Some(part),
            data!(BlockChildItem::Node(_)) => None,
        },
        _ => None,
    };
    new!(BlockLeafSummary {
        leaf_word: part
            .filter(|part| !part.display_text.is_empty())
            .map(|part| part.display_text.as_str()),
        token_kind: part.and_then(|part| part.token_kind),
    })
}

#[requires(true)]
#[ensures(true)]
fn generated_block_source_range(items: &[BlockChildItem]) -> Option<WebSourceRange> {
    let mut range = None;
    for item in items {
        match item.as_data() {
            data!(BlockChildItem::Node(child)) => {
                range = merge_source_ranges(range, child.span);
            }
            data!(BlockChildItem::Leaf { part, .. }) => {
                if !part.role.is_elided() {
                    range = merge_source_ranges(range, part.range);
                }
            }
        }
    }
    range
}

#[requires(true)]
#[ensures(true)]
fn flatten_generated_chain_block_items(
    items: Vec<BlockChildItem>,
    source: &str,
    next_id: &mut usize,
) -> Vec<BlockChildItem> {
    let mut out = Vec::with_capacity(items.len());
    for item in items {
        match item.into_data() {
            data!(BlockChildItem::Node(node)) => {
                for fragment in split_generated_chain_link_block_node(node, source, next_id) {
                    out.push(new!(BlockChildItem::Node(fragment)));
                }
            }
            data!(BlockChildItem::Leaf {
                field_label,
                field_index,
                part,
            }) => {
                out.push(new!(BlockChildItem::Leaf {
                    field_label,
                    field_index,
                    part,
                }));
            }
        }
    }
    out
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn split_generated_chain_link_block_node(
    node: BlockTreeNode,
    source: &str,
    next_id: &mut usize,
) -> Vec<BlockTreeNode> {
    let Some(element_label) = generated_chain_link_element_field(&node.label) else {
        return vec![node];
    };
    let Some(element_index) = node.items.iter().position(|item| match item.as_data() {
        data!(BlockChildItem::Node(child)) => child.field_label == Some(element_label),
        data!(BlockChildItem::Leaf { .. }) => false,
    }) else {
        return vec![node];
    };
    let node_data = node.into_data();
    let mut original = new!(GeneratedChainLinkFragmentSource {
        id: node_data.id,
        field_label: node_data.field_label,
        field_index: node_data.field_index,
        node_ids: node_data.node_ids,
        label: node_data.label,
        role: node_data.role,
        error_index: node_data.error_index,
        token_kind: node_data.token_kind,
        ref_markers: node_data.ref_markers,
        node_types: node_data.node_types,
    });

    let mut prefix_items = Vec::new();
    let mut suffix_items = Vec::new();
    let mut element = None;
    for (index, item) in node_data.items.into_iter().enumerate() {
        if index == element_index {
            let data!(BlockChildItem::Node(child)) = item.into_data() else {
                unreachable!("element_index matched a child node");
            };
            element = Some(child);
        } else if index < element_index {
            prefix_items.push(item);
        } else {
            suffix_items.push(item);
        }
    }

    let element = element.expect("element index came from items");
    let mut fragments = Vec::new();
    let mut original_identity_available = true;
    if let Some(prefix) = generated_chain_link_fragment_node(
        &mut original,
        next_id,
        &mut original_identity_available,
        prefix_items,
        source,
    ) {
        fragments.push(prefix);
    }
    fragments.push(element);
    if let Some(suffix) = generated_chain_link_fragment_node(
        &mut original,
        next_id,
        &mut original_identity_available,
        suffix_items,
        source,
    ) {
        fragments.push(suffix);
    }
    fragments
}

#[invariant(!label.is_empty(), "chain link source label must not be empty")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct GeneratedChainLinkFragmentSource {
    id: RawSyntaxNodeId,
    field_label: Option<&'static str>,
    field_index: Option<usize>,
    node_ids: MetadataBag<RawSyntaxNodeId>,
    label: String,
    role: GentufaBlockRole,
    error_index: Option<usize>,
    token_kind: Option<WordKind>,
    ref_markers: MetadataBag<ReferenceMarker>,
    node_types: MetadataBag<String>,
}

#[requires(true)]
#[ensures(true)]
fn generated_chain_link_fragment_node(
    original: &mut GeneratedChainLinkFragmentSource,
    next_id: &mut usize,
    original_identity_available: &mut bool,
    items: Vec<BlockChildItem>,
    source: &str,
) -> Option<BlockTreeNode> {
    if items.is_empty() {
        return None;
    }
    let node_types = original.node_types.clone();
    let (id, node_ids, ref_markers) = if *original_identity_available {
        *original_identity_available = false;
        let mut orig_data = std::mem::replace(
            original,
            new!(GeneratedChainLinkFragmentSource {
                id: RawSyntaxNodeId(0),
                field_label: None,
                field_index: None,
                node_ids: MetadataBag::empty(),
                label: "_".to_owned(),
                role: GentufaBlockRole::Normal,
                error_index: None,
                token_kind: None,
                ref_markers: MetadataBag::empty(),
                node_types: MetadataBag::empty(),
            }),
        )
        .into_data();
        let id = orig_data.id;
        let node_ids = std::mem::replace(&mut orig_data.node_ids, MetadataBag::empty());
        let ref_markers = std::mem::replace(&mut orig_data.ref_markers, MetadataBag::empty());
        *original = GeneratedChainLinkFragmentSource::from_data(orig_data);
        (id, node_ids, ref_markers)
    } else {
        let id = allocate_generated_block_id(next_id);
        (id, MetadataBag::single(id), MetadataBag::empty())
    };
    generated_block_tree_node_from_bags(
        id,
        original.field_label,
        original.field_index,
        node_ids,
        original.label.clone(),
        original.role,
        original.error_index,
        original.token_kind,
        ref_markers,
        node_types,
        items,
        source,
    )
}

#[requires(true)]
#[ensures(true)]
fn allocate_generated_block_id(next_id: &mut usize) -> RawSyntaxNodeId {
    let id = RawSyntaxNodeId(*next_id);
    *next_id = (*next_id).saturating_add(1);
    id
}

#[requires(true)]
#[ensures(true)]
fn generated_chain_link_element_field(constructor: &str) -> Option<&'static str> {
    generated_model::GENERATED_MODEL_CHAIN_LINK_TREE_ELEMENT_FIELDS
        .iter()
        .find_map(|(link_constructor, element_label)| {
            (*link_constructor == constructor).then_some(*element_label)
        })
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MetadataChunk<T> {
    items: Vec<T>,
    children: Vec<MetadataChunk<T>>,
}

impl<T> Drop for MetadataChunk<T> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        if self.children.is_empty() {
            return;
        }
        let mut stack = std::mem::take(&mut self.children);
        while let Some(mut child) = stack.pop() {
            stack.append(&mut child.children);
        }
    }
}

/// $O(1)$-catenable accumulator for block metadata (`node_ids`, `node_types`, `ref_markers`).
///
/// Emptied-donor transfers (`DonorTouch::Single` / `DonorTouch::Multiple`) and single-child
/// chain collapses (`merge_parent_into_child`) link chunk trees in $O(1)$ without scanning or
/// cloning accumulated elements. Once all collapses finish and every surviving `BlockTreeNode`
/// is a final owner, `finalize_unique` flattens and deduplicates each owner's bag in one linear
/// left-to-right pass.
#[invariant(!head.is_empty() || tail.is_empty(), "empty metadata head implies empty tail")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MetadataBag<T> {
    head: Vec<T>,
    tail: Vec<MetadataChunk<T>>,
}

impl<T> Default for MetadataBag<T> {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    fn default() -> Self {
        Self::empty()
    }
}

impl<T> MetadataBag<T> {
    #[requires(true)]
    #[ensures(ret.is_empty() && ret.is_finalized())]
    pub(crate) fn empty() -> Self {
        new!(MetadataBag {
            head: Vec::new(),
            tail: Vec::new(),
        })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty() && ret.is_finalized())]
    pub(crate) fn single(item: T) -> Self {
        new!(MetadataBag {
            head: vec![item],
            tail: Vec::new(),
        })
    }

    #[requires(true)]
    #[ensures(ret.is_finalized())]
    pub(crate) fn from_vec(items: Vec<T>) -> Self {
        new!(MetadataBag {
            head: items,
            tail: Vec::new(),
        })
    }

    #[requires(true)]
    #[ensures(ret == self.head.is_empty())]
    pub(crate) fn is_empty(&self) -> bool {
        self.head.is_empty()
    }

    #[requires(true)]
    #[ensures(ret == self.tail.is_empty())]
    pub(crate) fn is_finalized(&self) -> bool {
        self.tail.is_empty()
    }

    #[requires(true)]
    #[ensures(ret.is_none() == self.is_empty())]
    pub(crate) fn first(&self) -> Option<&T> {
        self.head.first()
    }

    #[requires(self.is_finalized())]
    #[ensures(ret.len() == self.head.len())]
    pub(crate) fn as_finalized_slice(&self) -> &[T] {
        &self.head
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(!self.is_empty())]
    pub(crate) fn push(&mut self, item: T) {
        let mut data = std::mem::replace(self, Self::empty()).into_data();
        if data.tail.is_empty() {
            data.head.push(item);
        } else {
            data.tail.push(MetadataChunk {
                items: vec![item],
                children: Vec::new(),
            });
        }
        *self = Self::from_data(data);
    }

    #[requires(true)]
    #[ensures(old(self.is_empty()) && old(other.is_empty()) || !self.is_empty())]
    pub(crate) fn append(&mut self, other: Self, moves: &mut usize) {
        if other.is_empty() {
            return;
        }
        if self.is_empty() {
            *self = other;
            *moves += 1;
            return;
        }
        let other_data = other.into_data();
        let mut self_data = std::mem::replace(self, Self::empty()).into_data();
        self_data.tail.push(MetadataChunk {
            items: other_data.head,
            children: other_data.tail,
        });
        *self = Self::from_data(self_data);
        *moves += 1;
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn contains(&self, target: &T) -> bool
    where
        T: PartialEq,
    {
        if self.head.contains(target) {
            return true;
        }
        let mut stack: Vec<&MetadataChunk<T>> = self.tail.iter().collect();
        while let Some(chunk) = stack.pop() {
            if chunk.items.contains(target) {
                return true;
            }
            for child in &chunk.children {
                stack.push(child);
            }
        }
        false
    }

    #[requires(true)]
    #[ensures(self.is_finalized())]
    #[ensures(old(self.is_empty()) == self.is_empty())]
    pub(crate) fn finalize_unique(&mut self, comparisons: &mut usize, moves: &mut usize)
    where
        T: Eq + Hash,
    {
        let data = std::mem::replace(self, Self::empty()).into_data();
        if data.tail.is_empty() && data.head.len() <= 1 {
            *self = Self::from_data(data);
            return;
        }

        let mut out: Vec<T> = Vec::new();
        let mut buckets: HashMap<u64, Vec<usize>> = HashMap::new();
        let mut push_unique = |item: T| {
            *moves += 1;
            let mut hasher = DefaultHasher::new();
            item.hash(&mut hasher);
            let h = hasher.finish();
            *comparisons += 1;
            let bucket = buckets.entry(h).or_default();
            for &existing_idx in bucket.iter() {
                *comparisons += 1;
                if out[existing_idx] == item {
                    return;
                }
            }
            bucket.push(out.len());
            out.push(item);
        };

        for item in data.head {
            push_unique(item);
        }
        let mut stack = data.tail;
        stack.reverse();
        while let Some(mut chunk) = stack.pop() {
            for item in chunk.items.drain(..) {
                push_unique(item);
            }
            for child in chunk.children.drain(..).rev() {
                stack.push(child);
            }
        }
        *self = Self::from_vec(out);
    }
}

#[invariant(!node_ids.is_empty(), "block tree nodes must carry at least one syntax id")]
#[invariant(!*keep_structural_host || !items.is_empty(), "shared compound identity needs a surviving structural host")]
#[invariant(!label.is_empty(), "block tree nodes must have a display label")]
#[invariant(
    field_label.as_ref().is_none_or(|label| !label.is_empty()),
    "field labels must not be empty when present"
)]
#[invariant(
    role.is_error() == error_index.is_some(),
    "error block tree nodes must carry exactly one diagnostic index"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockTreeNode {
    id: RawSyntaxNodeId,
    field_label: Option<&'static str>,
    field_index: Option<usize>,
    node_ids: MetadataBag<RawSyntaxNodeId>,
    label: String,
    role: GentufaBlockRole,
    error_index: Option<usize>,
    token_kind: Option<WordKind>,
    ref_markers: MetadataBag<ReferenceMarker>,
    span: Option<WebSourceRange>,
    items: Vec<BlockChildItem>,
    node_types: MetadataBag<String>,
    ancestors: Vec<String>,
    depth: usize,
    raw_text: String,
    leaf_word: Option<String>,
    keep_structural_host: bool,
}

#[invariant(
    role.is_error()
        || !display_text.is_empty()
        || (matches!(origin.as_data(), data!(BlockLeafOrigin::Verbatim))
            && range.is_some_and(|r| r.byte_start == r.byte_end && r.char_start == r.char_end)),
    "non-error leaf parts must have display text unless they are empty verbatim quotes"
)]
#[invariant(
    role.is_elided()
        || role.is_error()
        || !raw_text.is_empty()
        || (matches!(origin.as_data(), data!(BlockLeafOrigin::Verbatim))
            && range.is_some_and(|r| r.byte_start == r.byte_end && r.char_start == r.char_end)),
    "ordinary leaf parts must have source text unless they are empty verbatim quotes"
)]
#[invariant(
    role.is_elided() || range.is_some(),
    "non-elided leaf parts must carry an intrinsic source range"
)]
#[invariant(
    role.is_error() == error_index.is_some(),
    "error leaf parts must carry exactly one diagnostic index"
)]
#[invariant(
    !role.is_error()
        || !raw_text.is_empty()
        || range.is_some_and(|r| r.byte_start == r.byte_end && r.char_start == r.char_end),
    "empty error markers must have zero-width source ranges"
)]
#[invariant(role.is_error() == matches!(origin.as_data(), data!(BlockLeafOrigin::Error)))]
#[invariant(role.is_elided() == matches!(origin.as_data(), data!(BlockLeafOrigin::Elided)))]
#[invariant(match origin.as_data() {data!(BlockLeafOrigin::Compound {..}) => columns.get() >= 2, _ => columns.get() == 1})]
#[invariant(word_key.as_ref().is_none_or(|key| !role.is_error() && *token_kind == Some(key.kind)))]
#[invariant(
    !role.is_elided() || word_key.as_ref().is_some_and(|key| key.kind == WordKind::Cmavo),
    "an elided leaf part must carry the identity of its supplied cmavo"
)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct BlockLeafPart {
    id: RawSyntaxNodeId,
    range: Option<WebSourceRange>,
    role: GentufaBlockRole,
    error_index: Option<usize>,
    token_kind: Option<WordKind>,
    word_key: Option<WordKey>,
    raw_text: String,
    display_text: String,
    origin: BlockLeafOrigin,
    columns: NonZeroUsize,
}

/// A positioned block with the typed ids the colouring pass groups by; the
/// block itself already names its parent.
#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct BlockTemp<Tooltip> {
    id: RawSyntaxNodeId,
    child_ids: Vec<RawSyntaxNodeId>,
    block: GentufaBlock<Tooltip>,
}

/// The block id every emitted block and parent reference uses for a node.
/// Downstream `jbotci-web-core::block_id_number` requires `"n<usize>"`.
#[requires(true)]
#[ensures(ret.strip_prefix('n').and_then(|suffix| suffix.parse::<usize>().ok()) == Some(id.0))]
fn block_id_for(id: RawSyntaxNodeId) -> String {
    format!("n{}", id.0)
}

#[invariant(true)]
struct BlockCollapseFrame {
    // Items live in the sibling accumulators while the frame is open, so
    // revalidate the complete node only after all of them have been restored.
    node: BlockTreeNodeData,
    remaining_items: Vec<BlockChildItem>,
    collapsed_items: Vec<BlockChildItem>,
}

#[requires(true)]
#[ensures(true)]
fn collapse_single_child_chains(
    node: BlockTreeNode,
    visits: &mut usize,
    metadata_moves: &mut usize,
) -> BlockTreeNode {
    let mut frames = Vec::new();
    let mut next = Some(node);
    let mut completed = None;
    loop {
        if let Some(node) = next.take() {
            *visits += 1;
            let mut node_data = node.into_data();
            let mut remaining_items = std::mem::take(&mut node_data.items);
            remaining_items.reverse();
            frames.push(BlockCollapseFrame {
                node: node_data,
                remaining_items,
                collapsed_items: Vec::new(),
            });
            continue;
        }

        if let Some(node) = completed.take() {
            if let Some(mut parent) = frames.pop() {
                parent
                    .collapsed_items
                    .push(new!(BlockChildItem::Node(node)));
                frames.push(parent);
            } else {
                return node;
            }
        }

        let Some(mut frame) = frames.pop() else {
            panic!("block collapse traversal lost its root frame");
        };
        if let Some(item) = frame.remaining_items.pop() {
            match item.into_data() {
                data!(BlockChildItem::Node(child)) => {
                    frames.push(frame);
                    next = Some(child);
                }
                data!(BlockChildItem::Leaf {
                    field_label,
                    field_index,
                    part,
                }) => {
                    frame.collapsed_items.push(new!(BlockChildItem::Leaf {
                        field_label,
                        field_index,
                        part,
                    }));
                    frames.push(frame);
                }
            }
            continue;
        }

        let mut node_data = frame.node;
        node_data.items = frame.collapsed_items;
        completed = Some(collapse_single_child_node(
            BlockTreeNode::from_data(node_data),
            metadata_moves,
        ));
    }
}

#[requires(true)]
#[ensures(true)]
fn collapse_single_child_node(
    mut node: BlockTreeNode,
    metadata_moves: &mut usize,
) -> BlockTreeNode {
    if !node.keep_structural_host && node.items.len() == 1 && node.items[0].is_node() {
        let mut node_data = node.into_data();
        let item = node_data.items.pop().expect("one child item checked above");
        let data!(BlockChildItem::Node(child)) = item.into_data() else {
            unreachable!("checked is_node above");
        };
        node = BlockTreeNode::from_data(node_data);
        if can_collapse_single_child(&node, &child) {
            return merge_parent_into_child(node, child, metadata_moves);
        }
        let mut node_data = node.into_data();
        node_data.items.push(new!(BlockChildItem::Node(child)));
        node = BlockTreeNode::from_data(node_data);
    }
    node
}

#[requires(true)]
#[ensures(true)]
fn can_collapse_single_child(parent: &BlockTreeNode, child: &BlockTreeNode) -> bool {
    !parent.keep_structural_host
        && parent.leaf_word.is_none()
        && parent.token_kind.is_none()
        && spans_compatible(parent.span, child.span)
}

#[requires(true)]
#[ensures(true)]
fn spans_compatible(parent: Option<WebSourceRange>, child: Option<WebSourceRange>) -> bool {
    match (parent, child) {
        (None, _) => true,
        (Some(_), None) => false,
        (Some(parent), Some(child)) => parent == child,
    }
}

#[requires(true)]
#[ensures(true)]
fn merge_parent_into_child(
    parent: BlockTreeNode,
    child: BlockTreeNode,
    metadata_moves: &mut usize,
) -> BlockTreeNode {
    let parent = parent.into_data();
    let mut child = child.into_data();
    let mut node_ids = parent.node_ids;
    node_ids.append(child.node_ids, metadata_moves);
    let mut node_types = parent.node_types;
    node_types.append(child.node_types, metadata_moves);
    let mut ref_markers = parent.ref_markers;
    ref_markers.append(child.ref_markers, metadata_moves);
    child.node_ids = node_ids;
    child.node_types = node_types;
    child.ref_markers = ref_markers;
    child.span = child.span.or(parent.span);
    if child.items.is_empty() {
        child.items = parent.items;
    }
    if child.raw_text.is_empty() {
        child.raw_text = parent.raw_text;
    }
    child.leaf_word = child.leaf_word.or(parent.leaf_word);
    child.token_kind = child.token_kind.or(parent.token_kind);
    if child.role.is_normal() {
        child.role = parent.role;
        child.error_index = parent.error_index;
    }
    BlockTreeNode::from_data(child)
}

#[requires(true)]
#[ensures(true)]
fn collapse_safe_multi_child_parents(node: BlockTreeNode, visits: &mut usize) -> BlockTreeNode {
    let mut frames = Vec::new();
    let mut next = Some(node);
    let mut completed = None;
    loop {
        if let Some(node) = next.take() {
            *visits += 1;
            let mut node_data = node.into_data();
            let mut remaining_items = std::mem::take(&mut node_data.items);
            remaining_items.reverse();
            frames.push(BlockCollapseFrame {
                node: node_data,
                remaining_items,
                collapsed_items: Vec::new(),
            });
            continue;
        }

        if let Some(child) = completed.take() {
            if let Some(mut parent) = frames.pop() {
                parent
                    .collapsed_items
                    .push(new!(BlockChildItem::Node(child)));
                frames.push(parent);
            } else {
                return child;
            }
        }

        let Some(mut frame) = frames.pop() else {
            panic!("safe multi-child collapse lost its root frame");
        };
        if let Some(item) = frame.remaining_items.pop() {
            match item.into_data() {
                data!(BlockChildItem::Node(child)) => {
                    if should_collapse_safe_multi_child_parent(&child) {
                        *visits += 1;
                        let child_items = child.into_data().items;
                        frame.remaining_items.extend(child_items.into_iter().rev());
                        frames.push(frame);
                    } else {
                        frames.push(frame);
                        next = Some(child);
                    }
                }
                data!(BlockChildItem::Leaf {
                    field_label,
                    field_index,
                    part,
                }) => {
                    frame.collapsed_items.push(new!(BlockChildItem::Leaf {
                        field_label,
                        field_index,
                        part,
                    }));
                    frames.push(frame);
                }
            }
            continue;
        }

        let mut node_data = frame.node;
        node_data.items = frame.collapsed_items;
        completed = Some(BlockTreeNode::from_data(node_data));
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn should_collapse_safe_multi_child_parent(node: &BlockTreeNode) -> bool {
    !node.keep_structural_host
        && node.items.len() > 1
        && node.items.iter().all(BlockChildItem::is_node)
        && node.node_types.first().is_some_and(|node_type| {
            matches!(
                node_type.as_str(),
                "BridiTail" | "AfterthoughtBridiTail" | "BoGroupedBridiTail" | "Selbri"
            )
        })
        && node.ref_markers.is_empty()
}

#[requires(true)]
#[ensures(ret.depth == 0)]
fn assign_tree_depths_and_ancestors(
    root: BlockTreeNode,
    metadata_comparisons: &mut usize,
    metadata_moves: &mut usize,
) -> BlockTreeNode {
    let mut frames: Vec<(usize, BlockCollapseFrame)> = Vec::new();
    let mut ancestors: Vec<String> = Vec::new();
    let mut next = Some((root, 0usize));
    let mut completed: Option<BlockTreeNode> = None;
    loop {
        if let Some((node, depth)) = next.take() {
            let mut node_data = node.into_data();
            node_data
                .node_ids
                .finalize_unique(metadata_comparisons, metadata_moves);
            node_data
                .node_types
                .finalize_unique(metadata_comparisons, metadata_moves);
            node_data
                .ref_markers
                .finalize_unique(metadata_comparisons, metadata_moves);
            node_data.depth = depth;
            node_data.ancestors = ancestors.clone();
            ancestors.push(node_data.label.clone());
            let mut remaining_items = std::mem::take(&mut node_data.items);
            remaining_items.reverse();
            frames.push((
                depth,
                BlockCollapseFrame {
                    node: node_data,
                    remaining_items,
                    collapsed_items: Vec::new(),
                },
            ));
            continue;
        }

        if let Some(done_child) = completed.take() {
            if let Some((parent_depth, mut parent)) = frames.pop() {
                parent
                    .collapsed_items
                    .push(new!(BlockChildItem::Node(done_child)));
                frames.push((parent_depth, parent));
            } else {
                return done_child;
            }
        }

        let Some((depth, mut frame)) = frames.pop() else {
            panic!("depth assignment lost its root frame");
        };
        if let Some(item) = frame.remaining_items.pop() {
            match item.into_data() {
                data!(BlockChildItem::Node(child)) => {
                    frames.push((depth, frame));
                    next = Some((child, depth + 1));
                }
                data!(BlockChildItem::Leaf {
                    field_label,
                    field_index,
                    part,
                }) => {
                    frame.collapsed_items.push(new!(BlockChildItem::Leaf {
                        field_label,
                        field_index,
                        part,
                    }));
                    frames.push((depth, frame));
                }
            }
            continue;
        }

        ancestors.pop();
        let mut node_data = frame.node;
        node_data.items = frame.collapsed_items;
        completed = Some(BlockTreeNode::from_data(node_data));
    }
}

#[requires(true)]
#[ensures(true)]
fn is_single_inline_leaf(node: &BlockTreeNode) -> bool {
    !node.keep_structural_host
        && matches!(
            node.items.as_slice(),
            [item] if matches!(item.as_data(), data!(BlockChildItem::Leaf { .. }))
        )
}

#[requires(true)]
#[ensures(ret >= root.depth)]
fn block_tree_max_depth(root: &BlockTreeNode) -> usize {
    let mut best = root.depth;
    let mut stack = vec![root];
    while let Some(node) = stack.pop() {
        best = best.max(node.depth);
        if is_single_inline_leaf(node) {
            continue;
        }
        for item in &node.items {
            match item.as_data() {
                data!(BlockChildItem::Node(child)) => stack.push(child),
                data!(BlockChildItem::Leaf { .. }) => {
                    best = best.max(node.depth + 1);
                }
            }
        }
    }
    best
}

#[invariant(*max_depth < (usize::MAX / 2))]
struct PositionContainerFrame<'a> {
    node: &'a BlockTreeNode,
    parent_id: Option<RawSyntaxNodeId>,
    start_col: usize,
    child_ids: Vec<RawSyntaxNodeId>,
    remaining: std::slice::Iter<'a, BlockChildItem>,
    max_depth: usize,
}

#[requires(true)]
#[ensures(ret >= start_col)]
fn push_positioned_blocks<Tooltip>(
    root: &BlockTreeNode,
    start_col: usize,
    max_depth: usize,
    root_parent_id: Option<RawSyntaxNodeId>,
    blocks: &mut Vec<BlockTemp<Tooltip>>,
    mut emitted_leaf_parts: Option<&mut Vec<(String, RawSyntaxNodeId)>>,
    item_visits: &mut usize,
) -> usize {
    let mut next_col = start_col;
    let mut pending_enter: Option<(&BlockTreeNode, Option<RawSyntaxNodeId>)> =
        Some((root, root_parent_id));
    let mut stack: Vec<PositionContainerFrame<'_>> = Vec::new();

    loop {
        if let Some((node, parent_id)) = pending_enter.take() {
            *item_visits += 1;
            if is_single_inline_leaf(node) {
                next_col = push_single_inline_leaf_block(
                    node,
                    next_col,
                    max_depth,
                    parent_id,
                    blocks,
                    emitted_leaf_parts.as_deref_mut(),
                );
            } else {
                stack.push(new!(PositionContainerFrame {
                    node,
                    parent_id,
                    start_col: next_col,
                    child_ids: Vec::with_capacity(node.items.len()),
                    remaining: node.items.iter(),
                    max_depth,
                }));
            }
            continue;
        }

        let Some(frame_wrapper) = stack.pop() else {
            break;
        };
        let mut frame = frame_wrapper.into_data();
        if let Some(item) = frame.remaining.next() {
            match item.as_data() {
                data!(BlockChildItem::Node(child)) => {
                    let parent_node_id = frame.node.id;
                    frame.child_ids.push(child.id);
                    stack.push(PositionContainerFrame::from_data(frame));
                    pending_enter = Some((child, Some(parent_node_id)));
                }
                data!(BlockChildItem::Leaf { part, .. }) => {
                    *item_visits += 1;
                    frame.child_ids.push(part.id);
                    let leaf_depth = frame.node.depth + 1;
                    let leaf_block = synthetic_leaf_block(
                        frame.node,
                        part,
                        Some(frame.node.id),
                        next_col,
                        leaf_depth,
                        frame.max_depth.saturating_sub(leaf_depth) + 1,
                    );
                    if let Some(ref mut trace_leaves) = emitted_leaf_parts {
                        trace_leaves.push((leaf_block.block_id.clone(), part.id));
                    }
                    blocks.push(BlockTemp {
                        id: part.id,
                        child_ids: Vec::new(),
                        block: leaf_block,
                    });
                    next_col += part.columns.get();
                    stack.push(PositionContainerFrame::from_data(frame));
                }
            }
            continue;
        }

        let col_span = next_col.saturating_sub(frame.start_col).max(1);
        blocks.push(BlockTemp {
            id: frame.node.id,
            child_ids: frame.child_ids,
            block: block_from_tree_node(
                frame.node,
                frame.parent_id,
                false,
                frame.start_col,
                col_span,
                frame.node.depth,
                1,
                String::new(),
            ),
        });
    }

    next_col
}

#[requires(is_single_inline_leaf(node))]
#[ensures(ret > col)]
fn push_single_inline_leaf_block<Tooltip>(
    node: &BlockTreeNode,
    col: usize,
    max_depth: usize,
    parent_id: Option<RawSyntaxNodeId>,
    blocks: &mut Vec<BlockTemp<Tooltip>>,
    emitted_leaf_parts: Option<&mut Vec<(String, RawSyntaxNodeId)>>,
) -> usize {
    let data!(BlockChildItem::Leaf { part, .. }) = node.items[0].as_data() else {
        unreachable!("is_single_inline_leaf guarantees a single Leaf item");
    };
    let row_span = max_depth.saturating_sub(node.depth) + 1;
    if !part.role.is_normal() {
        let block = synthetic_leaf_block(node, part, parent_id, col, node.depth, row_span)
            .with_data(data! {
                ref_markers: box_reference_markers(node.ref_markers.as_finalized_slice()),
            });
        if let Some(trace_leaves) = emitted_leaf_parts {
            trace_leaves.push((block.block_id.clone(), part.id));
        }
        blocks.push(BlockTemp {
            id: part.id,
            child_ids: Vec::new(),
            block,
        });
        return col + part.columns.get();
    }
    let is_verbatim = matches!(part.origin.as_data(), data!(BlockLeafOrigin::Verbatim));
    let mut block = block_from_tree_node(
        node,
        parent_id,
        true,
        col,
        part.columns.get(),
        node.depth,
        row_span,
        part.display_text.clone(),
    );
    if is_verbatim && part.display_text.is_empty() {
        block = block.with_data(data! { label: String::new() });
    }
    if let Some(trace_leaves) = emitted_leaf_parts {
        trace_leaves.push((block.block_id.clone(), part.id));
    }
    blocks.push(BlockTemp {
        id: node.id,
        child_ids: Vec::new(),
        block,
    });
    col + part.columns.get()
}

/// Assigns zero-width predecessor spans to elided leaf blocks in one left-to-right pass over
/// the emitted leaf columns (`design.md:151`):
/// - `Normal` leaf sets `running_end` to the zero-width end of its source span;
/// - `Error` leaf extends `running_end` via `.max` by `byte_end`;
/// - `Elided` leaf copies `running_end` (or `None` before any non-elided leaf).
#[requires(true)]
#[ensures(ret.len() == old(blocks.len()))]
fn assign_emitted_predecessor_spans<Tooltip>(
    blocks: Vec<BlockTemp<Tooltip>>,
    leaf_visits: &mut usize,
) -> Vec<BlockTemp<Tooltip>> {
    let mut running_end: Option<WebSourceRange> = None;
    blocks
        .into_iter()
        .map(|mut entry| {
            if !entry.block.is_leaf {
                return entry;
            }
            *leaf_visits += 1;
            match entry.block.role {
                GentufaBlockRole::Normal => {
                    if let Some(range) = entry.block.span {
                        running_end = Some(new!(WebSourceRange {
                            byte_start: range.byte_end,
                            byte_end: range.byte_end,
                            char_start: range.char_end,
                            char_end: range.char_end,
                        }));
                    }
                }
                GentufaBlockRole::Error => {
                    if let Some(range) = entry.block.span {
                        let err_end = new!(WebSourceRange {
                            byte_start: range.byte_end,
                            byte_end: range.byte_end,
                            char_start: range.char_end,
                            char_end: range.char_end,
                        });
                        running_end = Some(match running_end {
                            Some(prev) if prev.byte_end >= err_end.byte_end => prev,
                            _ => err_end,
                        });
                    }
                }
                GentufaBlockRole::Elided => {
                    entry.block = entry.block.with_data(data! { span: running_end });
                }
            }
            entry
        })
        .collect()
}

#[requires(row_span > 0)]
#[ensures(ret.is_leaf)]
fn synthetic_leaf_block<Tooltip>(
    node: &BlockTreeNode,
    part: &BlockLeafPart,
    parent_id: Option<RawSyntaxNodeId>,
    col: usize,
    row: usize,
    row_span: usize,
) -> GentufaBlock<Tooltip> {
    new!(GentufaBlock {
        block_id: block_id_for(part.id),
        parent_block_id: parent_id.map(block_id_for),
        node_ids: if node.keep_structural_host {
            // The shared donor identity belongs only to the structural host;
            // its surviving own parts retain their individual identities.
            vec![part.id.0]
        } else {
            node.node_ids
                .as_finalized_slice()
                .iter()
                .map(|id| id.0)
                .collect()
        },
        label: part.display_text.clone(),
        is_leaf: true,
        role: part.role,
        error_index: part.error_index,
        token_kind: part.token_kind,
        word_key: part.word_key.clone(),
        compound_kind: part_compound_kind(part),
        ref_markers: Vec::new(),
        span: part.range,
        node_types: node.node_types.as_finalized_slice().to_vec(),
        ancestors: synthetic_leaf_ancestors(node),
        col,
        col_span: part.columns.get(),
        row,
        row_span,
        color: String::new(),
        raw_text: part.raw_text.clone(),
        display_text: part.display_text.clone(),
        glosses: Vec::new(),
        definition: None,
        tooltip: None,
    })
}

#[requires(true)]
#[ensures(true)]
fn synthetic_leaf_ancestors(node: &BlockTreeNode) -> Vec<String> {
    let mut ancestors = node.ancestors.clone();
    ancestors.push(node.label.clone());
    ancestors
}

#[requires(col_span > 0)]
#[requires(row_span > 0)]
#[ensures(ret.col == col)]
#[allow(clippy::too_many_arguments)]
fn block_from_tree_node<Tooltip>(
    node: &BlockTreeNode,
    parent_id: Option<RawSyntaxNodeId>,
    is_leaf: bool,
    col: usize,
    col_span: usize,
    row: usize,
    row_span: usize,
    display_text: String,
) -> GentufaBlock<Tooltip> {
    let first_word_key = if is_leaf {
        node.items.first().and_then(|item| match item.as_data() {
            data!(BlockChildItem::Leaf { part, .. }) => part.word_key.clone(),
            data!(BlockChildItem::Node(_)) => None,
        })
    } else {
        None
    };
    new!(GentufaBlock {
        block_id: block_id_for(node.id),
        parent_block_id: parent_id.map(block_id_for),
        node_ids: node
            .node_ids
            .as_finalized_slice()
            .iter()
            .map(|id| id.0)
            .collect(),
        label: if is_leaf && !display_text.is_empty() {
            display_text.clone()
        } else {
            syntax_constructor_display_label(&node.label).to_owned()
        },
        is_leaf,
        role: node.role,
        error_index: node.error_index,
        token_kind: node.token_kind,
        word_key: first_word_key,
        compound_kind: node_compound_kind(node),
        ref_markers: box_reference_markers(node.ref_markers.as_finalized_slice()),
        span: node.span,
        node_types: node.node_types.as_finalized_slice().to_vec(),
        ancestors: node.ancestors.clone(),
        col,
        col_span,
        row,
        row_span,
        color: String::new(),
        raw_text: node.raw_text.clone(),
        display_text,
        glosses: Vec::new(),
        definition: None,
        tooltip: None,
    })
}

#[requires(true)]
#[ensures(true)]
fn assign_block_colors<Tooltip>(
    blocks: Vec<BlockTemp<Tooltip>>,
    max_depth: usize,
) -> Vec<GentufaBlock<Tooltip>> {
    let mut leaf_blocks = Vec::new();
    let mut nonleaf_blocks = Vec::new();
    for block in blocks {
        if block.block.is_leaf {
            leaf_blocks.push(block);
        } else {
            nonleaf_blocks.push(block);
        }
    }
    let parent_hues = leaf_parent_hues(&leaf_blocks);
    let mut hue_map = HashMap::new();
    let mut colored = Vec::with_capacity(leaf_blocks.len() + nonleaf_blocks.len());
    for block in leaf_blocks {
        let block_id = block.id;
        let hue = parent_hues
            .get(&block.block.parent_block_id)
            .copied()
            .unwrap_or(0.0);
        let block_value = block
            .block
            .with_data(data! { color: hsl_to_hex(hue, 0.99, 0.85) });
        hue_map.insert(block_id, (hue, block_value.col_span));
        colored.push(block_value);
    }
    nonleaf_blocks.sort_by_key(|block| Reverse(block.block.row));
    let mut nonleaf_colored = Vec::with_capacity(nonleaf_blocks.len());
    for block in nonleaf_blocks {
        let block_id = block.id;
        let child_hues = block
            .child_ids
            .iter()
            .filter_map(|child_id| hue_map.get(child_id).copied())
            .collect::<Vec<_>>();
        let hue = weighted_circular_mean_hue(&child_hues).unwrap_or(0.0);
        let depth_ratio = if max_depth == 0 {
            0.0
        } else {
            block.block.row as f64 / max_depth as f64
        };
        let saturation = depth_ratio * 0.99;
        let lightness = 0.92 - saturation * 0.2;
        let block_value = block
            .block
            .with_data(data! { color: hsl_to_hex(hue, saturation, lightness) });
        hue_map.insert(block_id, (hue, block_value.col_span));
        nonleaf_colored.push(block_value);
    }
    nonleaf_colored.reverse();
    colored.extend(nonleaf_colored);
    colored
}

#[requires(true)]
#[ensures(true)]
fn annotate_blocks_counted<Tooltip: Clone>(
    blocks: Vec<GentufaBlock<Tooltip>>,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    lookup_visits: &mut usize,
) -> Vec<GentufaBlock<Tooltip>> {
    let recipients = block_annotation_recipients_counted(&blocks, annotations, lookup_visits);
    blocks
        .into_iter()
        .zip(recipients)
        .map(|(block, annotation)| {
            if let Some(annotation) = annotation {
                return block.with_data(data! {
                    glosses: annotation.glosses.clone(),
                    definition: annotation.definition.clone(),
                    tooltip: annotation.tooltip.clone(),
                });
            }
            block
        })
        .collect()
}

#[requires(true)]
#[ensures(ret.len() == blocks.len())]
pub fn block_annotation_recipients<'a, BlockTooltip, Tooltip, ReferenceTooltip>(
    blocks: &[GentufaBlock<BlockTooltip, ReferenceTooltip>],
    annotations: &'a [GentufaBlockAnnotation<Tooltip>],
) -> Vec<Option<&'a GentufaBlockAnnotation<Tooltip>>> {
    let mut lookups = 0usize;
    block_annotation_recipients_counted(blocks, annotations, &mut lookups)
}

#[requires(true)]
#[ensures(ret.len() == blocks.len())]
fn block_annotation_recipients_counted<'a, BlockTooltip, Tooltip, ReferenceTooltip>(
    blocks: &[GentufaBlock<BlockTooltip, ReferenceTooltip>],
    annotations: &'a [GentufaBlockAnnotation<Tooltip>],
    lookup_visits: &mut usize,
) -> Vec<Option<&'a GentufaBlockAnnotation<Tooltip>>> {
    use std::collections::VecDeque;

    let mut recipients: Vec<Option<&'a GentufaBlockAnnotation<Tooltip>>> = vec![None; blocks.len()];
    if blocks.is_empty() || annotations.is_empty() {
        return recipients;
    }

    let mut by_block_id: HashMap<&str, usize> = HashMap::with_capacity(blocks.len());
    let mut ordered_leaves: Vec<(usize, usize)> = Vec::new();
    let mut nonleaf_child_spans_by_parent: HashMap<&str, Vec<(usize, usize)>> = HashMap::new();

    for (idx, block) in blocks.iter().enumerate() {
        by_block_id.insert(block.block_id.as_str(), idx);
        if block.is_leaf {
            ordered_leaves.push((block.col, idx));
        } else if let (Some(pid), Some(span)) = (block.parent_block_id.as_deref(), block.span) {
            nonleaf_child_spans_by_parent
                .entry(pid)
                .or_default()
                .push((span.byte_start, span.byte_end));
        }
    }
    ordered_leaves.sort_by_key(|&(col, idx)| (col, idx));

    let mut word_queues: HashMap<((usize, usize), &WordKey), VecDeque<usize>> = HashMap::new();
    let mut elided_range_queues: HashMap<((usize, usize), &str), VecDeque<usize>> = HashMap::new();
    let mut normal_leaf_range_counts: HashMap<(usize, usize), usize> = HashMap::new();
    let mut unique_normal_leaf_by_range: HashMap<(usize, usize), usize> = HashMap::new();

    for &(_, idx) in &ordered_leaves {
        let block = &blocks[idx];
        let Some(span) = block.span else {
            continue;
        };
        let r = (span.byte_start, span.byte_end);
        if block.role.is_normal() {
            if let Some(ref key) = block.word_key {
                word_queues.entry((r, key)).or_default().push_back(idx);
            }
            let count = normal_leaf_range_counts.entry(r).or_insert(0);
            *count += 1;
            if *count == 1 {
                unique_normal_leaf_by_range.insert(r, idx);
            } else {
                unique_normal_leaf_by_range.remove(&r);
            }
        } else if block.role.is_elided() {
            elided_range_queues
                .entry((r, block.display_text.as_str()))
                .or_default()
                .push_back(idx);
        }
    }

    // Minimal non-leaf containers at nonzero range `r` ordered left-to-right by `(col, idx)`,
    // plus fallback non-leaf normal blocks at `r` ordered by `(Reverse(row), idx)`.
    let mut minimal_containers: Vec<(usize, usize, (usize, usize))> = Vec::new();
    let mut fallback_nonleafs: Vec<(Reverse<usize>, usize, (usize, usize))> = Vec::new();
    for (idx, block) in blocks.iter().enumerate() {
        if block.is_leaf || !block.role.is_normal() {
            continue;
        }
        let Some(span) = block.span else {
            continue;
        };
        let r = (span.byte_start, span.byte_end);
        fallback_nonleafs.push((Reverse(block.row), idx, r));
        if span.byte_start >= span.byte_end {
            continue;
        }
        let has_same_range_nonleaf_child = nonleaf_child_spans_by_parent
            .get(block.block_id.as_str())
            .is_some_and(|child_ranges| child_ranges.contains(&r));
        if !has_same_range_nonleaf_child {
            minimal_containers.push((block.col, idx, r));
        }
    }
    minimal_containers.sort_by_key(|&(col, idx, _)| (col, idx));
    let mut minimal_container_queues: HashMap<(usize, usize), VecDeque<usize>> = HashMap::new();
    for (_, idx, r) in minimal_containers {
        minimal_container_queues
            .entry(r)
            .or_default()
            .push_back(idx);
    }
    fallback_nonleafs.sort_by_key(|&(rev_row, idx, _)| (rev_row, idx));
    let mut fallback_nonleaf_queues: HashMap<(usize, usize), VecDeque<usize>> = HashMap::new();
    for (_, idx, r) in fallback_nonleafs {
        fallback_nonleaf_queues.entry(r).or_default().push_back(idx);
    }

    for annotation in annotations {
        *lookup_visits += 1;
        let recipient = match annotation.target.as_data() {
            data!(GentufaAnnotationTarget::Word { range, key, .. }) => {
                let r = (range.byte_start, range.byte_end);
                let mut found = None;
                if let Some(queue) = word_queues.get_mut(&(r, key)) {
                    while let Some(idx) = queue.pop_front() {
                        if recipients[idx].is_none() && blocks[idx].span == Some(*range) {
                            found = Some(idx);
                            break;
                        }
                    }
                }
                found
            }
            data!(GentufaAnnotationTarget::Block {
                block_id,
                range,
                text,
            }) => by_block_id.get(block_id.as_str()).copied().filter(|&idx| {
                let block = &blocks[idx];
                recipients[idx].is_none()
                    && block.is_leaf
                    && block.span == *range
                    && ((block.role.is_normal() && block.compound_kind.is_some())
                        || (block.role.is_elided()
                            && text.as_deref().is_none_or(|t| block.display_text == t)))
            }),
            data!(GentufaAnnotationTarget::SourceRange { range, text }) => {
                let r = (range.byte_start, range.byte_end);
                if range.byte_start == range.byte_end {
                    text.as_deref().and_then(|t| {
                        let queue = elided_range_queues.get_mut(&(r, t))?;
                        while let Some(idx) = queue.pop_front() {
                            if recipients[idx].is_none() && blocks[idx].span == Some(*range) {
                                return Some(idx);
                            }
                        }
                        None
                    })
                } else if let Some(&leaf_idx) = unique_normal_leaf_by_range.get(&r)
                    && recipients[leaf_idx].is_none()
                    && blocks[leaf_idx].span == Some(*range)
                {
                    Some(leaf_idx)
                } else {
                    let mut found = None;
                    if let Some(queue) = minimal_container_queues.get_mut(&r) {
                        while let Some(idx) = queue.pop_front() {
                            if recipients[idx].is_none() && blocks[idx].span == Some(*range) {
                                found = Some(idx);
                                break;
                            }
                        }
                    }
                    found.or_else(|| {
                        let queue = fallback_nonleaf_queues.get_mut(&r)?;
                        while let Some(idx) = queue.pop_front() {
                            if recipients[idx].is_none() && blocks[idx].span == Some(*range) {
                                return Some(idx);
                            }
                        }
                        None
                    })
                }
            }
        };
        if let Some(index) = recipient {
            recipients[index].get_or_insert(annotation);
        }
    }
    recipients
}

#[requires(true)]
#[ensures(true)]
fn leaf_parent_hues<Tooltip>(blocks: &[BlockTemp<Tooltip>]) -> HashMap<Option<String>, f64> {
    let mut parent_indices: HashMap<Option<String>, usize> = HashMap::new();
    for block in blocks {
        let parent = &block.block.parent_block_id;
        if !parent_indices.contains_key(parent) {
            let next_index = parent_indices.len();
            parent_indices.insert(parent.clone(), next_index);
        }
    }
    let count = parent_indices.len();
    parent_indices
        .into_iter()
        .map(|(parent, index)| {
            let hue = if count == 0 {
                0.0
            } else {
                360.0 * index as f64 / count as f64
            };
            (parent, hue)
        })
        .collect()
}

#[requires(true)]
#[ensures(ret.is_none_or(|hue| (0.0..360.0).contains(&hue)))]
fn weighted_circular_mean_hue(values: &[(f64, usize)]) -> Option<f64> {
    if values.is_empty() {
        return None;
    }
    let mut x = 0.0;
    let mut y = 0.0;
    for (hue, weight) in values {
        let radians = hue.to_radians();
        let weight = *weight as f64;
        x += radians.cos() * weight;
        y += radians.sin() * weight;
    }
    let mut degrees = y.atan2(x).to_degrees().rem_euclid(360.0);
    // Floating-point remainder can round a tiny negative angle to the upper
    // boundary; hues are represented as the half-open range [0, 360).
    if degrees >= 360.0 {
        degrees = 0.0;
    }
    Some(degrees)
}

#[requires((0.0..=360.0).contains(&hue))]
#[requires((0.0..=1.0).contains(&saturation))]
#[requires((0.0..=1.0).contains(&lightness))]
#[ensures(ret.starts_with('#'))]
fn hsl_to_hex(hue: f64, saturation: f64, lightness: f64) -> String {
    let chroma = (1.0 - (2.0 * lightness - 1.0).abs()) * saturation;
    let hue_prime = hue / 60.0;
    let x = chroma * (1.0 - (hue_prime % 2.0 - 1.0).abs());
    let (r1, g1, b1) = match hue_prime {
        value if (0.0..1.0).contains(&value) => (chroma, x, 0.0),
        value if (1.0..2.0).contains(&value) => (x, chroma, 0.0),
        value if (2.0..3.0).contains(&value) => (0.0, chroma, x),
        value if (3.0..4.0).contains(&value) => (0.0, x, chroma),
        value if (4.0..5.0).contains(&value) => (x, 0.0, chroma),
        _ => (chroma, 0.0, x),
    };
    let match_value = lightness - chroma / 2.0;
    format!(
        "#{:02x}{:02x}{:02x}",
        color_component_to_u8(r1 + match_value),
        color_component_to_u8(g1 + match_value),
        color_component_to_u8(b1 + match_value)
    )
}

#[requires((0.0..=1.0).contains(&value))]
#[ensures(true)]
fn color_component_to_u8(value: f64) -> u8 {
    (value * 255.0).round().clamp(0.0, 255.0) as u8
}

/// The markers of one syntax node: first the incoming ones, then the outgoing
/// ones, each in the order of the reference names. Each record of the model
/// gives one marker here. [`box_reference_markers`] joins them when the nodes
/// of a box are known.
#[requires(true)]
#[ensures(ret.iter().all(|marker| marker.key().is_some()))]
pub fn reference_markers_for_node(
    reference_model: &ReferenceDisplayModel,
    id: RawSyntaxNodeId,
) -> Vec<ReferenceMarker> {
    let mut annotations = reference_model
        .rich_annotations_for_syntax_ids(&[id])
        .into_data();
    annotations
        .incoming
        .sort_by(|left, right| left.name.cmp(&right.name));
    annotations
        .outgoing
        .sort_by(|left, right| left.name.cmp(&right.name));
    let marker = |role, annotation: &RichReferenceAnnotation| {
        let label = reference_label_from_output(&annotation.name);
        ReferenceMarker {
            role,
            kind: reference_kind_for_label(&label),
            label,
            sources: vec![reference_marker_source_from_output(&annotation.source)],
            tooltip: None,
        }
    };
    annotations
        .incoming
        .iter()
        .map(|annotation| marker(ReferenceMarkerRole::Referent, annotation))
        .chain(
            annotations
                .outgoing
                .iter()
                .map(|annotation| marker(ReferenceMarkerRole::Reference, annotation)),
        )
        .collect()
}

/// The visible markers of a box, from the markers of all its syntax nodes.
/// The markers with the same direction, source node and slot become one, at
/// the position of the first of them. That marker carries all their sources.
#[requires(true)]
#[ensures(ret.len() <= markers.len())]
#[ensures(ret.iter().map(|marker| marker.sources.len()).sum::<usize>() == markers.iter().map(|marker| marker.sources.len()).sum::<usize>())]
fn box_reference_markers(markers: &[ReferenceMarker]) -> Vec<ReferenceMarker> {
    let mut visible = Vec::<ReferenceMarker>::with_capacity(markers.len());
    let mut positions = HashMap::new();
    for marker in markers {
        // A marker without a source has no other marker to join.
        let Some(key) = marker.key() else {
            visible.push(marker.clone());
            continue;
        };
        let position = *positions
            .entry((
                marker.role,
                key.source_node(),
                &marker.label.slot,
                marker.label.join.as_ref().map(|j| (j.reading, j.route)),
                &marker.label.stem,
                marker.label.occurrence,
            ))
            .or_insert(visible.len());
        if let Some(joined) = visible.get_mut(position) {
            joined.sources.extend(marker.sources.iter().cloned());
        } else {
            visible.push(marker.clone());
        }
    }
    visible
}

#[requires(true)]
#[ensures(true)]
fn reference_marker_source_from_output(
    source: &ReferenceAnnotationSource,
) -> ReferenceMarkerSource {
    match source.as_data() {
        data!(ReferenceAnnotationSource::PlaceFrame {
            frame,
            source_node,
            display_word,
            lookup_word,
        }) => new!(ReferenceMarkerSource::PlaceFrame {
            frame: frame.0,
            source_node: source_node.0,
            display_word: display_word.clone(),
            lookup_word: lookup_word.clone(),
        }),
        data!(ReferenceAnnotationSource::PlaceAssignment {
            frame,
            assignment,
            source_node,
            target_node,
            display_word,
            lookup_word,
        }) => new!(ReferenceMarkerSource::PlaceAssignment {
            frame: frame.0,
            assignment: assignment.0,
            source_node: source_node.0,
            target_node: target_node.0,
            display_word: display_word.clone(),
            lookup_word: lookup_word.clone(),
        }),
        data!(ReferenceAnnotationSource::DiscourseEdge {
            edge,
            source_node,
            target_node,
            display_word,
            lookup_word,
            ..
        }) => new!(ReferenceMarkerSource::DiscourseEdge {
            edge: edge.0,
            source_node: source_node.0,
            target_node: target_node.0,
            display_word: display_word.clone(),
            lookup_word: lookup_word.clone(),
        }),
    }
}

#[requires(true)]
#[ensures(!ret.as_str().is_empty())]
fn reference_kind_for_label(label: &ReferenceLabel) -> ReferenceMarkerKind {
    if label.slot.is_some() {
        ReferenceMarkerKind::Sumti
    } else {
        ReferenceMarkerKind::Reference
    }
}

#[requires(!label.stem.is_empty())]
#[ensures(ret.stem == label.stem)]
pub fn reference_label_from_output(label: &OutputReferenceName) -> ReferenceLabel {
    new!(ReferenceLabel {
        choice: label.choice.clone(),
        join: label.join.clone(),
        alternative: label.alternative.clone(),
        stem: label.stem.clone(),
        stem_kind: label.stem_kind,
        occurrence: label.occurrence,
        slot: label.slot.as_ref().map(reference_slot_label_from_output),
    })
}

/// A modal slot word for tests. The kind matters only for Zbalermorna.
#[cfg(test)]
#[requires(!text.is_empty())]
#[ensures(true)]
pub(crate) fn modal_word(text: &str) -> ReferenceSlotWord {
    new!(ReferenceSlotWord::Word(new!(ReferenceLabelWord {
        kind: WordKind::Gismu,
        text: text.to_owned(),
    })))
}

#[requires(true)]
#[ensures(true)]
pub fn reference_slot_label_from_output(slot: &OutputReferenceSlotName) -> ReferenceSlotLabel {
    match slot {
        OutputReferenceSlotName::Numbered(place) => ReferenceSlotLabel::Numbered(*place),
        OutputReferenceSlotName::Modal(words) => ReferenceSlotLabel::Modal(words.clone()),
        OutputReferenceSlotName::PlaceQuestion => ReferenceSlotLabel::PlaceQuestion,
        OutputReferenceSlotName::Fai => ReferenceSlotLabel::Fai,
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn token_kind_for_text(text: &str) -> Option<WordKind> {
    let words = segment_words_with_modifiers(text).ok()?;
    let [word_like] = words.as_slice() else {
        return None;
    };
    word_like.bare_word().map(Word::kind)
}

#[requires(true)]
#[ensures((constructor.ends_with("Syntax") && ret.len() + "Syntax".len() == constructor.len()) || (!constructor.ends_with("Syntax") && ret == constructor))]
pub fn syntax_constructor_name(constructor: &str) -> &str {
    constructor.strip_suffix("Syntax").unwrap_or(constructor)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn syntax_constructor_display_label<'a>(constructor: &'a str) -> &'a str {
    generated_model::GENERATED_MODEL_CONSTRUCTOR_LABELS
        .iter()
        .find_map(|(candidate, label)| (*candidate == constructor).then_some(*label))
        .unwrap_or_else(|| {
            let label = syntax_constructor_name(constructor);
            if label.is_empty() { "unknown" } else { label }
        })
}

#[requires(true)]
#[ensures(true)]
fn source_text_for_range(source: &str, range: Option<WebSourceRange>) -> String {
    range
        .and_then(|range| source.get(range.byte_start..range.byte_end))
        .unwrap_or("")
        .to_owned()
}

#[requires(true)]
#[ensures(true)]
fn render_word_in_context(
    word: &Word,
    options: &GentufaBlockOptions,
    context: LeadingPauseContext,
) -> String {
    let latin = visible_latin_word_surface(word, options.view_phonemes(), context);
    render_latin_word_surface_for_orthography(options.orthography, word.kind(), &latin)
}

#[requires(true)]
#[ensures(true)]
fn visible_latin_word_surface(
    word: &Word,
    options: PhonemeRenderOptions,
    context: LeadingPauseContext,
) -> String {
    let mut rendered = word.phonemes().render(options);
    if word_needs_leading_pause_in_context(word, LeadingPauseVowelMode::LatinSurfaceVowels, context)
    {
        rendered.insert(0, '.');
    }
    if word.kind() == WordKind::Cmevla {
        rendered.push('.');
    }
    rendered
}

#[requires(true)]
#[ensures(true)]
fn push_math_alphanumeric_char(output: &mut String, ch: char) {
    if is_reference_stem_combining_mark(ch) {
        return;
    }
    if let Some(base) = normalized_reference_stem_char(ch) {
        output.push(math_alphanumeric_ascii_char(base).unwrap_or(base));
    } else {
        output.push(math_alphanumeric_ascii_char(ch).unwrap_or(ch));
    }
}

#[requires(true)]
#[ensures(true)]
fn normalized_reference_stem_char(ch: char) -> Option<char> {
    match ch {
        'ĭ' => Some('i'),
        'ŭ' => Some('u'),
        'Ĭ' => Some('I'),
        'Ŭ' => Some('U'),
        _ => unstressed_reference_stem_char(ch),
    }
}

/// The base letter of a stressed vowel.
#[requires(true)]
#[ensures(true)]
fn unstressed_reference_stem_char(ch: char) -> Option<char> {
    match ch {
        'á' => Some('a'),
        'é' => Some('e'),
        'í' => Some('i'),
        'ó' => Some('o'),
        'ú' => Some('u'),
        'ý' => Some('y'),
        'Á' => Some('A'),
        'É' => Some('E'),
        'Í' => Some('I'),
        'Ó' => Some('O'),
        'Ú' => Some('U'),
        'Ý' => Some('Y'),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn is_reference_stem_combining_mark(ch: char) -> bool {
    matches!(ch, '\u{0301}' | '\u{0306}')
}

#[requires(true)]
#[ensures(true)]
fn math_alphanumeric_ascii_char(ch: char) -> Option<char> {
    const LOWER: [char; 26] = [
        '𝑎', '𝑏', '𝑐', '𝑑', '𝑒', '𝑓', '𝑔', 'ℎ', '𝑖', '𝑗', '𝑘', '𝑙', '𝑚', '𝑛', '𝑜', '𝑝', '𝑞', '𝑟',
        '𝑠', '𝑡', '𝑢', '𝑣', '𝑤', '𝑥', '𝑦', '𝑧',
    ];
    const UPPER: [char; 26] = [
        '𝐴', '𝐵', '𝐶', '𝐷', '𝐸', '𝐹', '𝐺', '𝐻', '𝐼', '𝐽', '𝐾', '𝐿', '𝑀', '𝑁', '𝑂', '𝑃', '𝑄', '𝑅',
        '𝑆', '𝑇', '𝑈', '𝑉', '𝑊', '𝑋', '𝑌', '𝑍',
    ];
    if ch.is_ascii_lowercase() {
        Some(LOWER[(ch as u8 - b'a') as usize])
    } else if ch.is_ascii_uppercase() {
        Some(UPPER[(ch as u8 - b'A') as usize])
    } else {
        None
    }
}

#[requires(true)]
#[ensures(true)]
fn math_sans_alphanumeric_ascii_char(ch: char) -> Option<char> {
    const LOWER: [char; 26] = [
        '𝖺', '𝖻', '𝖼', '𝖽', '𝖾', '𝖿', '𝗀', '𝗁', '𝗂', '𝗃', '𝗄', '𝗅', '𝗆', '𝗇', '𝗈', '𝗉', '𝗊', '𝗋',
        '𝗌', '𝗍', '𝗎', '𝗏', '𝗐', '𝗑', '𝗒', '𝗓',
    ];
    const UPPER: [char; 26] = [
        '𝖠', '𝖡', '𝖢', '𝖣', '𝖤', '𝖥', '𝖦', '𝖧', '𝖨', '𝖩', '𝖪', '𝖫', '𝖬', '𝖭', '𝖮', '𝖯', '𝖰', '𝖱',
        '𝖲', '𝖳', '𝖴', '𝖵', '𝖶', '𝖷', '𝖸', '𝖹',
    ];
    const DIGITS: [char; 10] = ['𝟢', '𝟣', '𝟤', '𝟥', '𝟦', '𝟧', '𝟨', '𝟩', '𝟪', '𝟫'];
    if ch.is_ascii_lowercase() {
        Some(LOWER[(ch as u8 - b'a') as usize])
    } else if ch.is_ascii_uppercase() {
        Some(UPPER[(ch as u8 - b'A') as usize])
    } else if ch.is_ascii_digit() {
        Some(DIGITS[(ch as u8 - b'0') as usize])
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use jbotci_morphology::segment_words_with_modifiers;

    #[invariant(byte_start < byte_end, "expected composite leaves must cover source text")]
    #[derive(Debug, Clone, Copy)]
    struct ExpectedCompositeLeaf {
        raw_text: &'static str,
        display_text: &'static str,
        byte_start: usize,
        byte_end: usize,
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_slot_text_removes_lojban_diacritics() {
        let slot = ReferenceSlotLabel::Modal(vec![
            modal_word("mléca"),
            modal_word("be\u{301}rvi"),
            modal_word("ta'i"),
        ]);

        assert_eq!(slot.text(), "mleca bervi ta'i");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_slot_display_text_styles_all_slot_text() {
        assert_eq!(
            reference_slot_display_text(
                &ReferenceSlotLabel::Numbered(12),
                GentufaOrthography::Latin
            ),
            "𝟣𝟤"
        );
        assert_eq!(
            reference_slot_display_text(&ReferenceSlotLabel::Fai, GentufaOrthography::Latin),
            "𝖿𝖺𝗂"
        );
        assert_eq!(
            reference_slot_display_text(
                &ReferenceSlotLabel::Modal(vec![modal_word("mléca"), modal_word("be\u{301}rvi"),]),
                GentufaOrthography::Latin
            ),
            "𝗆𝗅𝖾𝖼𝖺 𝖻𝖾𝗋𝗏𝗂"
        );
    }

    /// A label quotes Lojban words, so a view in another orthography writes
    /// the stem and the modal words in that orthography (#1436). Place
    /// numbers, the fixed slot names and the source text of a tag without
    /// word tokens keep the Latin math letters.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_label_display_text_follows_the_orthography() {
        let fio = new!(ReferenceSlotWord::Word(new!(ReferenceLabelWord {
            kind: WordKind::Cmavo,
            text: "fi'o".to_owned(),
        })));
        let modal = ReferenceSlotLabel::Modal(vec![fio.clone(), modal_word("távla")]);
        let bau = ReferenceSlotLabel::Modal(vec![new!(ReferenceSlotWord::Word(new!(
            ReferenceLabelWord {
                kind: WordKind::Cmavo,
                text: "baŭ".to_owned(),
            }
        )))]);
        let source = ReferenceSlotLabel::Modal(vec![new!(ReferenceSlotWord::SourceText(
            "ba ku".to_owned()
        ))]);
        let label = ReferenceLabel::new("ká", WordKind::Gismu, None, None);

        assert_eq!(
            reference_stem_display_text(&label, GentufaOrthography::Latin),
            "𝑘𝑎"
        );
        assert_eq!(
            reference_stem_display_text(&label, GentufaOrthography::Cyrillic),
            "ка"
        );
        assert_eq!(
            reference_stem_display_text(&label, GentufaOrthography::Zbalermorna),
            "\u{ed82}\u{eda0}"
        );
        assert_eq!(
            reference_slot_display_text(&modal, GentufaOrthography::Cyrillic),
            "фио тавла"
        );
        assert_eq!(
            reference_slot_display_text(&bau, GentufaOrthography::Cyrillic),
            "баў"
        );
        assert_eq!(
            reference_slot_display_text(&bau, GentufaOrthography::Zbalermorna),
            "\u{ed90}\u{eda9}"
        );
        for orthography in [
            GentufaOrthography::Cyrillic,
            GentufaOrthography::Zbalermorna,
        ] {
            let modal = reference_slot_display_text(&modal, orthography);
            assert!(!modal.chars().any(|ch| ch.is_ascii_alphabetic()), "{modal}");
            assert_eq!(
                reference_slot_display_text(&ReferenceSlotLabel::Numbered(1), orthography),
                "𝟣"
            );
            assert_eq!(reference_slot_display_text(&source, orthography), "𝖻𝖺 𝗄𝗎");
        }
        // `fai` is a cmavo, so it follows the orthography like a modal word.
        assert_eq!(
            reference_slot_display_text(&ReferenceSlotLabel::Fai, GentufaOrthography::Cyrillic),
            "фай"
        );
        assert_eq!(
            reference_slot_display_text(&ReferenceSlotLabel::Fai, GentufaOrthography::Zbalermorna),
            "\u{ed83}\u{eda6}"
        );
        assert_eq!(ReferenceSlotLabel::Fai.text(), "fai");
        // The plain text stays Latin in every orthography.
        assert_eq!(modal.text(), "fi'o tavla");
        assert_eq!(label.latin_text(), "ká");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_marker_keys_pair_the_ends_of_one_reference() {
        let keys = [
            "frame:7:1",
            "assignment:7:1:1",
            "assignment:7:1:2",
            "edge-source:7:1",
            "edge-target:7:1",
            // This source carries two links to different targets, and the
            // last target carries two links from this source.
            "edge-source:7:2 edge-source:7:3 edge-source:7:4",
            "edge-target:7:2",
            "edge-target:7:3 edge-target:7:4",
            // Another source node uses the same frame and edge numbers here,
            // so only the family separates these keys from the ones above.
            "frame:8:1",
            "edge-target:8:1",
        ]
        .map(|text| {
            let key = text.parse::<ReferenceMarkerKey>().expect("a valid key");
            assert_eq!(key.to_string(), text);
            key
        });
        let indices = |selected: &dyn Fn(&ReferenceMarkerKey) -> bool| {
            (0..keys.len())
                .filter(|index| selected(&keys[*index]))
                .collect::<Vec<_>>()
        };
        for (source, targets) in [(0, vec![1, 2]), (3, vec![4]), (5, vec![6, 7]), (8, vec![])] {
            assert_eq!(indices(&|key| keys[source].points_to(key)), targets);
        }
        for (target, sources) in [
            (1, vec![0]),
            (4, vec![3]),
            (6, vec![5]),
            (7, vec![5]),
            (9, vec![]),
        ] {
            assert_eq!(indices(&|key| key.points_to(&keys[target])), sources);
        }
        let family = (0..8).collect::<Vec<_>>();
        for (hovered, selected) in [
            (0, family.clone()),
            (5, family),
            (2, vec![0, 2]),
            (6, vec![5, 6]),
            (7, vec![5, 7]),
        ] {
            assert_eq!(indices(&|key| keys[hovered].selects(key)), selected);
        }
        for text in [
            "",
            "ri1",
            "frame:7",
            "frame:7:1:2",
            "edge:7:1",
            "frame:x:1",
            // The ends of one marker have one role and one source node.
            "edge-source:7:1 edge-target:7:1",
            "edge-source:7:1 edge-source:8:1",
        ] {
            assert_eq!(
                text.parse::<ReferenceMarkerKey>(),
                Err(ReferenceMarkerKeyParseError),
                "{text}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_marker_without_a_matching_source_has_no_key() {
        let source = new!(ReferenceMarkerSource::PlaceFrame {
            frame: 1,
            source_node: 7,
            display_word: "kláma".to_owned(),
            lookup_word: "klama".to_owned(),
        });
        let marker = |role, sources| ReferenceMarker::<()> {
            role,
            kind: ReferenceMarkerKind::Reference,
            label: ReferenceLabel::new("k", WordKind::Gismu, None, None),
            sources,
            tooltip: None,
        };
        assert_eq!(
            marker(ReferenceMarkerRole::Reference, vec![source.clone()]).key(),
            Some("frame:7:1".parse().expect("a valid key"))
        );
        assert_eq!(
            marker(ReferenceMarkerRole::Referent, vec![source]).key(),
            None
        );
        assert_eq!(
            marker(ReferenceMarkerRole::Reference, Vec::new()).key(),
            None
        );
    }

    /// Only the direction, the source node and the slot separate the markers
    /// of a box. Markers of different sources stay apart, even if their
    /// labels are equal.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_box_has_one_marker_for_each_direction_source_and_slot() {
        let marker = |role, source_node, edge, slot: Option<u8>| ReferenceMarker::<()> {
            role,
            kind: ReferenceMarkerKind::Reference,
            label: ReferenceLabel::new(
                "ri",
                WordKind::Cmavo,
                NonZeroUsize::new(1),
                slot.map(ReferenceSlotLabel::Numbered),
            ),
            sources: vec![new!(ReferenceMarkerSource::DiscourseEdge {
                edge,
                source_node,
                target_node: 1,
                display_word: "ri".to_owned(),
                lookup_word: "ri".to_owned(),
            })],
            tooltip: None,
        };
        let (incoming, outgoing) = (
            ReferenceMarkerRole::Referent,
            ReferenceMarkerRole::Reference,
        );
        let visible = box_reference_markers(&[
            marker(incoming, 7, 1, None),
            marker(incoming, 8, 2, None),
            marker(incoming, 7, 3, None),
            marker(incoming, 7, 4, Some(1)),
            marker(incoming, 7, 5, Some(2)),
            marker(outgoing, 7, 6, None),
            marker(incoming, 7, 7, Some(1)),
        ]);
        assert_eq!(
            visible
                .iter()
                .map(|marker| marker.key().expect("each marker has a source").to_string())
                .collect::<Vec<_>>(),
            [
                "edge-target:7:1 edge-target:7:3",
                "edge-target:8:2",
                "edge-target:7:4 edge-target:7:7",
                "edge-target:7:5",
                "edge-source:7:6",
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn weighted_circular_mean_hue_stays_in_half_open_range() {
        let hue = weighted_circular_mean_hue(&[(360.0, 1)]).expect("hue");

        assert!((0.0..360.0).contains(&hue), "{hue}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syntax_constructor_labels_degrade_to_non_empty_text() {
        assert_eq!(syntax_constructor_name("FooSyntaxSyntax"), "FooSyntax");
        assert_eq!(syntax_constructor_name("Syntax"), "");
        assert_eq!(syntax_constructor_display_label("Syntax"), "unknown");
        assert_eq!(syntax_constructor_display_label(""), "unknown");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn childless_single_leaf_part_does_not_add_synthetic_depth() {
        let node = test_block_tree_node(6, 1);

        assert_eq!(block_tree_max_depth(&node), 6);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn childless_split_leaf_parts_add_synthetic_child_depth() {
        let node = test_block_tree_node(6, 2);

        assert_eq!(block_tree_max_depth(&node), 7);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_selbri_connection_blocks_render_in_flat_source_order() {
        let layout = generated_test_blocks_layout("mi melbi je cmalu je blanu");

        assert_eq!(
            generated_leaf_display_texts(&layout),
            vec!["mi", "mélbi", "je", "cmálu", "je", "blánu"]
        );
        assert!(
            layout
                .blocks
                .iter()
                .any(|block| block.label == "selbri connection")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_zoi_quote_blocks_expose_each_morphology_leaf() {
        assert_composite_layout(
            "mi klama zoi gy house gy",
            "quote",
            &[
                expected_composite_leaf("mi", "mi", 0, 2),
                expected_composite_leaf("klama", "kláma", 3, 8),
                expected_composite_leaf("zoi", "zoĭ", 9, 12),
                expected_composite_leaf("gy", "gy", 13, 15),
                expected_composite_leaf("house", "house", 16, 21),
                expected_composite_leaf("gy", "gy", 22, 24),
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_zo_quote_blocks_expose_each_morphology_leaf() {
        assert_composite_layout(
            "mi klama zo coi",
            "quote",
            &[
                expected_composite_leaf("mi", "mi", 0, 2),
                expected_composite_leaf("klama", "kláma", 3, 8),
                expected_composite_leaf("zo", "zo", 9, 11),
                expected_composite_leaf("coi", "coĭ", 12, 15),
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_zei_compound_blocks_expose_each_morphology_leaf() {
        assert_composite_layout(
            "mi bakni zei kanla",
            "tanru unit",
            &[
                expected_composite_leaf("mi", "mi", 0, 2),
                expected_composite_leaf("bakni", "bákni", 3, 8),
                expected_composite_leaf("zei", "zeĭ", 9, 12),
                expected_composite_leaf("kanla", "kánla", 13, 18),
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_bu_lerfu_blocks_expose_each_morphology_leaf() {
        assert_composite_layout(
            ".abu",
            "lerfu word",
            &[
                expected_composite_leaf("a", ".a", 1, 2),
                expected_composite_leaf("bu", "bu", 2, 4),
            ],
        );
        assert_composite_layout(
            "ybu",
            "lerfu word",
            &[
                expected_composite_leaf("y", ".y", 0, 1),
                expected_composite_leaf("bu", "bu", 1, 3),
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_layout_keeps_composite_leaves_next_to_skipped_region() {
        let (layout, errors) = recovered_test_blocks_layout("mi bakni zei kanla ku i do");
        assert_eq!(errors.len(), 1, "{errors:#?}");
        assert_eq!(
            generated_leaf_display_texts(&layout),
            vec!["mi", "bákni", "zeĭ", "kánla", "ku", ".i", "do"]
        );
        let error = only_error_block(&layout);
        assert_eq!(error.raw_text, "ku");
        assert!(
            layout
                .blocks
                .iter()
                .any(|block| !block.is_leaf && block.label == "tanru unit")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_layout_keeps_composite_token_inside_error_region() {
        let (layout, errors) = recovered_test_blocks_layout("mi ku zoi gy house gy i do");
        assert_eq!(errors.len(), 1, "{errors:#?}");
        let error = only_error_block(&layout);
        assert_eq!(error.raw_text, "ku zoi gy house gy");
        assert_eq!(error.display_text, "ku zoi gy house gy");
        assert_eq!(block_byte_range(error), (3, 21));
        assert!(
            generated_leaf_display_texts(&layout).ends_with(&[".i".to_owned(), "do".to_owned()])
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_chain_link_split_keeps_suffix_after_element_for_blocks() {
        let link = new!(BlockTreeNode {
            keep_structural_host: false,
            id: RawSyntaxNodeId(1),
            field_label: None,
            field_index: None,
            node_ids: MetadataBag::single(RawSyntaxNodeId(1)),
            label: "BridiTailContinuation".to_owned(),
            role: GentufaBlockRole::Normal,
            error_index: None,
            token_kind: None,
            ref_markers: MetadataBag::empty(),
            span: Some(test_range(0, 3)),
            items: vec![
                new!(BlockChildItem::Leaf {
                    field_label: None,
                    field_index: None,
                    part: test_leaf_part(2, "gi'e", test_range(0, 1)),
                }),
                new!(BlockChildItem::Node(test_generated_block_node(
                    4,
                    "SelbriSimpleBridiTail",
                    Some("bridi_tail"),
                    test_range(1, 2),
                    "cadzu",
                ))),
                new!(BlockChildItem::Leaf {
                    field_label: None,
                    field_index: None,
                    part: test_leaf_part(3, "do", test_range(2, 3)),
                }),
            ],
            node_types: MetadataBag::single("BridiTailContinuation".to_owned()),
            ancestors: Vec::new(),
            depth: 0,
            raw_text: String::new(),
            leaf_word: None,
        });
        let mut next_id = 10;

        let parts = split_generated_chain_link_block_node(link, "", &mut next_id);

        assert_eq!(parts.len(), 3);
        assert_eq!(parts[0].label, "BridiTailContinuation");
        let data!(BlockChildItem::Leaf { part: p0, .. }) = parts[0].items[0].as_data() else {
            panic!("expected prefix leaf");
        };
        assert_eq!(p0.display_text, "gi'e");
        assert_eq!(parts[1].label, "SelbriSimpleBridiTail");
        assert_eq!(parts[2].label, "BridiTailContinuation");
        let data!(BlockChildItem::Leaf { part: p2, .. }) = parts[2].items[0].as_data() else {
            panic!("expected suffix leaf");
        };
        assert_eq!(p2.display_text, "do");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_layout_keeps_valid_statements_around_skipped_slot() {
        let (layout, errors) = recovered_test_blocks_layout("mi ku i do");
        assert_eq!(errors.len(), 1);

        let mi = normal_leaf_for_raw_text(&layout, "mi");
        let error = only_error_block(&layout);
        let separator = normal_leaf_for_raw_text(&layout, "i");
        let do_block = normal_leaf_for_raw_text(&layout, "do");

        assert_eq!(block_byte_range(mi), (0, 2));
        assert_eq!(block_byte_range(error), (3, 5));
        assert_eq!(error.raw_text, "ku");
        assert_eq!(error.display_text, "ku");
        assert_eq!(error.error_index, Some(0));
        assert_eq!(syntax_error_byte_range(&errors[0]), (3, 5));
        assert_eq!(block_byte_range(do_block), (8, 10));

        assert_eq!(mi.col + mi.col_span, error.col);
        assert_eq!(error.col + error.col_span, separator.col);
        assert_eq!(separator.col + separator.col_span, do_block.col);
        assert_eq!(mi.row, error.row);
        assert!(do_block.row > error.row);
        assert_eq!(mi.ancestors, error.ancestors);
        assert!(
            do_block
                .ancestors
                .iter()
                .any(|ancestor| ancestor == "FollowingParagraphStatement")
        );
        assert!(
            error
                .ancestors
                .iter()
                .all(|ancestor| ancestor != "FollowingParagraphStatement")
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_model_slots_and_rendered_missing_marker_stay_distinct() {
        let source = "mi viska lo";
        let words = segment_words_with_modifiers(source).expect("test source has valid morphology");
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &jbotci_syntax::ParseOptions::default(),
        )
        .expect("an uninterrupted recovered parse returns a tree");
        assert_eq!(recovered.errors.len(), 1);
        // The model keeps one slot per abandoned construct. This offset has one slot,
        // while the bracket renderer can use more than one missing marker for that slot.
        assert_eq!(
            jbotci_tree::RecoveredFieldState::recovery_error_slots(recovered.parse_tree.as_ref()),
            1,
            "the recovered model keeps one slot per abandoned construct"
        );

        let brackets = jbotci_output::pretty_recovered_syntax_brackets_with_options(
            &recovered,
            source,
            jbotci_output::BracketRenderOptions::default(),
        )
        .expect("recovered brackets");
        assert_eq!(brackets, "(mi [víska {lo ‼‼}])");
        assert_eq!(brackets.matches("‼‼").count(), 1);

        let layout = recovered_generated_model_blocks_layout(
            recovered.parse_tree.as_ref(),
            source,
            recovered.errors.len(),
            &Vec::<GentufaBlockAnnotation<()>>::new(),
            &GentufaBlockOptions::default(),
        );

        let mi = normal_leaf_for_raw_text(&layout, "mi");
        let viska = normal_leaf_for_raw_text(&layout, "viska");
        let lo = normal_leaf_for_raw_text(&layout, "lo");
        let markers = error_blocks(&layout);

        assert_eq!(block_byte_range(mi), (0, 2));
        assert_eq!(block_byte_range(viska), (3, 8));
        assert_eq!(block_byte_range(lo), (9, 11));
        assert_eq!(markers.len(), 1, "the blocks projection collapses the run");
        assert_eq!(lo.col + lo.col_span, markers[0].col);
        assert!(viska.col < lo.col);
        for marker in markers {
            assert_eq!(block_byte_range(marker), (11, 11));
            assert!(marker.raw_text.is_empty());
            assert!(marker.display_text.is_empty());
            assert_eq!(marker.error_index, Some(0));
            assert_eq!(marker.row, lo.row);
            assert_eq!(marker.ancestors, lo.ancestors);
            assert_eq!(
                syntax_error_byte_range(&recovered.errors[0]),
                block_byte_range(marker)
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_layout_links_each_skipped_block_to_matching_diagnostic() {
        let source = "mi ku i do ku i mi klama";
        let (layout, errors) = recovered_test_blocks_layout(source);
        let error_blocks = error_blocks(&layout);

        assert_eq!(errors.len(), 2);
        assert_eq!(error_blocks.len(), 2);
        assert_eq!(block_byte_range(error_blocks[0]), (3, 5));
        assert_eq!(block_byte_range(error_blocks[1]), (11, 13));
        assert_eq!(error_blocks[0].raw_text, "ku");
        assert_eq!(error_blocks[1].raw_text, "ku");
        for block in error_blocks {
            let error_index = block.error_index.expect("error block index");
            assert_eq!(
                block_byte_range(block),
                syntax_error_byte_range(&errors[error_index])
            );
        }

        let do_block = normal_leaf_for_raw_text(&layout, "do");
        let klama = normal_leaf_for_raw_text(&layout, "klama");
        assert!(error_blocks_between(&layout, do_block, klama));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn top_level_payload_synthesizes_root_for_multiple_children() {
        let options = GentufaBlockOptions::default();
        let mut collector = GeneratedBlockCollector::<false>::new("mi do", &options, None, None);
        let mut payload = GeneratedBlockPayload::default();
        payload.push_node(test_generated_block_node(
            1,
            "First",
            None,
            test_range(0, 2),
            "mi",
        ));
        payload.push_node(test_generated_block_node(
            2,
            "Second",
            None,
            test_range(3, 5),
            "do",
        ));

        collector.push_payload(payload);
        let root = collector.finish().expect("synthetic root");

        assert_eq!(root.label, "GeneratedSyntaxRoot");
        assert_eq!(root.items.len(), 2);
        assert!(root.items.iter().all(BlockChildItem::is_node));
    }

    #[requires(true)]
    #[ensures(ret.depth == depth)]
    fn test_block_tree_node(depth: usize, leaf_part_count: usize) -> BlockTreeNode {
        new!(BlockTreeNode {
            keep_structural_host: false,
            id: RawSyntaxNodeId(depth),
            field_label: None,
            field_index: None,
            node_ids: MetadataBag::single(RawSyntaxNodeId(depth)),
            label: format!("node-{depth}"),
            role: GentufaBlockRole::Normal,
            error_index: None,
            token_kind: None,
            ref_markers: MetadataBag::empty(),
            span: None,
            items: test_leaf_items(leaf_part_count),
            node_types: MetadataBag::single(format!("Node{depth}")),
            ancestors: Vec::new(),
            depth,
            raw_text: String::new(),
            leaf_word: None,
        })
    }

    #[requires(true)]
    #[ensures(ret.len() == count)]
    fn test_leaf_items(count: usize) -> Vec<BlockChildItem> {
        (0..count)
            .map(|index| {
                new!(BlockChildItem::Leaf {
                    field_label: None,
                    field_index: None,
                    part: new!(BlockLeafPart {
                        origin: new!(BlockLeafOrigin::PlainOther),
                        columns: NonZeroUsize::MIN,
                        id: RawSyntaxNodeId(index),
                        range: Some(new!(WebSourceRange {
                            byte_start: index,
                            byte_end: index + 1,
                            char_start: index,
                            char_end: index + 1,
                        })),
                        role: GentufaBlockRole::Normal,
                        error_index: None,
                        token_kind: token_kind_for_text(&format!("w{index}")),
                        word_key: None,
                        raw_text: format!("w{index}"),
                        display_text: format!("w{index}"),
                    }),
                })
            })
            .collect()
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn generated_test_blocks_layout(source: &str) -> GentufaBlocksLayout {
        let words =
            jbotci_morphology::segment_words_with_modifiers(source).expect("valid morphology");
        let syntax = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &jbotci_syntax::ParseOptions::default(),
        )
        .expect("valid generated syntax");
        generated_model_blocks_layout_with_references(
            &syntax,
            source,
            None,
            None,
            &Vec::<GentufaBlockAnnotation<()>>::new(),
            &GentufaBlockOptions::default(),
        )
    }

    #[requires(true)]
    #[expensive_ensures(ret.0.blocks.iter().all(|block| {
        block.error_index.is_none_or(|error_index| error_index < ret.1.len())
    }))]
    fn recovered_test_blocks_layout(
        source: &str,
    ) -> (GentufaBlocksLayout, Vec<jbotci_syntax::SyntaxError>) {
        let words = segment_words_with_modifiers(source).expect("test source has valid morphology");
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &jbotci_syntax::ParseOptions::default(),
        )
        .expect("an uninterrupted recovered parse returns a tree");
        let layout = recovered_generated_model_blocks_layout(
            recovered.parse_tree.as_ref(),
            source,
            recovered.errors.len(),
            &Vec::<GentufaBlockAnnotation<()>>::new(),
            &GentufaBlockOptions::default(),
        );
        (layout, recovered.errors.clone())
    }

    #[requires(!raw_text.is_empty())]
    #[ensures(ret.is_leaf)]
    #[ensures(ret.role == GentufaBlockRole::Normal)]
    fn normal_leaf_for_raw_text<'layout>(
        layout: &'layout GentufaBlocksLayout,
        raw_text: &str,
    ) -> &'layout GentufaBlock {
        layout
            .blocks
            .iter()
            .find(|block| {
                block.is_leaf
                    && block.role == GentufaBlockRole::Normal
                    && block.raw_text == raw_text
            })
            .unwrap_or_else(|| panic!("missing normal leaf for {raw_text:?}: {layout:#?}"))
    }

    #[requires(true)]
    #[ensures(ret.role == GentufaBlockRole::Error)]
    fn only_error_block(layout: &GentufaBlocksLayout) -> &GentufaBlock {
        let blocks = error_blocks(layout);
        assert_eq!(blocks.len(), 1, "{blocks:#?}");
        blocks[0]
    }

    #[requires(true)]
    #[expensive_ensures(ret.iter().all(|block| block.role == GentufaBlockRole::Error))]
    fn error_blocks(layout: &GentufaBlocksLayout) -> Vec<&GentufaBlock> {
        let mut blocks = layout
            .blocks
            .iter()
            .filter(|block| block.role == GentufaBlockRole::Error)
            .collect::<Vec<_>>();
        blocks.sort_by_key(|block| (block.col, block.row));
        blocks
    }

    #[requires(block.span.is_some())]
    #[ensures(ret.0 <= ret.1)]
    fn block_byte_range(block: &GentufaBlock) -> (usize, usize) {
        let span = block.span.expect("block source range");
        (span.byte_start, span.byte_end)
    }

    #[requires(true)]
    #[ensures(ret.0 <= ret.1)]
    fn syntax_error_byte_range(error: &jbotci_syntax::SyntaxError) -> (usize, usize) {
        match error {
            jbotci_syntax::SyntaxError::Parse {
                byte_start,
                byte_end,
                ..
            } => (*byte_start, *byte_end),
            jbotci_syntax::SyntaxError::InvalidPreparedTokenOrder(error) => {
                (error.byte_start, error.byte_start)
            }
            jbotci_syntax::SyntaxError::NotImplemented
            | jbotci_syntax::SyntaxError::Interrupted => (0, 0),
        }
    }

    #[requires(left.col + left.col_span <= right.col)]
    #[ensures(true)]
    fn error_blocks_between(
        layout: &GentufaBlocksLayout,
        left: &GentufaBlock,
        right: &GentufaBlock,
    ) -> bool {
        error_blocks(layout).iter().any(|block| {
            left.col + left.col_span <= block.col && block.col + block.col_span <= right.col
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn generated_leaf_display_texts(layout: &GentufaBlocksLayout) -> Vec<String> {
        layout
            .blocks
            .iter()
            .filter(|block| block.is_leaf && !block.role.is_elided())
            .map(|block| block.display_text.clone())
            .collect()
    }

    #[requires(!raw_text.is_empty() && !display_text.is_empty())]
    #[requires(byte_start < byte_end)]
    #[ensures(ret.raw_text == raw_text && ret.display_text == display_text)]
    fn expected_composite_leaf(
        raw_text: &'static str,
        display_text: &'static str,
        byte_start: usize,
        byte_end: usize,
    ) -> ExpectedCompositeLeaf {
        new!(ExpectedCompositeLeaf {
            raw_text,
            display_text,
            byte_start,
            byte_end,
        })
    }

    #[requires(!source.is_empty() && !construct_label.is_empty() && !expected.is_empty())]
    #[ensures(true)]
    fn assert_composite_layout(
        source: &str,
        construct_label: &str,
        expected: &[ExpectedCompositeLeaf],
    ) {
        let layout = generated_test_blocks_layout(source);
        let mut leaves = layout
            .blocks
            .iter()
            .filter(|block| block.is_leaf && block.role.is_normal())
            .collect::<Vec<_>>();
        leaves.sort_by_key(|block| (block.col, block.row));
        assert_eq!(leaves.len(), expected.len(), "{layout:#?}");
        for (block, expected) in leaves.into_iter().zip(expected) {
            assert_eq!(block.raw_text, expected.raw_text);
            assert_eq!(block.display_text, expected.display_text);
            assert_eq!(
                block.span,
                Some(new!(WebSourceRange {
                    byte_start: expected.byte_start,
                    byte_end: expected.byte_end,
                    char_start: expected.byte_start,
                    char_end: expected.byte_end,
                }))
            );
        }
        assert!(
            layout
                .blocks
                .iter()
                .any(|block| !block.is_leaf && block.label == construct_label),
            "missing composite construct {construct_label:?}: {layout:#?}"
        );
    }

    #[requires(byte_start <= byte_end)]
    #[ensures(ret.byte_start == byte_start)]
    fn test_range(byte_start: usize, byte_end: usize) -> WebSourceRange {
        new!(WebSourceRange {
            byte_start,
            byte_end,
            char_start: byte_start,
            char_end: byte_end,
        })
    }

    #[requires(!display_text.is_empty())]
    #[requires(range.byte_start <= range.byte_end)]
    #[ensures(ret.display_text == display_text)]
    fn test_leaf_part(id: usize, display_text: &str, range: WebSourceRange) -> BlockLeafPart {
        new!(BlockLeafPart {
            origin: new!(BlockLeafOrigin::PlainOther),
            columns: NonZeroUsize::MIN,
            id: RawSyntaxNodeId(id),
            range: Some(range),
            role: GentufaBlockRole::Normal,
            error_index: None,
            token_kind: token_kind_for_text(display_text),
            word_key: None,
            raw_text: display_text.to_owned(),
            display_text: display_text.to_owned(),
        })
    }

    #[requires(!label.is_empty() && !display_text.is_empty())]
    #[requires(range.byte_start <= range.byte_end)]
    #[ensures(ret.label == label)]
    fn test_generated_block_node(
        id: usize,
        label: &str,
        field_label: Option<&'static str>,
        range: WebSourceRange,
        display_text: &str,
    ) -> BlockTreeNode {
        new!(BlockTreeNode {
            keep_structural_host: false,
            id: RawSyntaxNodeId(id),
            field_label,
            field_index: None,
            node_ids: MetadataBag::single(RawSyntaxNodeId(id)),
            label: label.to_owned(),
            role: GentufaBlockRole::Normal,
            error_index: None,
            token_kind: token_kind_for_text(display_text),
            ref_markers: MetadataBag::empty(),
            span: Some(range),
            items: vec![new!(BlockChildItem::Leaf {
                field_label: None,
                field_index: None,
                part: test_leaf_part(id + 100, display_text, range),
            })],
            node_types: MetadataBag::single(label.to_owned()),
            ancestors: Vec::new(),
            depth: 0,
            raw_text: display_text.to_owned(),
            leaf_word: Some(display_text.to_owned()),
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn metadata_bag_deduplication_preserves_exact_insertion_order_across_donors_and_collapse() {
        let mut parent_bag = MetadataBag::from_vec(vec![10usize, 20, 10]);
        let mut donor_a = MetadataBag::from_vec(vec![20usize, 30]);
        let donor_b = MetadataBag::from_vec(vec![40usize, 10, 50]);
        let mut child_bag = MetadataBag::from_vec(vec![30usize, 60]);
        let grandchild_bag = MetadataBag::from_vec(vec![60usize, 70, 20]);

        let mut moves = 0usize;
        let mut cmps = 0usize;
        donor_a.append(donor_b, &mut moves);
        parent_bag.append(donor_a, &mut moves);
        child_bag.append(grandchild_bag, &mut moves);
        parent_bag.append(child_bag, &mut moves);
        assert_eq!(parent_bag.first(), Some(&10));
        assert!(!parent_bag.is_finalized());

        parent_bag.finalize_unique(&mut cmps, &mut moves);
        assert!(parent_bag.is_finalized());
        assert_eq!(
            parent_bag.as_finalized_slice(),
            &[10, 20, 30, 40, 50, 60, 70]
        );
    }
}
