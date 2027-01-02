//! Borrowed semantic reference overlay for syntax trees.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU8;
use std::sync::Arc;

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, invariant, new, requires};
use jbotci_dictionary::{
    LookupKey,
    places::{
        DefinitionPlaceMap, DefinitionPlaceSegmentData,
        definition_place_segments_for_definition_line,
    },
};
use jbotci_interrupt::CancellationToken;
use jbotci_morphology::{Cmavo, Word, WordLike, WordLikeData};
use jbotci_source::{SourceId, SourceSpan};
use jbotci_syntax::generated_model::{
    self as generated, AtomRef as GeneratedSyntaxAtomRef, NodeRef as GeneratedSyntaxNodeRef,
    TextSyntax as GeneratedTextSyntax, TreeNode as GeneratedSyntaxTreeNode,
    TreeWalkable as GeneratedSyntaxTreeWalkable, TreeWalker as GeneratedSyntaxTreeWalker,
};
use smallvec::{SmallVec, smallvec};

use jbotci_syntax::tree::{Token, WithFreeModifiers};
use jbotci_tree::TreeVisitor;
use serde::{Deserialize, Serialize};
use thiserror::Error;

use crate::generated_term_view::{
    GeneratedAssociationPayloadRef, GeneratedBoundSumtiTailRef, GeneratedBridiTailBoJointRef,
    GeneratedBridiTailBoJointWithoutTailTermsRef, GeneratedLinkedSumtiRef,
    GeneratedSelbriBridiTailRef, GeneratedSelbriBridiTailWithoutTailTermsRef,
    GeneratedSimpleTermRef, bound_term_continuation_operand,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct RawSyntaxNodeId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct TextNodeId(pub RawSyntaxNodeId);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct StatementNodeId(pub RawSyntaxNodeId);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct BridiNodeId(pub RawSyntaxNodeId);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct SelbriNodeId(pub RawSyntaxNodeId);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct TanruUnitNodeId(pub RawSyntaxNodeId);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct TermNodeId(pub RawSyntaxNodeId);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct SumtiNodeId(pub RawSyntaxNodeId);

#[invariant(leaf_start <= leaf_end)]
#[invariant(first_source_span.is_some() == last_source_span.is_some())]
#[invariant(first_source_span.as_ref().zip(last_source_span.as_ref()).is_none_or(|(first, last)| first.byte_start <= last.byte_start
    && first.char_start <= last.char_start))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SyntaxNodeMetadata {
    pub id: RawSyntaxNodeId,
    pub parent: Option<RawSyntaxNodeId>,
    pub preorder: usize,
    pub depth: usize,
    pub leaf_start: usize,
    pub leaf_end: usize,
    pub first_source_span: Option<SourceSpan>,
    pub last_source_span: Option<SourceSpan>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct SelbriPlaceFrameId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct SumtiPlaceAssignmentId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[invariant(true)]
pub struct ReferenceEdgeId(pub usize);

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "kebab-case")]
#[invariant(::Numbered(_) => true)]
#[invariant(::Modal(_) => true)]
#[invariant(::PlaceQuestion => true)]
pub enum PlaceSlot {
    Numbered(NonZeroU8),
    Modal(Option<RawSyntaxNodeId>),
    PlaceQuestion,
    Fai,
}

impl PlaceSlot {
    #[requires(place > 0)]
    #[ensures(ret.is_some())]
    pub fn numbered(place: u8) -> Option<Self> {
        NonZeroU8::new(place).map(PlaceSlot::Numbered)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn numbered_index(self) -> Option<u8> {
        match self {
            PlaceSlot::Numbered(place) => Some(place.get()),
            PlaceSlot::Modal(_) | PlaceSlot::PlaceQuestion | PlaceSlot::Fai => None,
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn numbered_slot(place: NonZeroU8) -> PlaceSlot {
    PlaceSlot::Numbered(place)
}

#[requires(true)]
#[ensures(true)]
fn modal_slot(tag: Option<RawSyntaxNodeId>) -> PlaceSlot {
    PlaceSlot::Modal(tag)
}

#[requires(true)]
#[ensures(true)]
fn place_question_slot() -> PlaceSlot {
    PlaceSlot::PlaceQuestion
}

#[requires(true)]
#[ensures(true)]
fn fai_slot() -> PlaceSlot {
    PlaceSlot::Fai
}

#[requires(true)]
#[ensures(true)]
fn propagation_none() -> PlaceFramePropagation {
    PlaceFramePropagation::None
}

#[requires(true)]
#[ensures(true)]
fn propagation_forward(inner: SelbriPlaceFrameId) -> PlaceFramePropagation {
    PlaceFramePropagation::Forward { inner }
}

#[requires(true)]
#[ensures(true)]
fn propagation_conversion(
    inner: SelbriPlaceFrameId,
    converted_place: NonZeroU8,
) -> PlaceFramePropagation {
    PlaceFramePropagation::Conversion {
        inner,
        converted_place,
    }
}

#[requires(true)]
#[ensures(true)]
fn propagation_jai(inner: SelbriPlaceFrameId) -> PlaceFramePropagation {
    PlaceFramePropagation::Jai { inner }
}

#[requires(true)]
#[ensures(true)]
fn propagation_connective_branches(branches: Vec<SelbriPlaceFrameId>) -> PlaceFramePropagation {
    PlaceFramePropagation::ConnectiveBranches { branches }
}

#[requires(true)]
#[ensures(true)]
fn propagation_compound(
    head: SelbriPlaceFrameId,
    modifiers: Vec<SelbriPlaceFrameId>,
) -> PlaceFramePropagation {
    PlaceFramePropagation::Compound { head, modifiers }
}

#[requires(true)]
#[ensures(true)]
fn propagation_co(
    leading: SelbriPlaceFrameId,
    trailing: SelbriPlaceFrameId,
) -> PlaceFramePropagation {
    PlaceFramePropagation::Co { leading, trailing }
}

#[requires(true)]
#[ensures(true)]
fn target_resolved_node(node: RawSyntaxNodeId) -> ReferenceTarget {
    ReferenceTarget::ResolvedNode(node)
}

#[requires(!reason.is_empty())]
#[ensures(true)]
fn target_unresolved(reason: &str) -> ReferenceTarget {
    ReferenceTarget::Unresolved(reason.to_owned())
}

#[requires(true)]
#[ensures(true)]
fn target_vague(kind: VagueReferenceKind) -> ReferenceTarget {
    ReferenceTarget::Vague(kind)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub enum PlaceFrameKind {
    Bridi,
    BridiTail,
    BaseSelbri,
    TanruUnit,
    Converted,
    JaiConverted,
    LinkedUnit,
    ConnectiveBranching,
    Compound,
    CoInverted,
    Forwarding,
    Abstraction,
    Unknown,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[invariant(::Forward => true)]
#[invariant(::Conversion => true)]
#[invariant(::Jai => true)]
#[invariant(::ConnectiveBranches => true)]
#[invariant(::Compound => true)]
#[invariant(::Co => true)]
pub enum PlaceFramePropagation {
    None,
    Forward {
        inner: SelbriPlaceFrameId,
    },
    Conversion {
        inner: SelbriPlaceFrameId,
        converted_place: NonZeroU8,
    },
    Jai {
        inner: SelbriPlaceFrameId,
    },
    ConnectiveBranches {
        branches: Vec<SelbriPlaceFrameId>,
    },
    Compound {
        head: SelbriPlaceFrameId,
        modifiers: Vec<SelbriPlaceFrameId>,
    },
    Co {
        leading: SelbriPlaceFrameId,
        trailing: SelbriPlaceFrameId,
    },
}

#[invariant(selbri.is_none() || tanru_unit.is_none())]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SelbriPlaceFrame {
    pub id: SelbriPlaceFrameId,
    pub node: RawSyntaxNodeId,
    pub kind: PlaceFrameKind,
    pub selbri: Option<SelbriNodeId>,
    pub tanru_unit: Option<TanruUnitNodeId>,
    pub propagation: PlaceFramePropagation,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub enum AssignmentSource {
    SequentialTerm,
    FaTerm,
    ModalTerm,
    LinkedSumti,
    CoSeltauTerm,
    TermsetBranch,
    SharedHeadTerm,
    SharedTailTerm,
    Propagated,
}

#[requires(true)]
#[ensures(matches!(
    ret,
    AssignmentSource::SharedHeadTerm | AssignmentSource::SharedTailTerm | AssignmentSource::Propagated
))]
fn propagated_assignment_source(source: AssignmentSource) -> AssignmentSource {
    match source {
        AssignmentSource::SharedHeadTerm | AssignmentSource::SharedTailTerm => source,
        AssignmentSource::SequentialTerm
        | AssignmentSource::FaTerm
        | AssignmentSource::ModalTerm
        | AssignmentSource::LinkedSumti
        | AssignmentSource::CoSeltauTerm
        | AssignmentSource::TermsetBranch
        | AssignmentSource::Propagated => AssignmentSource::Propagated,
    }
}

#[invariant(term.is_some() || matches!(source, AssignmentSource::LinkedSumti | AssignmentSource::Propagated))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct SumtiPlaceAssignment {
    pub id: SumtiPlaceAssignmentId,
    pub frame: SelbriPlaceFrameId,
    pub slot: PlaceSlot,
    pub sumti: SumtiNodeId,
    pub term: Option<TermNodeId>,
    pub source: AssignmentSource,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub enum ReferenceKind {
    SumtiAssociation,
    RelativePhraseHead,
    RelativePhraseArgument,
    ProBridiAssignment,
    Koha,
    Ri,
    Cehu,
    Letter,
    Ra,
    Ru,
    Keha,
    VohaSeries,
    DaSeries,
    BrodaSeries,
    GohaSeries,
    PlaceSelection,
    Utterance,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub enum VagueReferenceKind {
    DistantSumti,
    Bridi,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", content = "value", rename_all = "kebab-case")]
#[invariant(::ResolvedNode(_) => true)]
#[invariant(::ResolvedFrame(_) => true)]
#[invariant(::AmbiguousNodes(_) => true)]
#[invariant(::Unresolved(_) => true)]
#[invariant(::Vague(_) => true)]
pub enum ReferenceTarget {
    ResolvedNode(RawSyntaxNodeId),
    ResolvedFrame(SelbriPlaceFrameId),
    AmbiguousNodes(Vec<RawSyntaxNodeId>),
    Unresolved(String),
    Vague(VagueReferenceKind),
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum ReferenceRule {
    #[serde(rename = "di'e refers to the following utterance when one is present")]
    DiheFollowingWhenPresent,
    #[serde(rename = "di'e refers to the following utterance")]
    DiheFollowing,
    #[serde(rename = "prenex CEI assignment binds the following bridi")]
    PrenexCeiAssignment,
    #[serde(
        rename = "letteral pro-sumti resolves to the latest sumti with the same initial string"
    )]
    LetteralProSumtiLatestInitial,
    #[serde(rename = "GOI relative clause equates its sumti with the relative-clause head")]
    GoiEquatesHead,
    #[serde(rename = "GOI assigns the relative-clause head pro-sumti to its sumti")]
    GoiAssignsHeadProSumti,
    #[serde(rename = "GOI relative phrase marker relates x1 to the relative-clause head")]
    GoiX1RelativeHead,
    #[serde(rename = "GOI relative phrase marker relates x2 to the attached sumti")]
    GoiX2AttachedSumti,
    #[serde(rename = "CEI assigns a pro-bridi word to the enclosing bridi")]
    CeiAssignsEnclosingBridi,
    CeiAssignsDescriptionRelation,
    #[serde(rename = "wrapped ri exposes the complete sumti as a reference source")]
    WrappedRiReferenceSource,
    #[serde(rename = "wrapped ke'a exposes the complete sumti as a reference source")]
    WrappedKehaReferenceSource,
    #[serde(rename = "ri repeats the previous complete sumti")]
    RiPreviousSumti,
    #[serde(rename = "ce'u refers to the current abstraction")]
    CehuCurrentAbstraction,
    #[serde(rename = "ra is intentionally vague and is not resolved heuristically")]
    RaVague,
    #[serde(rename = "ru is intentionally vague and is not resolved heuristically")]
    RuVague,
    #[serde(rename = "ke'a refers to the current relative-clause head")]
    KehaCurrentRelativeHead,
    #[serde(
        rename = "utterance pro-sumti resolves to a neighboring utterance when determined by form"
    )]
    NeighborUtteranceByForm,
    // Legacy wire name. The current bridi here is the sentence's outer bridi (CLL §7.8).
    #[serde(rename = "vo'a-series refers to a place of the current bridi")]
    VohaCurrentBridiPlace,
    #[serde(rename = "later da/de/di mentions refer to the active variable binding")]
    DaActiveVariableBinding,
    #[serde(rename = "KOhA resolves through an explicit GOI binding")]
    KohaGoiBinding,
    #[serde(rename = "go'i repeats the previous bridi")]
    GohiPreviousBridi,
    GohiByRecency,
    #[serde(rename = "the description selects a place of a reused bridi")]
    SelectedBridiPlace,
    #[serde(rename = "go'e repeats the second-prior bridi")]
    GoheSecondPriorBridi,
    #[serde(rename = "this GOhA form is context-sensitive and is not resolved heuristically")]
    GohaUnresolvedContextSensitive,
    #[serde(rename = "nei refers to the current bridi")]
    NeiCurrentBridi,
    #[serde(rename = "no'a refers to an outer bridi")]
    NohaOuterBridi,
    #[serde(rename = "prenex binding resolves this pro-selbri word")]
    PrenexBindingProSelbri,
    #[serde(rename = "CEI binding resolves this pro-bridi word")]
    CeiBindingProBridi,
    #[serde(rename = "CEI binding resolves this broda-series bridi")]
    CeiBindingBroda,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ReferenceEdge {
    pub id: ReferenceEdgeId,
    pub kind: ReferenceKind,
    pub source: RawSyntaxNodeId,
    pub target: ReferenceTarget,
    pub rule: ReferenceRule,
}

#[invariant(::NumberedPlaceExhausted { .. } => true)]
#[invariant(::Interrupted => true)]
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum ReferenceAnalysisError {
    #[error("syntax index did not contain the root text node")]
    MissingRootNode,
    #[error("cannot assign another numbered place after place 255")]
    NumberedPlaceExhausted { frame: SelbriPlaceFrameId },
    /// The cancellation flag stopped the walk. No partial analysis is returned.
    #[error("computation interrupted")]
    Interrupted,
}

#[derive(Debug)]
#[invariant(true)]
pub struct GeneratedReferenceAnalysis<'tree> {
    pub syntax_index: GeneratedSyntaxIndex<'tree>,
    pub place_analysis: PlaceAnalysis,
    pub discourse_references: DiscourseReferences,
    link_masks: LinkMasks,
}

impl<'tree> GeneratedReferenceAnalysis<'tree> {
    /// Return the dictionary number selected by exposed x1 of a single selbri.
    /// A branch point or a missing place has no single dictionary number.
    /// The lookup creates no argument or marker (CLL §5.7 and int19h/cll#658).
    #[requires(true)]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|n| n.is_none()) || self.place_analysis.frame(frame).is_some())]
    pub fn implicit_head_number(
        &self,
        frame: SelbriPlaceFrameId,
    ) -> Result<Option<NonZeroU8>, ReferenceAnalysisError> {
        let frames = self.place_analysis.frames();
        if frame.0 >= frames.len() {
            return Ok(None);
        }
        let ends = mapped_places(
            frames,
            &self.link_masks,
            FramePlace {
                frame,
                slot: numbered_slot(NonZeroU8::MIN),
            },
        )?;
        let [place] = ends.as_slice() else {
            return Ok(None);
        };
        let base = &frames[place.frame.0];
        if !matches!(base.propagation, PlaceFramePropagation::None) {
            return Ok(None);
        }
        let PlaceSlot::Numbered(rank) = place.slot else {
            return Ok(None);
        };
        Ok(base_place_available(&self.syntax_index, base, rank).then_some(rank))
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn analyze(
        syntax: &'tree GeneratedTextSyntax,
        features: jbotci_dialect::DialectFeatureSet,
        cancellation: &CancellationToken,
    ) -> Result<Self, ReferenceAnalysisError> {
        analyze_generated_references(syntax, features, cancellation)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn fixture_projection(&self) -> ReferenceFixtureProjection {
        ReferenceFixtureProjection::from_generated_analysis(self)
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|text| !text.is_empty()) || ret.is_err())]
    pub fn fixture_projection_json(&self) -> Result<String, serde_json::Error> {
        serde_json::to_string(&self.fixture_projection())
    }
}

type Mask = [u64; 4];

// A wrapper can change which places are taken. Keep the way back to
// the incoming row so a shared argument follows only its own branch.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct Row {
    taken: Mask,
    inner: Mask,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RowState {
    Pending,
    Active,
    Complete,
}

type LinkMasks = HashMap<SelbriPlaceFrameId, SmallVec<[[u64; 4]; 1]>>;

// One step in the frame graph. Implicit heads use the same route as
// written arguments, without adding an assignment to any frame.
#[requires(place.frame.0 < frames.len())]
#[ensures(ret.as_ref().is_ok_and(|inner|inner.iter().all(|p|p.frame.0 < place.frame.0)) || ret.is_err())]
fn inner_places(
    frames: &[SelbriPlaceFrame],
    link_masks: &LinkMasks,
    place: FramePlace,
) -> Result<SmallVec<[FramePlace; 1]>, ReferenceAnalysisError> {
    let FramePlace { frame, mut slot } = place;
    let inner = match &frames[frame.0].propagation {
        PlaceFramePropagation::None | PlaceFramePropagation::ConnectiveBranches { .. } => {
            return Ok(SmallVec::new());
        }
        PlaceFramePropagation::Forward { inner } => {
            if let (PlaceSlot::Numbered(rank), Some(mask)) = (slot, link_masks.get(&frame)) {
                let mut results = SmallVec::new();
                for filled in mask {
                    let rank = clear_place(filled, NonZeroU8::MIN, rank)
                        .ok_or(ReferenceAnalysisError::NumberedPlaceExhausted { frame })?;
                    let next = FramePlace {
                        frame: *inner,
                        slot: numbered_slot(rank),
                    };
                    if !results.contains(&next) {
                        results.push(next);
                    }
                }
                return Ok(results);
            }
            *inner
        }
        PlaceFramePropagation::Conversion {
            inner,
            converted_place,
        } => {
            slot = convert_slot(slot, *converted_place);
            *inner
        }
        PlaceFramePropagation::Jai { inner } => {
            match slot {
                PlaceSlot::Fai => slot = numbered_slot(NonZeroU8::MIN),
                PlaceSlot::Numbered(p) if p.get() > 1 => {}
                _ => return Ok(SmallVec::new()),
            }
            *inner
        }
        PlaceFramePropagation::Compound { head, .. } => *head,
        PlaceFramePropagation::Co { leading, .. } => *leading,
    };
    Ok(smallvec![FramePlace { frame: inner, slot }])
}

// Stop at a join or a terminal word. Different masks can expose the
// same rank, so merge the paths again after each wrapper.
#[requires(start.frame.0 < frames.len())]
#[expensive_ensures(ret.as_ref().map_or(true,|ends|ends.iter().enumerate().all(|(i,e)|!ends[..i].contains(e))))]
fn mapped_places(
    frames: &[SelbriPlaceFrame],
    masks: &LinkMasks,
    start: FramePlace,
) -> Result<SmallVec<[FramePlace; 1]>, ReferenceAnalysisError> {
    let mut level: SmallVec<[FramePlace; 1]> = smallvec![start];
    let mut ends = SmallVec::new();
    while !level.is_empty() {
        let mut next: SmallVec<[FramePlace; 1]> = SmallVec::new();
        for p in level {
            let inner = inner_places(frames, masks, p)?;
            if inner.is_empty() {
                ends.push(p);
            }
            for child in inner {
                if !next.contains(&child) {
                    next.push(child);
                }
            }
        }
        level = next;
    }
    Ok(ends)
}

// Only a projection needs an arity check. Written arguments keep their
// assignments even when the dictionary lists fewer places.
#[requires(true)]
#[ensures(true)]
fn base_place_available(
    index: &GeneratedSyntaxIndex<'_>,
    base: &SelbriPlaceFrame,
    rank: NonZeroU8,
) -> bool {
    // CLL §§11.2–11.13. The full definitions in §11.3 give pu'u
    // and zu'o a second place that the summary table omits.
    if let Some(GeneratedSyntaxNodeRef::AbstractionTanruUnitSyntax(unit)) = index.node(base.node) {
        if !unit.abstractor_connections.is_empty() {
            return true;
        }
        return match unit.nu.value.cmavo() {
            Some(Cmavo::Nu | Cmavo::Ka | Cmavo::Muhe | Cmavo::Zahi) => rank.get() == 1,
            Some(
                Cmavo::Ni
                | Cmavo::Jei
                | Cmavo::Lihi
                | Cmavo::Siho
                | Cmavo::Duhu
                | Cmavo::Suhu
                | Cmavo::Puhu
                | Cmavo::Zuho,
            ) => rank.get() <= 2,
            _ => true,
        };
    }
    let Some(GeneratedSyntaxNodeRef::TanruUnitAtomBaseSyntaxWordTanruUnit(
        generated::TanruUnitAtomBaseSyntax::WordTanruUnit(unit),
    )) = index.node(base.node)
    else {
        return true;
    };
    let data!(WordLike::PlainWord(word)) = unit.0.value.core_word().as_data() else {
        return true;
    };
    let key = LookupKey::from_stored(word.phonemes().as_str());
    jbotci_dictionary_data::english()
        .lookup_word(&key)
        .and_then(|entry| declared_arity(entry.definition))
        .is_none_or(|limit| usize::from(rank.get()) <= limit)
}

#[requires(true)]
#[ensures(ret.is_none_or(|limit|limit>0))]
fn declared_arity(definition: &str) -> Option<usize> {
    let map = DefinitionPlaceMap::from_definition(definition);
    let mut places = HashSet::new();
    for line in definition.lines() {
        for segment in definition_place_segments_for_definition_line(line, &map) {
            if let data!(DefinitionPlaceSegment::Place(p)) = segment.as_data() {
                places.insert(*p);
            }
        }
    }
    // Place numbers are positive. A gap leaves the row open.
    let last = *places.iter().max()?;
    (last == places.len()).then_some(last)
}

/// Index the tree and walk places and discourse references until `cancellation` is set.
///
/// A set flag returns [`ReferenceAnalysisError::Interrupted`] and drops the
/// partial index, place frames, and edges. Those values live only in this call.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|analysis| analysis.syntax_index.node_count() > 0) || ret.is_err())]
pub fn analyze_generated_references<'tree>(
    syntax: &'tree GeneratedTextSyntax,
    features: jbotci_dialect::DialectFeatureSet,
    cancellation: &CancellationToken,
) -> Result<GeneratedReferenceAnalysis<'tree>, ReferenceAnalysisError> {
    // A flag that is already set must not start the index walk.
    if cancellation.is_cancelled_entry() {
        return Err(ReferenceAnalysisError::Interrupted);
    }
    let syntax_index = GeneratedSyntaxIndex::new(syntax, cancellation)?;
    if cancellation.is_cancelled_entry() {
        return Err(ReferenceAnalysisError::Interrupted);
    }
    let mut builder = GeneratedPlaceAnalysisBuilder::new(&syntax_index, features, cancellation);
    {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "semantics.place",
        ));
        GeneratedSyntaxTreeWalkable::walk_with(syntax, &mut builder);
    }
    let mut discourse = GeneratedDiscourseReferenceBuilder::new(builder);
    {
        let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "semantics.discourse",
        ));
        GeneratedSyntaxTreeWalkable::walk_with(syntax, &mut discourse);
    }
    let (place_analysis, link_masks, discourse_references) = discourse.finish()?;
    Ok(GeneratedReferenceAnalysis {
        syntax_index,
        place_analysis,
        discourse_references,
        link_masks,
    })
}

#[derive(Debug, Default, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct PlaceAnalysis {
    frames: Vec<SelbriPlaceFrame>,
    frame_ids_by_node: HashMap<RawSyntaxNodeId, Vec<SelbriPlaceFrameId>>,
    assignments: Vec<SumtiPlaceAssignment>,
    assignment_ids_by_sumti: HashMap<SumtiNodeId, Vec<SumtiPlaceAssignmentId>>,
    assignment_ids_by_term: HashMap<TermNodeId, Vec<SumtiPlaceAssignmentId>>,
    assignment_ids_by_frame: HashMap<SelbriPlaceFrameId, Vec<SumtiPlaceAssignmentId>>,
    assignment_ids_by_frame_slot:
        HashMap<(SelbriPlaceFrameId, PlaceSlot), Vec<SumtiPlaceAssignmentId>>,
}

impl PlaceAnalysis {
    #[requires(true)]
    #[ensures(true)]
    pub fn frames(&self) -> &[SelbriPlaceFrame] {
        &self.frames
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn frame(&self, id: SelbriPlaceFrameId) -> Option<&SelbriPlaceFrame> {
        self.frames.get(id.0)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn frames_for_node(&self, node: RawSyntaxNodeId) -> &[SelbriPlaceFrameId] {
        self.frame_ids_by_node
            .get(&node)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn assignments(&self) -> &[SumtiPlaceAssignment] {
        &self.assignments
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn assignment(&self, id: SumtiPlaceAssignmentId) -> Option<&SumtiPlaceAssignment> {
        self.assignments.get(id.0)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn assignments_for_frame(&self, frame: SelbriPlaceFrameId) -> &[SumtiPlaceAssignmentId] {
        self.assignment_ids_by_frame
            .get(&frame)
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn assignments_for_frame_slot(
        &self,
        frame: SelbriPlaceFrameId,
        slot: PlaceSlot,
    ) -> &[SumtiPlaceAssignmentId] {
        self.assignment_ids_by_frame_slot
            .get(&(frame, slot))
            .map(Vec::as_slice)
            .unwrap_or(&[])
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn first_argument_for_place(
        &self,
        frame: SelbriPlaceFrameId,
        slot: PlaceSlot,
    ) -> Option<SumtiNodeId> {
        self.assignments_for_frame_slot(frame, slot)
            .first()
            .and_then(|id| self.assignment(*id))
            .map(|assignment| assignment.sumti)
    }
}

/// The base of a reused predicate. The assignment itself keeps the
/// frame and rank at the use (CLL §§7.5–7.6 and int19h/cll#658).
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
pub struct UseProjection {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub promoted_tag: Option<RawSyntaxNodeId>,
    pub origin: SelbriPlaceFrameId,
    pub place: NonZeroU8,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct DiscourseReferences {
    #[serde(default, skip_serializing_if = "HashMap::is_empty")]
    projections: HashMap<SumtiPlaceAssignmentId, Vec<UseProjection>>,
    edges: Vec<ReferenceEdge>,
}

#[invariant(byte_start <= byte_end)]
#[invariant(char_start <= char_end)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SyntaxSpanKey {
    pub source_id: Option<SourceId>,
    pub byte_start: usize,
    pub byte_end: usize,
    pub char_start: usize,
    pub char_end: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct FixtureSpanKey {
    pub offset: usize,
    pub length: usize,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct ReferenceFixtureProjection {
    pub frames: Vec<FixturePlaceFrame>,
    pub assignments: Vec<FixtureSumtiAssignment>,
    pub selbri_places: Vec<FixtureSelbriPlace>,
    pub references: Vec<FixtureReferenceEdge>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct FixturePlaceFrame {
    pub index: usize,
    pub node: FixtureSpanKey,
    pub kind: PlaceFrameKind,
    pub selbri: Option<FixtureSpanKey>,
    pub tanru_unit: Option<FixtureSpanKey>,
    pub propagation: FixturePlaceFramePropagation,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[invariant(::Forward => true)]
#[invariant(::Conversion => true)]
#[invariant(::Jai => true)]
#[invariant(::ConnectiveBranches => true)]
#[invariant(::Compound => true)]
#[invariant(::Co => true)]
pub enum FixturePlaceFramePropagation {
    None,
    Forward { inner: usize },
    Conversion { inner: usize, converted_place: u8 },
    Jai { inner: usize },
    ConnectiveBranches { branches: Vec<usize> },
    Compound { head: usize, modifiers: Vec<usize> },
    Co { leading: usize, trailing: usize },
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[invariant(::Numbered => true)]
#[invariant(::Modal => true)]
#[invariant(::PlaceQuestion => true)]
pub enum FixturePlaceSlot {
    Numbered { place: u8 },
    Modal { tag: Option<FixtureSpanKey> },
    PlaceQuestion,
    Fai,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct FixtureSumtiAssignment {
    pub frame: usize,
    pub frame_node: FixtureSpanKey,
    pub selbri: Option<FixtureSpanKey>,
    pub tanru_unit: Option<FixtureSpanKey>,
    pub slot: FixturePlaceSlot,
    pub sumti: FixtureSpanKey,
    pub term: Option<FixtureSpanKey>,
    pub source: AssignmentSource,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub projection: Option<UseProjection>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub routes: Option<Vec<UseProjection>>,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct FixtureSelbriPlace {
    pub frame: usize,
    pub selbri: FixtureSpanKey,
    pub place: u8,
    pub sumti: FixtureSpanKey,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
#[invariant(true)]
pub struct FixtureReferenceEdge {
    pub kind: ReferenceKind,
    pub source: FixtureSpanKey,
    pub target: FixtureReferenceTarget,
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "kebab-case")]
#[invariant(::ResolvedNode => true)]
#[invariant(::ResolvedFrame => true)]
#[invariant(::AmbiguousNodes => true)]
#[invariant(::Unresolved => true)]
#[invariant(::Vague => true)]
pub enum FixtureReferenceTarget {
    ResolvedNode {
        node: FixtureSpanKey,
    },
    ResolvedFrame {
        frame: usize,
        frame_node: FixtureSpanKey,
    },
    AmbiguousNodes {
        nodes: Vec<FixtureSpanKey>,
    },
    Unresolved {
        reason: String,
    },
    Vague {
        vague_kind: VagueReferenceKind,
    },
}

impl ReferenceFixtureProjection {
    #[requires(true)]
    #[ensures(true)]
    pub fn from_generated_analysis(analysis: &GeneratedReferenceAnalysis<'_>) -> Self {
        let mut frames = analysis
            .place_analysis
            .frames()
            .iter()
            .filter_map(|frame| generated_fixture_frame(analysis, frame))
            .collect::<Vec<_>>();
        frames.sort();

        let mut assignments = analysis
            .place_analysis
            .assignments()
            .iter()
            .filter_map(|assignment| generated_fixture_assignment(analysis, assignment))
            .collect::<Vec<_>>();
        assignments.sort();

        let mut selbri_places = analysis
            .place_analysis
            .assignments()
            .iter()
            .filter_map(|assignment| generated_fixture_relation_place(analysis, assignment))
            .collect::<Vec<_>>();
        selbri_places.sort();
        selbri_places.dedup();

        let mut references = analysis
            .discourse_references
            .edges()
            .iter()
            .filter_map(|edge| generated_fixture_reference_edge(analysis, edge))
            .collect::<Vec<_>>();
        references.sort();

        Self {
            frames,
            assignments,
            selbri_places,
            references,
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_fixture_frame(
    analysis: &GeneratedReferenceAnalysis<'_>,
    frame: &SelbriPlaceFrame,
) -> Option<FixturePlaceFrame> {
    Some(FixturePlaceFrame {
        index: frame.id.0,
        node: fixture_span_key_for_generated_node(&analysis.syntax_index, frame.node)?,
        kind: frame.kind,
        selbri: frame.selbri.and_then(|selbri| {
            fixture_span_key_for_generated_node(&analysis.syntax_index, selbri.0)
        }),
        tanru_unit: frame.tanru_unit.and_then(|tanru_unit| {
            fixture_span_key_for_generated_node(&analysis.syntax_index, tanru_unit.0)
        }),
        propagation: fixture_frame_propagation(&frame.propagation),
    })
}

#[requires(true)]
#[ensures(true)]
fn fixture_frame_propagation(propagation: &PlaceFramePropagation) -> FixturePlaceFramePropagation {
    match propagation {
        PlaceFramePropagation::None => FixturePlaceFramePropagation::None,
        PlaceFramePropagation::Forward { inner } => {
            FixturePlaceFramePropagation::Forward { inner: inner.0 }
        }
        PlaceFramePropagation::Conversion {
            inner,
            converted_place,
        } => FixturePlaceFramePropagation::Conversion {
            inner: inner.0,
            converted_place: converted_place.get(),
        },
        PlaceFramePropagation::Jai { inner } => {
            FixturePlaceFramePropagation::Jai { inner: inner.0 }
        }
        PlaceFramePropagation::ConnectiveBranches { branches } => {
            FixturePlaceFramePropagation::ConnectiveBranches {
                branches: branches.iter().map(|branch| branch.0).collect(),
            }
        }
        PlaceFramePropagation::Compound { head, modifiers } => {
            FixturePlaceFramePropagation::Compound {
                head: head.0,
                modifiers: modifiers.iter().map(|modifier| modifier.0).collect(),
            }
        }
        PlaceFramePropagation::Co { leading, trailing } => FixturePlaceFramePropagation::Co {
            leading: leading.0,
            trailing: trailing.0,
        },
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_fixture_assignment(
    analysis: &GeneratedReferenceAnalysis<'_>,
    assignment: &SumtiPlaceAssignment,
) -> Option<FixtureSumtiAssignment> {
    let frame = analysis.place_analysis.frame(assignment.frame)?;
    Some(FixtureSumtiAssignment {
        frame: assignment.frame.0,
        frame_node: fixture_span_key_for_generated_node(&analysis.syntax_index, frame.node)?,
        selbri: frame.selbri.and_then(|selbri| {
            fixture_span_key_for_generated_node(&analysis.syntax_index, selbri.0)
        }),
        tanru_unit: frame.tanru_unit.and_then(|tanru_unit| {
            fixture_span_key_for_generated_node(&analysis.syntax_index, tanru_unit.0)
        }),
        slot: generated_fixture_place_slot(&analysis.syntax_index, assignment.slot),
        sumti: fixture_span_key_for_generated_node(&analysis.syntax_index, assignment.sumti.0)?,
        term: assignment
            .term
            .and_then(|term| fixture_span_key_for_generated_node(&analysis.syntax_index, term.0)),
        source: assignment.source,
        projection: analysis.discourse_references.projection(assignment.id),
        routes: analysis
            .discourse_references
            .routes(assignment.id)
            .filter(|r| r.len() != 1)
            .map(<[_]>::to_vec),
    })
}

#[requires(true)]
#[ensures(true)]
fn generated_fixture_relation_place(
    analysis: &GeneratedReferenceAnalysis<'_>,
    assignment: &SumtiPlaceAssignment,
) -> Option<FixtureSelbriPlace> {
    let PlaceSlot::Numbered(place) = assignment.slot else {
        return None;
    };
    let frame = analysis.place_analysis.frame(assignment.frame)?;
    let selbri = frame.selbri.map(|selbri| selbri.0).unwrap_or(frame.node);
    Some(FixtureSelbriPlace {
        frame: assignment.frame.0,
        selbri: fixture_span_key_for_generated_node(&analysis.syntax_index, selbri)?,
        place: place.get(),
        sumti: fixture_span_key_for_generated_node(&analysis.syntax_index, assignment.sumti.0)?,
    })
}

#[requires(true)]
#[ensures(true)]
fn generated_fixture_reference_edge(
    analysis: &GeneratedReferenceAnalysis<'_>,
    edge: &ReferenceEdge,
) -> Option<FixtureReferenceEdge> {
    Some(FixtureReferenceEdge {
        kind: edge.kind,
        source: fixture_span_key_for_generated_node(&analysis.syntax_index, edge.source)?,
        target: generated_fixture_reference_target(analysis, &edge.target)?,
    })
}

#[requires(true)]
#[ensures(true)]
fn generated_fixture_reference_target(
    analysis: &GeneratedReferenceAnalysis<'_>,
    target: &ReferenceTarget,
) -> Option<FixtureReferenceTarget> {
    match target {
        ReferenceTarget::ResolvedNode(node) => Some(FixtureReferenceTarget::ResolvedNode {
            node: fixture_span_key_for_generated_node(&analysis.syntax_index, *node)?,
        }),
        ReferenceTarget::ResolvedFrame(frame) => {
            let frame_data = analysis.place_analysis.frame(*frame)?;
            Some(FixtureReferenceTarget::ResolvedFrame {
                frame: frame.0,
                frame_node: fixture_span_key_for_generated_node(
                    &analysis.syntax_index,
                    frame_data.node,
                )?,
            })
        }
        ReferenceTarget::AmbiguousNodes(nodes) => {
            let mut projected = nodes
                .iter()
                .filter_map(|node| {
                    fixture_span_key_for_generated_node(&analysis.syntax_index, *node)
                })
                .collect::<Vec<_>>();
            projected.sort();
            Some(FixtureReferenceTarget::AmbiguousNodes { nodes: projected })
        }
        ReferenceTarget::Unresolved(reason) => Some(FixtureReferenceTarget::Unresolved {
            reason: reason.clone(),
        }),
        ReferenceTarget::Vague(kind) => Some(FixtureReferenceTarget::Vague { vague_kind: *kind }),
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_fixture_place_slot(
    index: &GeneratedSyntaxIndex<'_>,
    slot: PlaceSlot,
) -> FixturePlaceSlot {
    match slot {
        PlaceSlot::Numbered(place) => FixturePlaceSlot::Numbered { place: place.get() },
        PlaceSlot::Modal(tag) => FixturePlaceSlot::Modal {
            tag: tag.and_then(|node| fixture_span_key_for_generated_node(index, node)),
        },
        PlaceSlot::PlaceQuestion => FixturePlaceSlot::PlaceQuestion,
        PlaceSlot::Fai => FixturePlaceSlot::Fai,
    }
}

#[requires(true)]
#[ensures(true)]
fn span_key_for_generated_node(
    index: &GeneratedSyntaxIndex<'_>,
    node: RawSyntaxNodeId,
) -> Option<SyntaxSpanKey> {
    let metadata = index.metadata(node)?;
    let first = metadata.first_source_span.as_ref()?;
    let last = metadata.last_source_span.as_ref()?;
    Some(new!(SyntaxSpanKey {
        source_id: first.source_id.clone(),
        byte_start: first.byte_start,
        byte_end: last.byte_end,
        char_start: first.char_start,
        char_end: last.char_end,
    }))
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| key.length > 0))]
fn fixture_span_key_from_syntax_span(key: &SyntaxSpanKey) -> Option<FixtureSpanKey> {
    let length = key.byte_end.checked_sub(key.byte_start)?;
    if length == 0 {
        // Fixture projections are keyed by visible byte ranges; zero-width
        // generated nodes cannot be represented there, so their containing
        // projection record is omitted instead of inventing a synthetic range.
        return None;
    }
    Some(FixtureSpanKey {
        offset: key.byte_start,
        length,
    })
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| key.length > 0))]
fn fixture_span_key_for_generated_node(
    index: &GeneratedSyntaxIndex<'_>,
    node: RawSyntaxNodeId,
) -> Option<FixtureSpanKey> {
    let key = span_key_for_generated_node(index, node)?;
    fixture_span_key_from_syntax_span(&key)
}

impl DiscourseReferences {
    #[requires(true)]
    #[ensures(true)]
    pub fn projection(&self, id: SumtiPlaceAssignmentId) -> Option<UseProjection> {
        match self.routes(id)? {
            [only] => Some(*only),
            _ => None,
        }
    }

    /// An empty slice means no side has this rank. Absence keeps the local assignment.
    #[requires(true)]
    #[ensures(true)]
    pub fn routes(&self, id: SumtiPlaceAssignmentId) -> Option<&[UseProjection]> {
        self.projections.get(&id).map(Vec::as_slice)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn edges(&self) -> &[ReferenceEdge] {
        &self.edges
    }
}

#[invariant(true)]
#[derive(Debug, Default)]
struct AssignmentPaths {
    joined: HashSet<SumtiPlaceAssignmentId>,
    conditional: HashSet<SumtiPlaceAssignmentId>,
}

#[derive(Debug)]
#[invariant(true)]
struct GeneratedPlaceAnalysisBuilder<'index, 'tree> {
    index: &'index GeneratedSyntaxIndex<'tree>,
    places: PlaceAnalysis,
    bindings: HashMap<SelbriPlaceFrameId, SelbriPlaceFrameId>,
    features: jbotci_dialect::DialectFeatureSet,
    rows: HashMap<SelbriPlaceFrameId, SmallVec<[Row; 1]>>,
    assignment_masks: HashMap<SumtiPlaceAssignmentId, SmallVec<[Mask; 1]>>,
    reserved_links: HashSet<SumtiPlaceAssignmentId>,
    plans: Vec<PlacementPlan>,
    pending_links: HashMap<SelbriPlaceFrameId, Vec<PlacementOp>>,
    row_state: Vec<RowState>,
    paths: AssignmentPaths,
    link_masks: LinkMasks,
    // The generated walker returns (). Keep its first error for finish().
    error: Option<ReferenceAnalysisError>,
    cancellation: CancellationToken,
}

impl<'index, 'tree> GeneratedPlaceAnalysisBuilder<'index, 'tree> {
    #[requires(true)]
    #[ensures(ret.places.frames.is_empty())]
    fn new(
        index: &'index GeneratedSyntaxIndex<'tree>,
        features: jbotci_dialect::DialectFeatureSet,
        cancellation: &CancellationToken,
    ) -> Self {
        Self {
            index,
            bindings: HashMap::new(),
            features,
            rows: HashMap::new(),
            assignment_masks: HashMap::new(),
            reserved_links: HashSet::new(),
            plans: Vec::new(),
            pending_links: HashMap::new(),
            row_state: Vec::new(),
            places: PlaceAnalysis::default(),
            paths: AssignmentPaths::default(),
            link_masks: HashMap::new(),
            error: None,
            cancellation: cancellation.clone(),
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn rows(&self, frame: SelbriPlaceFrameId) -> &[Row] {
        self.rows.get(&frame).map_or(
            &[Row {
                taken: [0; 4],
                inner: [0; 4],
            }],
            |rows| rows.as_slice(),
        )
    }

    #[requires(frame.0 < self.places.frames.len())]
    #[ensures(true)]
    fn prepare_rows(&mut self, frame: SelbriPlaceFrameId) {
        if self.row_state[frame.0] == RowState::Complete {
            return;
        }
        // A list must close before a use of its row, even when the
        // definition was built later (CLL §§5.7, 7.5 and int19h/cll#658).
        let mut stack = vec![(frame, 0)];
        self.row_state[frame.0] = RowState::Active;
        while let Some(&mut (id, ref mut next)) = stack.last_mut() {
            if let Some(&child) = self.row_children(id).get(*next) {
                *next += 1;
                match self.row_state[child.0] {
                    RowState::Complete => {}
                    RowState::Pending => {
                        self.row_state[child.0] = RowState::Active;
                        stack.push((child, 0));
                    }
                    RowState::Active => {
                        // Structural edges alone cannot form a cycle. Leave the
                        // last use in the text unbound, independent of which
                        // list first requested the row. Retry its descendants
                        // only if another path needs them.
                        let start = stack.iter().position(|&(id, _)| id == child).unwrap();
                        let cut = (start..stack.len())
                            .filter(|&i| self.bindings.contains_key(&stack[i].0))
                            .max_by_key(|&i| {
                                self.index
                                    .metadata(self.places.frames[stack[i].0.0].node)
                                    .map(|m| m.preorder)
                            })
                            .expect("a row cycle contains a binding");
                        self.bindings.remove(&stack[cut].0);
                        for (id, _) in stack.drain(cut + 1..) {
                            self.row_state[id.0] = RowState::Pending;
                        }
                    }
                }
                continue;
            }
            stack.pop();
            if let Some(steps) = self.pending_links.remove(&id) {
                let [inner] = self.row_children(id) else {
                    unreachable!()
                };
                self.close_list(*inner, id, &steps);
            } else if !self.rows.is_empty() {
                self.inherit_rows(id);
            }
            self.row_state[id.0] = RowState::Complete;
        }
    }

    #[requires(id.0 < self.places.frames.len())]
    #[ensures(true)]
    fn row_children(&self, id: SelbriPlaceFrameId) -> &[SelbriPlaceFrameId] {
        match &self.places.frames[id.0].propagation {
            PlaceFramePropagation::None => self.bindings.get(&id).map_or(&[], std::slice::from_ref),
            PlaceFramePropagation::ConnectiveBranches { branches } => branches,
            PlaceFramePropagation::Forward { inner }
            | PlaceFramePropagation::Conversion { inner, .. }
            | PlaceFramePropagation::Jai { inner } => std::slice::from_ref(inner),
            PlaceFramePropagation::Compound { head, .. } => std::slice::from_ref(head),
            PlaceFramePropagation::Co { leading, .. } => std::slice::from_ref(leading),
        }
    }

    #[requires(id.0 < self.places.frames.len())]
    #[ensures(true)]
    fn inherit_rows(&mut self, id: SelbriPlaceFrameId) {
        let children = self.row_children(id);
        let propagation = &self.places.frames[id.0].propagation;
        let mut rows = SmallVec::new();
        for child in children {
            for &Row { taken: inner, .. } in self.rows(*child) {
                let mut taken = inner;
                match propagation {
                    PlaceFramePropagation::Conversion {
                        converted_place, ..
                    } => {
                        let other = 1u64 << converted_place.get();
                        if (taken[0] & 2 != 0) != (taken[0] & other != 0) {
                            taken[0] ^= 2 | other;
                        }
                    }
                    PlaceFramePropagation::Jai { .. } => taken[0] &= !2,
                    _ => {}
                }
                let row = Row { taken, inner };
                if !rows.contains(&row) {
                    rows.push(row);
                }
            }
        }
        if rows.iter().any(|row| *row != Row::default()) {
            self.rows.insert(id, rows);
        }
    }

    #[requires(frame.0 < self.places.frames.len())]
    #[ensures(!ret.is_empty())]
    fn cursors(&mut self, frame: SelbriPlaceFrameId, start: NextPlace) -> Vec<PlaceCursor> {
        self.prepare_rows(frame);
        let mut result = Vec::new();
        for row in self.rows(frame) {
            let mut cursor = PlaceCursor::new_at(frame, start);
            cursor.taken = row.taken;
            cursor.position = cursor.position.with_data(data! {filled:row.taken});
            if !result.contains(&cursor) {
                result.push(cursor);
            }
        }
        result
    }

    #[requires(true)]
    #[ensures(true)]
    fn inner_masks(
        &self,
        frame: SelbriPlaceFrameId,
        taken: Mask,
        child: SelbriPlaceFrameId,
    ) -> SmallVec<[Mask; 1]> {
        self.rows(frame)
            .iter()
            .filter(|r| r.taken == taken && self.rows(child).iter().any(|c| c.taken == r.inner))
            .map(|r| r.inner)
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn follows(&self, id: SumtiPlaceAssignmentId, taken: Mask) -> bool {
        self.assignment_masks
            .get(&id)
            .map_or(taken == [0; 4], |m| m.contains(&taken))
    }

    #[requires(true)]
    #[ensures(true)]
    fn place_arguments(&mut self) -> Result<(), ReferenceAnalysisError> {
        self.row_state
            .resize(self.places.frames.len(), RowState::Pending);
        for plan in std::mem::take(&mut self.plans) {
            if self.cancellation.is_cancelled_entry() {
                return Err(ReferenceAnalysisError::Interrupted);
            }
            self.prepare_rows(plan.frame);
            if let Some(steps) = plan.predicate {
                let mut exits = self.cursors(plan.frame, NextPlace::FIRST);
                self.run_steps(&steps, &mut exits, false);
            }
            if let Some(error) = self.error.take() {
                return Err(error);
            }
        }
        // Definitions in modifiers may have no placement plan of their own.
        for id in 0..self.places.frames.len() {
            self.prepare_rows(SelbriPlaceFrameId(id));
        }
        Ok(())
    }

    #[requires(inner.0 < self.places.frames.len() && wrapper.0 < self.places.frames.len())]
    #[ensures(true)]
    fn close_list(
        &mut self,
        inner: SelbriPlaceFrameId,
        wrapper: SelbriPlaceFrameId,
        steps: &[PlacementOp],
    ) {
        let mut exits = self.cursors(inner, NextPlace::SECOND);
        let first = self.places.assignments.len();
        self.run_steps(steps, &mut exits, true);
        // Only a closed list changes the row (CLL §5.7, int19h/cll#658).
        if self
            .features
            .contains(jbotci_dialect::DialectFeature::BeKeepsPlaceNumbers)
        {
            let mut rows = SmallVec::new();
            for exit in exits {
                let row = Row {
                    taken: exit.position.filled,
                    inner: exit.taken,
                };
                if !rows.contains(&row) {
                    rows.push(row);
                }
            }
            if rows.iter().any(|r| r.taken != [0; 4]) {
                self.rows.insert(wrapper, rows);
                self.reserved_links
                    .extend((first..self.places.assignments.len()).map(SumtiPlaceAssignmentId));
            }
            return;
        }
        let mut masks = SmallVec::new();
        for exit in exits {
            if !masks.contains(&exit.position.filled) {
                masks.push(exit.position.filled);
            }
        }
        if masks.iter().any(|m| *m != [0; 4]) {
            self.link_masks.insert(wrapper, masks);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_predicate(&mut self, bridi: &'tree generated::BridiSyntax) -> SelbriPlaceFrameId {
        let mut steps = Vec::new();
        let frame = self.plan_predicate(bridi, &mut steps);
        self.plans.push(PlacementPlan {
            frame,
            predicate: Some(steps),
        });
        frame
    }

    // Build frames in syntax order. Run the enclosing head before the local
    // heads, then each tail before the lists shared by its group (CLL §14.9).
    #[requires(true)]
    #[ensures(ret.0 < self.places.frames.len())]
    fn plan_predicate(
        &mut self,
        bridi: &'tree generated::BridiSyntax,
        steps: &mut Vec<PlacementOp>,
    ) -> SelbriPlaceFrameId {
        let tail = self.analyze_sentence_bridi_tail(generated_bridi_tail(bridi));
        let shared = tail.shared;
        let predicate_frame = self.add_frame(
            self.raw_for_node(bridi),
            PlaceFrameKind::Bridi,
            None,
            None,
            propagation_connective_branches(tail.frames),
        );
        steps.push(PlacementOp::Destination(predicate_frame));
        self.assign_terms(
            steps,
            generated_bridi_leading_terms(bridi),
            if shared {
                AssignmentSource::SharedHeadTerm
            } else {
                AssignmentSource::SequentialTerm
            },
        );
        if tail.steps.is_empty() {
            steps.push(PlacementOp::Tail);
            self.assign_term_lists(steps, &tail.terms, AssignmentSource::SequentialTerm);
        } else {
            steps.extend(tail.steps);
        }
        if let generated::BridiSyntax::ExpTrailedBridi(sentence) = bridi {
            for trailer in &sentence.trailers {
                self.walk_node(trailer);
            }
        }
        predicate_frame
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_sentence_bridi_tail(
        &mut self,
        tail: &'tree generated::SentenceBridiTailSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        match tail {
            generated::SentenceBridiTailSyntax::ExpIntervalConnectedBridiTail(tail) => {
                self.analyze_interval_connected_bridi_tail(tail)
            }
            generated::SentenceBridiTailSyntax::BridiTailWithPossibleTailTerms(tail) => {
                self.analyze_bridi_tail_with_possible_tail_terms(tail)
            }
            generated::SentenceBridiTailSyntax::BridiTailWithoutTailTerms(tail) => {
                self.analyze_bridi_tail_without_tail_terms(tail)
            }
        }
    }

    /// Every joint of camxes-exp's sentence-level interval connection is a branch of one
    /// connection, as the operands of an afterthought GIhA chain are. No terms follow a joint,
    /// so only the terms inside each operand reach its own branch.
    #[requires(true)]
    #[ensures(true)]
    fn analyze_interval_connected_bridi_tail(
        &mut self,
        tail: &'tree generated::ExpIntervalConnectedBridiTailSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_bridi_tail(&tail.first);
        self.start_tail(&mut analysis);
        for joint in interval_bridi_tail_joints(tail) {
            if let Some(tense_modal) = joint.tense_modal {
                self.walk_node(tense_modal);
            }
            let next = self.analyze_bridi_tail(joint.bridi_tail);
            self.join_tails(&mut analysis, next);
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.frames),
        );
        analysis.frames = vec![frame];
        analysis
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_bridi_tail(
        &mut self,
        tail: &'tree generated::BridiTailSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        match tail {
            generated::BridiTailSyntax::BridiTailWithPossibleTailTerms(tail) => {
                self.analyze_bridi_tail_with_possible_tail_terms(tail)
            }
            generated::BridiTailSyntax::BridiTailWithoutTailTerms(tail) => {
                self.analyze_bridi_tail_without_tail_terms(tail)
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_bridi_tail_without_tail_terms(
        &mut self,
        tail: &'tree generated::BridiTailWithoutTailTermsSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_afterthought_bridi_tail_without_tail_terms(&tail.first);
        if let Some(ke_continuation) = tail.ke_continuation.as_deref() {
            self.start_tail(&mut analysis);
            if let Some(tense_modal) = ke_continuation.tense_modal.as_deref() {
                self.walk_node(tense_modal);
            }
            let continuation = self.analyze_bridi_tail(&ke_continuation.bridi_tail);
            self.join_tails(&mut analysis, continuation);
            self.assign_terms(
                &mut analysis.steps,
                &ke_continuation.tail_terms,
                AssignmentSource::SharedTailTerm,
            );
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.frames),
        );
        analysis.frames = vec![frame];
        analysis
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_bridi_tail_with_possible_tail_terms(
        &mut self,
        tail: &'tree generated::BridiTailWithPossibleTailTermsSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_afterthought_bridi_tail(&tail.first);
        if let Some(ke_continuation) = tail.ke_continuation.as_deref() {
            self.start_tail(&mut analysis);
            if let Some(tense_modal) = ke_continuation.tense_modal.as_deref() {
                self.walk_node(tense_modal);
            }
            let continuation = self.analyze_bridi_tail(&ke_continuation.bridi_tail);
            self.join_tails(&mut analysis, continuation);
            self.assign_terms(
                &mut analysis.steps,
                &ke_continuation.tail_terms,
                AssignmentSource::SharedTailTerm,
            );
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.frames),
        );
        analysis.frames = vec![frame];
        analysis
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_afterthought_bridi_tail_without_tail_terms(
        &mut self,
        tail: &'tree generated::AfterthoughtBridiTailWithoutTailTermsSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_bo_grouped_bridi_tail_without_tail_terms(&tail.0.first);
        for continuation in &tail.0.links {
            self.start_tail(&mut analysis);
            let next =
                self.analyze_bo_grouped_bridi_tail_without_tail_terms(&continuation.bridi_tail);
            self.join_tails(&mut analysis, next);
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.frames),
        );
        analysis.frames = vec![frame];
        analysis
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_afterthought_bridi_tail(
        &mut self,
        tail: &'tree generated::AfterthoughtBridiTailSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_bo_grouped_bridi_tail(&tail.0.first);
        for continuation in &tail.0.links {
            self.start_tail(&mut analysis);
            let next = self.analyze_bo_grouped_bridi_tail(&continuation.bridi_tail);
            self.join_tails(&mut analysis, next);
            self.assign_terms(
                &mut analysis.steps,
                &continuation.tail_terms,
                AssignmentSource::SharedTailTerm,
            );
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.frames),
        );
        analysis.frames = vec![frame];
        analysis
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_bo_grouped_bridi_tail_without_tail_terms(
        &mut self,
        tail: &'tree generated::BoGroupedBridiTailWithoutTailTermsSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_simple_bridi_tail_without_tail_terms(&tail.first);
        if let Some(continuation) = tail.bo_continuation.as_deref() {
            self.start_tail(&mut analysis);
            let continuation =
                GeneratedBridiTailBoJointWithoutTailTermsRef::from_joint(continuation);
            if let Some(tense_modal) = continuation.tense_modal {
                self.walk_node(tense_modal);
            }
            let next =
                self.analyze_bo_grouped_bridi_tail_without_tail_terms(continuation.bridi_tail);
            self.join_tails(&mut analysis, next);
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.frames),
        );
        analysis.frames = vec![frame];
        analysis
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_bo_grouped_bridi_tail(
        &mut self,
        tail: &'tree generated::BoGroupedBridiTailSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_simple_bridi_tail(&tail.first);
        if let Some(continuation) = tail.bo_continuation.as_deref() {
            self.start_tail(&mut analysis);
            let continuation = GeneratedBridiTailBoJointRef::from_joint(continuation);
            if let Some(tense_modal) = continuation.tense_modal {
                self.walk_node(tense_modal);
            }
            let next = self.analyze_bo_grouped_bridi_tail(continuation.bridi_tail);
            self.join_tails(&mut analysis, next);
            self.assign_terms(
                &mut analysis.steps,
                continuation.tail_terms,
                AssignmentSource::SharedTailTerm,
            );
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.frames),
        );
        analysis.frames = vec![frame];
        analysis
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_simple_bridi_tail_without_tail_terms(
        &mut self,
        tail: &'tree generated::SimpleBridiTailWithoutTailTermsSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        match tail {
            generated::SimpleBridiTailWithoutTailTermsSyntax::SelbriSimpleBridiTailWithoutTailTerms(_)
            | generated::SimpleBridiTailWithoutTailTermsSyntax::ExpPrefixedSimpleBridiTailWithoutTailTerms(_) => {
                let Some(selbri_tail) =
                    GeneratedSelbriBridiTailWithoutTailTermsRef::from_simple(tail)
                else {
                    return GeneratedBridiTailAnalysis {
                    shared: false,
                        frames: Vec::new(),
                        terms: Vec::new(),
                        steps: Vec::new(),
                    };
                };
                let relation_frame = self.analyze_relation(&selbri_tail.tail.selbri);
                let frame = self.add_frame(
                    self.raw_for_node(selbri_tail.tail),
                    PlaceFrameKind::BridiTail,
                    None,
                    None,
                    propagation_forward(relation_frame),
                );
                GeneratedBridiTailAnalysis {
                    shared: false,
                    frames: vec![frame],
                    terms: selbri_tail.prefixes.iter().map(|p|p.terms.as_slice()).collect(),
                    steps: Vec::new(),
                }
            }
            generated::SimpleBridiTailWithoutTailTermsSyntax::ForethoughtSimpleBridiTailWithoutTailTerms(tail) => {
                self.analyze_forethought_bridi_connection_without_tail_terms(
                    &tail.0,
                )
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_simple_bridi_tail(
        &mut self,
        tail: &'tree generated::SimpleBridiTailSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        match tail {
            generated::SimpleBridiTailSyntax::SelbriSimpleBridiTail(_)
            | generated::SimpleBridiTailSyntax::ExpPrefixedSimpleBridiTail(_) => {
                let Some(selbri_tail) = GeneratedSelbriBridiTailRef::from_simple(tail) else {
                    return GeneratedBridiTailAnalysis {
                        shared: false,
                        frames: Vec::new(),
                        terms: Vec::new(),
                        steps: Vec::new(),
                    };
                };
                let relation_frame = self.analyze_relation(&selbri_tail.tail.selbri);
                // The prefix groups' terms fill places ahead of the tail's own, in source order.
                let mut terms = selbri_tail
                    .prefixes
                    .iter()
                    .map(|p| p.terms.as_slice())
                    .chain(std::iter::once(selbri_tail.tail.terms.as_slice()))
                    .collect::<Vec<_>>();
                let mut steps = Vec::new();
                if let Some(seltau_frame) = self.co_seltau_term_frame(relation_frame) {
                    steps.push(PlacementOp::Modifier(seltau_frame));
                    self.assign_term_lists(&mut steps, &terms, AssignmentSource::CoSeltauTerm);
                    terms.clear();
                }
                let frame = self.add_frame(
                    self.raw_for_node(selbri_tail.tail),
                    PlaceFrameKind::BridiTail,
                    None,
                    None,
                    propagation_forward(relation_frame),
                );
                GeneratedBridiTailAnalysis {
                    shared: false,
                    frames: vec![frame],
                    terms,
                    steps,
                }
            }
            generated::SimpleBridiTailSyntax::ForethoughtSimpleBridiTail(tail) => {
                self.analyze_forethought_bridi_connection(&tail.0)
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_forethought_bridi_connection(
        &mut self,
        connection: &'tree generated::ForethoughtBridiConnectionSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        match connection {
            generated::ForethoughtBridiConnectionSyntax::DirectForethoughtBridiConnection(
                connection,
            ) => {
                let mut first = Vec::new();
                let mut second = Vec::new();
                let frames = vec![
                    self.plan_subbridi(&connection.first, &mut first),
                    self.plan_subbridi(&connection.first_branch.branch, &mut second),
                ];
                let mut steps = vec![PlacementOp::Branches(vec![first, second])];
                self.assign_terms(
                    &mut steps,
                    &connection.tail_terms,
                    AssignmentSource::SharedTailTerm,
                );
                GeneratedBridiTailAnalysis {
                    shared: false,
                    frames,
                    steps,
                    terms: Vec::new(),
                }
            }
            generated::ForethoughtBridiConnectionSyntax::GroupedForethoughtBridiConnection(
                connection,
            ) => {
                for tense_modal in &connection.tense_modals {
                    self.walk_node(tense_modal);
                }
                self.analyze_forethought_bridi_connection(&connection.inner)
            }
            generated::ForethoughtBridiConnectionSyntax::NegatedForethoughtBridiConnection(
                connection,
            ) => self.analyze_forethought_bridi_connection(&connection.inner),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_forethought_bridi_connection_without_tail_terms(
        &mut self,
        connection: &'tree generated::ForethoughtBridiConnectionWithoutTailTermsSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        match connection {
            generated::ForethoughtBridiConnectionWithoutTailTermsSyntax::DirectForethoughtBridiConnectionWithoutTailTerms(connection) => {
                let mut first = Vec::new();
                let mut second = Vec::new();
                let frames = vec![
                    self.plan_subbridi(&connection.first, &mut first),
                    self.plan_subbridi(&connection.first_branch.branch, &mut second),
                ];
                GeneratedBridiTailAnalysis {
                    shared: false,
                    frames,
                    steps: vec![PlacementOp::Branches(vec![first, second])],
                    terms: Vec::new(),
                }
            }
            generated::ForethoughtBridiConnectionWithoutTailTermsSyntax::GroupedForethoughtBridiConnectionWithoutTailTerms(connection) => {
                for tense_modal in &connection.tense_modals {
                    self.walk_node(tense_modal);
                }
                self.analyze_forethought_bridi_connection_without_tail_terms(&connection.inner)
            }
            generated::ForethoughtBridiConnectionWithoutTailTermsSyntax::NegatedForethoughtBridiConnectionWithoutTailTerms(connection) => {
                self.analyze_forethought_bridi_connection_without_tail_terms(&connection.inner)
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn plan_subbridi(
        &mut self,
        subbridi: &'tree generated::SubbridiSyntax,
        steps: &mut Vec<PlacementOp>,
    ) -> SelbriPlaceFrameId {
        match subbridi {
            generated::SubbridiSyntax::BridiSubbridi(subbridi) => {
                self.plan_predicate(&subbridi.0, steps)
            }
            generated::SubbridiSyntax::PrenexSubbridi(subbridi) => {
                for term in &subbridi.prenex_terms {
                    self.walk_node(term);
                }
                self.plan_subbridi(&subbridi.inner_subbridi, steps)
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_relation(&mut self, selbri: &'tree generated::SelbriSyntax) -> SelbriPlaceFrameId {
        match selbri {
            generated::SelbriSyntax::TaggedSelbri(selbri) => {
                self.walk_node(&selbri.tense_modal);
                let inner = self.analyze_untagged_relation(&selbri.inner_selbri);
                self.add_frame(
                    self.raw_for_node(selbri),
                    PlaceFrameKind::Forwarding,
                    Some(SelbriNodeId(self.raw_for_node(selbri))),
                    None,
                    propagation_forward(inner),
                )
            }
            generated::SelbriSyntax::UntaggedSelbri(selbri) => {
                self.analyze_untagged_relation(selbri)
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_untagged_relation(
        &mut self,
        selbri: &'tree generated::UntaggedSelbriSyntax,
    ) -> SelbriPlaceFrameId {
        match selbri {
            generated::UntaggedSelbriSyntax::NegatedSelbri(selbri) => {
                let inner = self.analyze_relation(&selbri.inner_selbri);
                self.add_frame(
                    self.raw_for_node(selbri),
                    PlaceFrameKind::Forwarding,
                    Some(SelbriNodeId(self.raw_for_node(selbri))),
                    None,
                    propagation_forward(inner),
                )
            }
            generated::UntaggedSelbriSyntax::CoSelbri(selbri) => self.analyze_co_selbri(selbri),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_co_selbri(
        &mut self,
        selbri: &'tree generated::CoSelbriSyntax,
    ) -> SelbriPlaceFrameId {
        let leading = self.analyze_tanru_selbri(&selbri.leading_selbri);
        if let Some(tail) = &selbri.co_tail {
            let trailing = self.analyze_co_selbri(&tail.trailing_selbri);
            return self.add_frame(
                self.raw_for_node(selbri),
                PlaceFrameKind::CoInverted,
                Some(SelbriNodeId(self.raw_for_node(selbri))),
                None,
                propagation_co(leading, trailing),
            );
        }
        self.add_frame(
            self.raw_for_node(selbri),
            PlaceFrameKind::Forwarding,
            Some(SelbriNodeId(self.raw_for_node(selbri))),
            None,
            propagation_forward(leading),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_connected_selbri(
        &mut self,
        selbri: &'tree generated::ConnectedSelbriSyntax,
    ) -> SelbriPlaceFrameId {
        let leading = self.analyze_bound_selbri(&selbri.leading_selbri);
        if selbri.continuations.is_empty() {
            return leading;
        }
        let mut branches = vec![leading];
        for continuation in &selbri.continuations {
            branches.push(match continuation.as_ref() {
                generated::ConnectedSelbriContinuationSyntax::SimpleConnectedSelbriContinuation(
                    continuation,
                ) => {
                    self.analyze_bound_selbri(&continuation.trailing_selbri)
                }
                generated::ConnectedSelbriContinuationSyntax::GroupedConnectedSelbriContinuation(
                    continuation,
                ) => {
                    if let Some(tense_modal) = continuation.tense_modal.as_deref() {
                        self.walk_node(tense_modal);
                    }
                    self.analyze_tanru_selbri(&continuation.inner_selbri)
                }
                generated::ConnectedSelbriContinuationSyntax::ExpJaGroupedConnectedSelbriContinuation(
                    continuation,
                ) => {
                    if let Some(tense_modal) = continuation.tense_modal.as_deref() {
                        self.walk_node(tense_modal);
                    }
                    self.analyze_tanru_selbri(&continuation.inner_selbri)
                }
            });
        }
        self.add_frame(
            self.raw_for_node(selbri),
            PlaceFrameKind::ConnectiveBranching,
            Some(SelbriNodeId(self.raw_for_node(selbri))),
            None,
            propagation_connective_branches(branches),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_tanru_selbri(
        &mut self,
        selbri: &'tree generated::TanruSelbriSyntax,
    ) -> SelbriPlaceFrameId {
        let mut unit_frames = Vec::new();
        unit_frames.push(self.analyze_connected_selbri(&selbri.first_selbri));
        for unit in &selbri.additional_selbri {
            unit_frames.push(self.analyze_connected_selbri(unit));
        }
        let head = *unit_frames
            .last()
            .expect("tanru selbri grammar always has a first unit");
        let modifiers = unit_frames[..unit_frames.len().saturating_sub(1)].to_vec();
        self.add_frame(
            self.raw_for_node(selbri),
            PlaceFrameKind::Compound,
            Some(SelbriNodeId(self.raw_for_node(selbri))),
            None,
            propagation_compound(head, modifiers),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_relation_unit(
        &mut self,
        unit: &'tree generated::TanruUnitSyntax,
    ) -> SelbriPlaceFrameId {
        let inner = self.analyze_linked_tanru_unit(&unit.base);
        for assignment in &unit.assignments {
            self.analyze_linked_tanru_unit(&assignment.tanru_unit);
        }
        if unit.assignments.is_empty() {
            inner
        } else {
            self.add_frame(
                self.raw_for_node(unit),
                PlaceFrameKind::Forwarding,
                None,
                Some(TanruUnitNodeId(self.raw_for_node(unit))),
                propagation_forward(inner),
            )
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_bound_selbri(
        &mut self,
        selbri: &'tree generated::BoundSelbriSyntax,
    ) -> SelbriPlaceFrameId {
        let leading = self.analyze_plain_bo_selbri(&selbri.leading_selbri);
        let Some(tail) = selbri.bo_tail.as_deref() else {
            return leading;
        };
        if let Some(tense_modal) = tail.tense_modal.as_deref() {
            self.walk_node(tense_modal);
        }
        let trailing = self.analyze_bound_selbri(&tail.trailing_selbri);
        self.add_frame(
            self.raw_for_node(selbri),
            PlaceFrameKind::ConnectiveBranching,
            Some(SelbriNodeId(self.raw_for_node(selbri))),
            None,
            propagation_connective_branches(vec![leading, trailing]),
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_plain_bo_selbri(
        &mut self,
        selbri: &'tree generated::PlainBoSelbriSyntax,
    ) -> SelbriPlaceFrameId {
        match selbri {
            generated::PlainBoSelbriSyntax::PlainBoTanruUnit(unit) => {
                let leading = self.analyze_relation_unit(&unit.leading_unit);
                let Some(tail) = unit.bo_tail.as_deref() else {
                    return leading;
                };
                let trailing = self.analyze_plain_bo_selbri(&tail.trailing_selbri);
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::Compound,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_compound(trailing, vec![leading]),
                )
            }
            // A relative clause on a tanru unit restricts what the unit relates without
            // changing its place structure, exactly as a sumti relative clause does, so the
            // frame is the leading unit's.
            generated::PlainBoSelbriSyntax::ExpRelativeTanruUnit(unit) => {
                let leading = self.analyze_relation_unit(&unit.leading_unit);
                let Some(tail) = unit.bo_tail.as_deref() else {
                    return leading;
                };
                let trailing = self.analyze_plain_bo_selbri(&tail.trailing_selbri);
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::Compound,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_compound(trailing, vec![leading]),
                )
            }
            generated::PlainBoSelbriSyntax::ForethoughtSelbriConnection(selbri) => {
                let branches = vec![
                    self.analyze_relation(&selbri.leading_selbri),
                    self.analyze_plain_bo_selbri(&selbri.first_branch.selbri),
                ];
                self.add_frame(
                    self.raw_for_node(selbri),
                    PlaceFrameKind::ConnectiveBranching,
                    Some(SelbriNodeId(self.raw_for_node(selbri))),
                    None,
                    propagation_connective_branches(branches),
                )
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_linked_tanru_unit(
        &mut self,
        unit: &'tree generated::LinkedTanruUnitSyntax,
    ) -> SelbriPlaceFrameId {
        let inner = self.analyze_tanru_unit_atom(&unit.base);
        self.linked_unit(self.raw_for_node(unit), inner, unit.linkargs.as_deref())
    }

    #[requires(true)]
    #[ensures(self.places.frames[ret.0].kind == PlaceFrameKind::LinkedUnit)]
    fn linked_unit(
        &mut self,
        node: RawSyntaxNodeId,
        inner: SelbriPlaceFrameId,
        links: Option<&'tree generated::LinkargsSyntax>,
    ) -> SelbriPlaceFrameId {
        // The list uses the incoming row. Only arguments that cross the
        // new wrapper see its shorter row (CLL §5.7 and int19h/cll#658).
        let mut steps = Vec::new();
        if let Some(links) = links {
            for term in std::iter::once(&links.first_link)
                .chain(links.bei_links.iter().map(|link| &link.link))
            {
                if let Some(link) = GeneratedLinkedSumtiRef::from_linked_term(term) {
                    self.assign_linked_sumti(&mut steps, link);
                }
            }
        }
        let frame = self.add_frame(
            node,
            PlaceFrameKind::LinkedUnit,
            None,
            Some(TanruUnitNodeId(node)),
            propagation_forward(inner),
        );
        if !steps.is_empty() {
            self.pending_links.insert(frame, steps);
            self.plans.push(PlacementPlan {
                frame,
                predicate: None,
            });
        }
        frame
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_tanru_unit_atom(
        &mut self,
        unit: &'tree generated::TanruUnitAtomSyntax,
    ) -> SelbriPlaceFrameId {
        let inner = self.analyze_tanru_unit_atom_base(&unit.base);
        self.add_conversion_frames_for_tanru_unit_atom(inner, unit, &unit.conversions)
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_conversion_frames_for_tanru_unit_atom<N, F>(
        &mut self,
        inner: SelbriPlaceFrameId,
        unit: &'tree N,
        conversions: &[WithFreeModifiers<Token, F>],
    ) -> SelbriPlaceFrameId
    where
        N: GeneratedSyntaxTreeNode,
    {
        conversions
            .iter()
            .rev()
            .filter_map(generated_se_conversion_place)
            .filter_map(NonZeroU8::new)
            .fold(inner, |inner, converted_place| {
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::Converted,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_conversion(inner, converted_place),
                )
            })
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_tanru_unit_atom_base(
        &mut self,
        unit: &'tree generated::TanruUnitAtomBaseSyntax,
    ) -> SelbriPlaceFrameId {
        match unit {
            generated::TanruUnitAtomBaseSyntax::WordTanruUnit(_)
            | generated::TanruUnitAtomBaseSyntax::ProBridiTanruUnit(_)
            | generated::TanruUnitAtomBaseSyntax::GohaWordTanruUnit(_)
            | generated::TanruUnitAtomBaseSyntax::MehoiTanruUnit(_)
            | generated::TanruUnitAtomBaseSyntax::OrdinalTanruUnit(_) => self.add_frame(
                self.raw_for_node(unit),
                PlaceFrameKind::TanruUnit,
                None,
                Some(TanruUnitNodeId(self.raw_for_node(unit))),
                propagation_none(),
            ),
            generated::TanruUnitAtomBaseSyntax::OperatorSelbriTanruUnit(unit) => {
                self.walk_node(&unit.mekso_operator);
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::TanruUnit,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_none(),
                )
            }
            generated::TanruUnitAtomBaseSyntax::ExpMeksoSelbriTanruUnit(unit) => {
                self.walk_node(&unit.mekso);
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::TanruUnit,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_none(),
                )
            }
            generated::TanruUnitAtomBaseSyntax::ExpMeksoMoiTanruUnit(unit) => {
                self.walk_node(&unit.mekso);
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::TanruUnit,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_none(),
                )
            }
            generated::TanruUnitAtomBaseSyntax::SumtiSelbriTanruUnit(unit) => {
                self.walk_node(&unit.sumti);
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::TanruUnit,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_none(),
                )
            }
            generated::TanruUnitAtomBaseSyntax::GroupedTanruUnit(unit) => {
                let inner = self.analyze_tanru_selbri(&unit.selbri);
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::Forwarding,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_forward(inner),
                )
            }
            generated::TanruUnitAtomBaseSyntax::ScalarNegatedTanruUnit(unit) => {
                let inner = self.analyze_tanru_unit_atom(&unit.inner_unit);
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::Forwarding,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_forward(inner),
                )
            }
            generated::TanruUnitAtomBaseSyntax::JaiModalTanruUnit(unit) => {
                if let Some(tense_modal) = unit.tense_modal.as_deref() {
                    self.walk_node(tense_modal);
                }
                let inner = self.analyze_tanru_unit_atom(&unit.inner_unit);
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::JaiConverted,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_jai(inner),
                )
            }
            generated::TanruUnitAtomBaseSyntax::PreposedLinkargsTanruUnit(unit) => {
                let inner = self.analyze_linked_tanru_unit(&unit.base);
                self.linked_unit(self.raw_for_node(unit), inner, Some(&unit.linkargs))
            }
            generated::TanruUnitAtomBaseSyntax::AbstractionTanruUnit(unit) => {
                // CLL §§11.4 and 11.13 give ka one place for the property.
                // Its parameters belong to the body, which has its own places.
                self.walk_node(&unit.subbridi);
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::Abstraction,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_none(),
                )
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_terms(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        terms: &'tree [Arc<generated::TermSyntax>],
        source: AssignmentSource,
    ) {
        // A tag can govern the next NUhI in this list (CLL §10.25,
        // 10.193–194). Written KU ends the tag (ch. 21, rules 83 and 85).
        // Rule 83 pairs the leaves before CEhE and PEhE form arms
        // (rules 82 and 81). Keep the last arm open across a paired boundary.
        let mut arms: Vec<Vec<PlacementOp>> = Vec::new();
        let mut group_start = steps.len();
        let mut pending = None;
        for term in terms.iter().map(Arc::as_ref) {
            let mut group = None;
            let mut connection = None;
            let first = match term {
                generated::TermSyntax::PeheTermsetConnection(c) => {
                    connection = Some(c);
                    match c.leading_term.as_ref() {
                        generated::CeheTermSyntax::TermsetGroup(g) => {
                            group = Some(g);
                            GeneratedSimpleTermRef::from_loose(&g.leading_term)
                        }
                        t => GeneratedSimpleTermRef::from_cehe(t),
                    }
                }
                generated::TermSyntax::TermsetGroup(g) => {
                    group = Some(g);
                    GeneratedSimpleTermRef::from_loose(&g.leading_term)
                }
                _ => GeneratedSimpleTermRef::from_term(term),
            };
            if let (
                Some(tag),
                Some(
                    nuhi @ (GeneratedSimpleTermRef::NuhiTermset(_)
                    | GeneratedSimpleTermRef::ForethoughtTermset(_)),
                ),
            ) = (pending, first)
            {
                if connection.is_some() && arms.is_empty() {
                    arms.push(steps.split_off(group_start));
                }
                let arm = arms.last_mut().unwrap_or(steps);
                arm.pop(); // The elided tag was the last operation on this arm.
                let start = arm.len();
                self.assign_simple_term(arm, Some(term), nuhi, source);
                govern_unmarked(&mut arm[start..], tag);
                if let Some(g) = group {
                    for continuation in &g.continuations {
                        self.assign_nonabs_term(arm, term, &continuation.trailing_term);
                    }
                }
            } else {
                if !arms.is_empty() {
                    steps.push(PlacementOp::Termset(std::mem::take(&mut arms)));
                }
                group_start = steps.len();
                if let Some(c) = connection {
                    arms.push(Vec::new());
                    self.assign_cehe_term(arms.last_mut().unwrap(), term, &c.leading_term);
                } else {
                    self.assign_term(steps, term, source);
                }
            }
            let last = if let Some(c) = connection {
                for continuation in &c.continuations {
                    let mut arm = Vec::new();
                    self.assign_cehe_term(&mut arm, term, &continuation.trailing_term);
                    arms.push(arm);
                }
                match c.continuations.last().trailing_term.as_ref() {
                    generated::CeheTermSyntax::TermsetGroup(g) => {
                        GeneratedSimpleTermRef::from_nonabs(&g.continuations.last().trailing_term)
                    }
                    t => GeneratedSimpleTermRef::from_cehe(t),
                }
            } else if let Some(g) = group {
                GeneratedSimpleTermRef::from_nonabs(&g.continuations.last().trailing_term)
            } else {
                first
            };
            pending = last.and_then(|t| self.governing_tag(t));
        }
        if !arms.is_empty() {
            steps.push(PlacementOp::Termset(arms));
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn governing_tag(&self, term: GeneratedSimpleTermRef<'tree>) -> Option<RawSyntaxNodeId> {
        let elided = |s: &generated::TaggedOrElidedSumtiSyntax| matches!(s,generated::TaggedOrElidedSumtiSyntax::TaggedElidedSumti(e) if e.0.is_none());
        match term {
            GeneratedSimpleTermRef::TaggedSumtiTerm(t) if elided(t.sumti) => {
                Some(self.raw_for_node(t.tense_modal.as_ref()))
            }
            GeneratedSimpleTermRef::ElidedNaheFihoTagTerm(t) if elided(&t.sumti) => {
                Some(self.raw_for_node(t.tense_modal.as_ref()))
            }
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_term_lists(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        terms: &[&'tree [Arc<generated::TermSyntax>]],
        source: AssignmentSource,
    ) {
        for list in terms {
            self.assign_terms(steps, list, source);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_term(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        term: &'tree generated::TermSyntax,
        source: AssignmentSource,
    ) {
        if let Some(simple) = GeneratedSimpleTermRef::from_term(term) {
            self.assign_simple_term(steps, Some(term), simple, source);
            return;
        }
        match term {
            generated::TermSyntax::TermsetGroup(group) => {
                self.assign_termset_group(steps, term, group);
            }
            generated::TermSyntax::ConnectedTerm(connected) => {
                self.assign_connected_term(steps, term, connected, source);
            }
            generated::TermSyntax::StagBoundTermConnection(connection) => {
                self.assign_stag_bound_term_connection(steps, term, connection);
            }
            _ => unreachable!("term leaf conversion rejected a non-connection variant"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_cehe_term(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        outer_term: &'tree generated::TermSyntax,
        term: &'tree generated::CeheTermSyntax,
    ) {
        if let Some(simple) = GeneratedSimpleTermRef::from_cehe(term) {
            self.assign_simple_term(
                steps,
                Some(outer_term),
                simple,
                AssignmentSource::TermsetBranch,
            );
            return;
        }
        match term {
            generated::CeheTermSyntax::TermsetGroup(group) => {
                self.assign_termset_group(steps, outer_term, group);
            }
            generated::CeheTermSyntax::ConnectedTerm(connected) => {
                self.assign_connected_term(
                    steps,
                    outer_term,
                    connected,
                    AssignmentSource::TermsetBranch,
                );
            }
            generated::CeheTermSyntax::StagBoundTermConnection(connection) => {
                self.assign_stag_bound_term_connection(steps, outer_term, connection);
            }
            _ => unreachable!("CEhE-level leaf conversion rejected a non-connection variant"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_loose_term(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        outer_term: &'tree generated::TermSyntax,
        term: &'tree generated::LooseTermSyntax,
    ) {
        if let Some(simple) = GeneratedSimpleTermRef::from_loose(term) {
            self.assign_simple_term(
                steps,
                Some(outer_term),
                simple,
                AssignmentSource::TermsetBranch,
            );
            return;
        }
        match term {
            generated::LooseTermSyntax::ConnectedTerm(connected) => {
                self.assign_connected_term(
                    steps,
                    outer_term,
                    connected,
                    AssignmentSource::TermsetBranch,
                );
            }
            generated::LooseTermSyntax::StagBoundTermConnection(connection) => {
                self.assign_stag_bound_term_connection(steps, outer_term, connection);
            }
            _ => unreachable!("loose-level leaf conversion rejected a non-connection variant"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_nonabs_term(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        outer_term: &'tree generated::TermSyntax,
        term: &'tree generated::NonabsTermSyntax,
    ) {
        if let Some(simple) = GeneratedSimpleTermRef::from_nonabs(term) {
            self.assign_simple_term(
                steps,
                Some(outer_term),
                simple,
                AssignmentSource::TermsetBranch,
            );
            return;
        }
        match term {
            generated::NonabsTermSyntax::ConnectedTerm(connected) => {
                self.assign_connected_term(
                    steps,
                    outer_term,
                    connected,
                    AssignmentSource::TermsetBranch,
                );
            }
            generated::NonabsTermSyntax::StagBoundTermConnection(connection) => {
                self.assign_stag_bound_term_connection(steps, outer_term, connection);
            }
            _ => unreachable!("nonabs-level leaf conversion rejected a non-connection variant"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_termset_group(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        outer_term: &'tree generated::TermSyntax,
        group: &'tree generated::TermsetGroupSyntax,
    ) {
        self.assign_loose_term(steps, outer_term, &group.leading_term);
        for continuation in &group.continuations {
            self.assign_nonabs_term(steps, outer_term, &continuation.trailing_term);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_connected_term(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        outer_term: &'tree generated::TermSyntax,
        connected: &'tree generated::ConnectedTermSyntax,
        source: AssignmentSource,
    ) {
        self.assign_bound_term(steps, outer_term, &connected.leading_term, source);
        for continuation in &connected.continuations {
            self.assign_bound_term(steps, outer_term, &continuation.trailing_term, source);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_bound_term(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        outer_term: &'tree generated::TermSyntax,
        term: &'tree generated::BoundTermSyntax,
        source: AssignmentSource,
    ) {
        if let Some(simple) = GeneratedSimpleTermRef::from_bound(term) {
            self.assign_simple_term(steps, Some(outer_term), simple, source);
            return;
        }
        let generated::BoundTermSyntax::StagBoundTermConnection(connection) = term else {
            unreachable!("bound-term leaf conversion rejected a non-connection variant")
        };
        self.assign_stag_bound_term_connection(steps, outer_term, connection);
    }

    /// A BO-bound term connection groups its operands, so every operand shares the branch cursor
    /// exactly as the CEhE termset branches do.
    #[requires(true)]
    #[ensures(true)]
    fn assign_stag_bound_term_connection(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        outer_term: &'tree generated::TermSyntax,
        connection: &'tree generated::StagBoundTermConnectionSyntax,
    ) {
        self.assign_simple_term(
            steps,
            Some(outer_term),
            GeneratedSimpleTermRef::from_simple(&connection.leading_term),
            AssignmentSource::TermsetBranch,
        );
        for continuation in &connection.continuations {
            self.assign_simple_term(
                steps,
                Some(outer_term),
                GeneratedSimpleTermRef::from_simple(bound_term_continuation_operand(continuation)),
                AssignmentSource::TermsetBranch,
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_simple_term(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        outer_term: Option<&'tree generated::TermSyntax>,
        term: GeneratedSimpleTermRef<'tree>,
        source: AssignmentSource,
    ) {
        match term {
            GeneratedSimpleTermRef::SumtiTerm(term) => {
                self.assign_argument_to_steps(steps, outer_term, &term.0, None, source);
            }
            GeneratedSimpleTermRef::PlaceTaggedSumtiTerm(term) => {
                let slot = generated_fa_place_slot(&term.fa);
                self.assign_tagged_or_elided_argument_to_steps(
                    steps,
                    outer_term,
                    &term.sumti,
                    slot,
                    AssignmentSource::FaTerm,
                );
            }
            GeneratedSimpleTermRef::FaChainTaggedSumtiTerm(term) => {
                // A JOIK-chained FA tag names several places at once, which no lowering reads
                // yet; the payload is still walked so its own references are recorded.
                if let generated::TaggedOrElidedSumtiSyntax::Sumti(sumti) = term.sumti.as_ref() {
                    self.walk_node(sumti);
                }
            }
            GeneratedSimpleTermRef::TaggedSumtiTerm(term) => {
                self.walk_node(term.tense_modal);
                let slot = Some(modal_slot(Some(
                    self.raw_for_node(term.tense_modal.as_ref()),
                )));
                self.assign_tagged_or_elided_argument_to_steps(
                    steps,
                    outer_term,
                    term.sumti,
                    slot,
                    AssignmentSource::ModalTerm,
                );
            }
            GeneratedSimpleTermRef::ElidedNaheFihoTagTerm(term) => {
                self.walk_node(&term.tense_modal);
                let slot = Some(modal_slot(Some(
                    self.raw_for_node(term.tense_modal.as_ref()),
                )));
                self.assign_tagged_or_elided_argument_to_steps(
                    steps,
                    outer_term,
                    &term.sumti,
                    slot,
                    AssignmentSource::ModalTerm,
                );
            }
            GeneratedSimpleTermRef::NuhiTermset(term) => {
                self.assign_terms(steps, &term.termset, AssignmentSource::TermsetBranch);
            }
            GeneratedSimpleTermRef::TaggedSumtiBeforeTagTerm(term) => self.walk_node(term),
            GeneratedSimpleTermRef::FihoiProposalAdverbialTerm(term) => self.walk_node(term),
            GeneratedSimpleTermRef::ExpSoiAdverbialTerm(term) => self.walk_node(term),
            GeneratedSimpleTermRef::NaKuTerm(term) => self.walk_node(term),
            GeneratedSimpleTermRef::BareNaTerm(term) => self.walk_node(term),
            GeneratedSimpleTermRef::GekTermset(term) => {
                let mut plan = NormalTermPlan {
                    builder: self,
                    outer: outer_term,
                    before: None,
                    current: Vec::new(),
                };
                generated::TreeWalkable::walk_with(term.0.operands.as_ref(), &mut plan);
                steps.push(PlacementOp::Termset(vec![
                    plan.before.expect("balanced operands contain GIK"),
                    plan.current,
                ]));
            }
            GeneratedSimpleTermRef::ForethoughtTermset(term) => {
                let arms = [&term.terms, &term.first_branch.terms]
                    .into_iter()
                    .map(|terms| {
                        let mut arm = Vec::new();
                        self.assign_terms(&mut arm, terms, AssignmentSource::TermsetBranch);
                        arm
                    })
                    .collect();
                steps.push(PlacementOp::Termset(arms));
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_tagged_or_elided_argument_to_steps(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        term: Option<&'tree generated::TermSyntax>,
        sumti: &'tree generated::TaggedOrElidedSumtiSyntax,
        explicit_slot: Option<PlaceSlot>,
        source: AssignmentSource,
    ) {
        match sumti {
            generated::TaggedOrElidedSumtiSyntax::Sumti(sumti) => {
                self.assign_argument_to_steps(steps, term, sumti, explicit_slot, source);
            }
            generated::TaggedOrElidedSumtiSyntax::TaggedElidedSumti(sumti) => {
                self.push_argument(
                    steps,
                    term,
                    self.raw_for_elided_sumti(sumti),
                    explicit_slot,
                    source,
                );
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_argument_to_steps(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        term: Option<&'tree generated::TermSyntax>,
        sumti: &'tree generated::SumtiSyntax,
        explicit_slot: Option<PlaceSlot>,
        source: AssignmentSource,
    ) {
        self.walk_node(sumti);
        self.push_argument(steps, term, self.raw_for_node(sumti), explicit_slot, source);
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_argument(
        &self,
        steps: &mut Vec<PlacementOp>,
        term: Option<&'tree generated::TermSyntax>,
        sumti: RawSyntaxNodeId,
        explicit_slot: Option<PlaceSlot>,
        source: AssignmentSource,
    ) {
        let term_id = term.map(|t| TermNodeId(self.raw_for_node(t)));
        steps.push(PlacementOp::Argument {
            sumti: SumtiNodeId(sumti),
            term: term_id,
            explicit: explicit_slot,
            source,
        });
    }

    #[requires(true)]
    #[ensures(ret.is_some() || self.error.is_some())]
    fn slot_for_argument(
        &mut self,
        cursor: &mut PlaceCursor,
        explicit_slot: Option<PlaceSlot>,
    ) -> Option<PlaceSlot> {
        if self.error.is_some() {
            return None;
        }
        match cursor.advance(explicit_slot) {
            Ok(slot) => Some(slot),
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assign_linked_sumti(
        &mut self,
        steps: &mut Vec<PlacementOp>,
        link: GeneratedLinkedSumtiRef<'tree>,
    ) {
        let source = AssignmentSource::LinkedSumti;
        match link {
            GeneratedLinkedSumtiRef::Plain(link) => {
                self.assign_argument_to_steps(steps, None, &link.0, None, source)
            }
            GeneratedLinkedSumtiRef::PlaceTagged(link) => self
                .assign_tagged_or_elided_argument_to_steps(
                    steps,
                    None,
                    &link.sumti,
                    generated_fa_place_slot(&link.fa),
                    source,
                ),
            GeneratedLinkedSumtiRef::TenseTagged(link) => {
                self.walk_node(&link.tense_modal);
                self.assign_tagged_or_elided_argument_to_steps(
                    steps,
                    None,
                    &link.sumti,
                    Some(modal_slot(Some(
                        self.raw_for_node(link.tense_modal.as_ref()),
                    ))),
                    source,
                );
            }
            GeneratedLinkedSumtiRef::FullTerm(term) => {
                let mut plan = NormalTermPlan {
                    builder: self,
                    outer: None,
                    before: None,
                    current: std::mem::take(steps),
                };
                generated::TreeWalkable::walk_with(term, &mut plan);
                *steps = plan.current;
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_frame(
        &mut self,
        node: RawSyntaxNodeId,
        kind: PlaceFrameKind,
        selbri: Option<SelbriNodeId>,
        tanru_unit: Option<TanruUnitNodeId>,
        propagation: PlaceFramePropagation,
    ) -> SelbriPlaceFrameId {
        let id = SelbriPlaceFrameId(self.places.frames.len());
        self.places.frames.push(new!(SelbriPlaceFrame {
            id: id,
            node: node,
            kind: kind,
            selbri: selbri,
            tanru_unit: tanru_unit,
            propagation: propagation,
        }));
        self.places
            .frame_ids_by_node
            .entry(node)
            .or_default()
            .push(id);
        id
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_assignment_recursive(
        &mut self,
        frame: SelbriPlaceFrameId,
        slot: PlaceSlot,
        sumti: SumtiNodeId,
        term: Option<TermNodeId>,
        source: AssignmentSource,
        joined: bool,
        taken: Mask,
        visited: &mut HashMap<(SelbriPlaceFrameId, PlaceSlot), SumtiPlaceAssignmentId>,
    ) {
        if !self.record_route(frame, slot, sumti, term, source, joined, taken, visited) {
            return;
        }
        self.propagate_assignment(frame, slot, sumti, term, source, joined, taken, visited);
    }

    // Two arms can agree on this argument and diverge on the next one.
    // Record the written place once, but follow each distinct row.
    #[requires(frame.0 < self.places.frames.len())]
    #[ensures(true)]
    fn record_route(
        &mut self,
        frame: SelbriPlaceFrameId,
        slot: PlaceSlot,
        sumti: SumtiNodeId,
        term: Option<TermNodeId>,
        source: AssignmentSource,
        joined: bool,
        taken: Mask,
        visited: &mut HashMap<(SelbriPlaceFrameId, PlaceSlot), SumtiPlaceAssignmentId>,
    ) -> bool {
        if let Some(&id) = visited.get(&(frame, slot)) {
            if self.follows(id, taken) {
                return false;
            }
            self.assignment_masks
                .entry(id)
                .or_insert_with(|| smallvec![[0; 4]])
                .push(taken);
        } else {
            let id = SumtiPlaceAssignmentId(self.places.assignments.len());
            visited.insert((frame, slot), id);
            if taken != [0; 4] {
                self.assignment_masks.insert(id, smallvec![taken]);
            }
            if joined {
                self.paths.joined.insert(id);
            }
            self.record_assignment(frame, slot, sumti, term, source);
        }
        true
    }

    #[requires(frame.0 < self.places.frames.len())]
    #[ensures(self.places.assignments.len() == old(self.places.assignments.len()) + 1)]
    fn record_assignment(
        &mut self,
        frame: SelbriPlaceFrameId,
        slot: PlaceSlot,
        sumti: SumtiNodeId,
        term: Option<TermNodeId>,
        source: AssignmentSource,
    ) {
        let id = SumtiPlaceAssignmentId(self.places.assignments.len());
        self.places.assignments.push(new!(SumtiPlaceAssignment {
            id: id,
            frame: frame,
            slot: slot,
            sumti: sumti,
            term: term,
            source: source,
        }));
        self.places
            .assignment_ids_by_sumti
            .entry(sumti)
            .or_default()
            .push(id);
        if let Some(term) = term {
            self.places
                .assignment_ids_by_term
                .entry(term)
                .or_default()
                .push(id);
        }
        self.places
            .assignment_ids_by_frame
            .entry(frame)
            .or_default()
            .push(id);
        self.places
            .assignment_ids_by_frame_slot
            .entry((frame, slot))
            .or_default()
            .push(id);
    }

    // Check the dictionary number after this side's own SE and links.
    // A nested join checks its own sides when it receives the argument.
    #[requires(place.frame.0 < self.places.frames.len())]
    #[ensures(true)]
    fn accepts_join_place(&self, place: FramePlace) -> Result<bool, ReferenceAnalysisError> {
        Ok(mapped_places(&self.places.frames, &self.link_masks, place)?
            .into_iter()
            .any(|p| match p.slot {
                PlaceSlot::Numbered(rank) => {
                    base_place_available(self.index, &self.places.frames[p.frame.0], rank)
                }
                _ => true,
            }))
    }

    #[requires(frame.0 < self.places.frames.len())]
    #[ensures(true)]
    fn propagate_assignment(
        &mut self,
        frame: SelbriPlaceFrameId,
        slot: PlaceSlot,
        sumti: SumtiNodeId,
        term: Option<TermNodeId>,
        source: AssignmentSource,
        joined: bool,
        taken: Mask,
        visited: &mut HashMap<(SelbriPlaceFrameId, PlaceSlot), SumtiPlaceAssignmentId>,
    ) {
        let source = propagated_assignment_source(source);
        if let PlaceFramePropagation::ConnectiveBranches { branches } =
            &self.places.frames[frame.0].propagation
        {
            let selbri_join =
                self.places.frames[frame.0].kind == PlaceFrameKind::ConnectiveBranching;
            let branches = branches.to_vec();
            for branch in branches {
                if selbri_join {
                    match self.accepts_join_place(FramePlace {
                        frame: branch,
                        slot,
                    }) {
                        Ok(true) => {}
                        Ok(false) => continue,
                        Err(error) => {
                            self.error.get_or_insert(error);
                            return;
                        }
                    }
                }
                for mask in self.inner_masks(frame, taken, branch) {
                    self.add_assignment_recursive(
                        branch,
                        slot,
                        sumti,
                        term,
                        source,
                        joined || selbri_join,
                        mask,
                        visited,
                    );
                }
            }
            return;
        }
        let next = match inner_places(
            &self.places.frames,
            &self.link_masks,
            FramePlace { frame, slot },
        ) {
            Ok(next) => next,
            Err(e) => {
                self.error.get_or_insert(e);
                return;
            }
        };
        for inner in next {
            if joined && self.link_masks.get(&frame).is_some_and(|m| m.len() > 1) {
                match self.accepts_join_place(inner) {
                    Ok(false) => continue,
                    Ok(true) => {}
                    Err(e) => {
                        self.error.get_or_insert(e);
                        return;
                    }
                }
            }
            for mask in self.inner_masks(frame, taken, inner.frame) {
                self.add_assignment_recursive(
                    inner.frame,
                    inner.slot,
                    sumti,
                    term,
                    source,
                    joined,
                    mask,
                    visited,
                );
            }
        }
    }

    #[requires(true)]
    #[ensures(tail.frames.is_empty() || !tail.steps.is_empty())]
    fn start_tail(&mut self, tail: &mut GeneratedBridiTailAnalysis<'tree>) {
        if tail.steps.is_empty() {
            let [frame] = tail.frames.as_slice() else {
                return;
            };
            tail.steps.push(PlacementOp::Destination(*frame));
            tail.steps.push(PlacementOp::Tail);
            self.assign_term_lists(
                &mut tail.steps,
                &tail.terms,
                AssignmentSource::SequentialTerm,
            );
            tail.terms.clear();
        } else if let [frame] = tail.frames.as_slice()
            && matches!(tail.steps.first(), Some(PlacementOp::Branches(_)))
        {
            tail.steps.push(PlacementOp::Wrapper(*frame));
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn join_tails(
        &mut self,
        left: &mut GeneratedBridiTailAnalysis<'tree>,
        mut right: GeneratedBridiTailAnalysis<'tree>,
    ) {
        self.start_tail(&mut right);
        left.shared = true;
        left.frames.extend(right.frames);
        left.steps = vec![PlacementOp::Branches(vec![
            std::mem::take(&mut left.steps),
            right.steps,
        ])];
    }

    #[requires(true)]
    #[ensures(true)]
    fn run_steps(&mut self, steps: &[PlacementOp], cursors: &mut Vec<PlaceCursor>, linked: bool) {
        for step in steps {
            match step {
                PlacementOp::Branches(arms) | PlacementOp::Termset(arms) => {
                    let start = self.places.assignments.len();
                    let mut exits = Vec::new();
                    let mut common: Option<HashSet<FramePlace>> = None;
                    for arm in arms {
                        let first = self.places.assignments.len();
                        let mut branch = cursors.clone();
                        self.run_steps(arm, &mut branch, linked);
                        exits.extend(branch);
                        if matches!(step, PlacementOp::Termset(_)) {
                            // Count a written deletion or a self-fill as occupied.
                            // Only an arm that omits the rank leaves a genuine gap.
                            let written: HashSet<_> = self.places.assignments[first..]
                                .iter()
                                .map(|a| FramePlace {
                                    frame: a.frame,
                                    slot: a.slot,
                                })
                                .collect();
                            if let Some(all) = &mut common {
                                all.retain(|p| written.contains(p));
                            } else {
                                common = Some(written);
                            }
                        }
                    }
                    if let Some(all) = common {
                        for a in &self.places.assignments[start..] {
                            if !all.contains(&FramePlace {
                                frame: a.frame,
                                slot: a.slot,
                            }) {
                                self.paths.conditional.insert(a.id);
                            }
                        }
                    }
                    *cursors = exits;
                }
                PlacementOp::Wrapper(frame) => {
                    for c in &mut *cursors {
                        if matches!(
                            self.places.frames[c.frame.0].kind,
                            PlaceFrameKind::Bridi | PlaceFrameKind::BridiTail
                        ) {
                            c.wrappers.push(*frame);
                        }
                    }
                }
                PlacementOp::Destination(frame) => {
                    self.prepare_rows(*frame);
                    cursors.retain(|c| self.rows(*frame).iter().any(|r| r.taken == c.taken));
                    for c in &mut *cursors {
                        c.frame = *frame;
                    }
                }
                PlacementOp::Modifier(frame) => *cursors = self.cursors(*frame, NextPlace::SECOND),
                PlacementOp::Tail => {
                    for c in &mut *cursors {
                        c.ensure_next_place_at_least(NextPlace::SECOND);
                    }
                }
                PlacementOp::Argument {
                    sumti,
                    term,
                    explicit,
                    source,
                } => {
                    let (term, source) = if linked {
                        (None, AssignmentSource::LinkedSumti)
                    } else {
                        (*term, *source)
                    };
                    let mut emitted = HashMap::new();
                    let mut slots: SmallVec<[(SelbriPlaceFrameId, PlaceSlot); 1]> = SmallVec::new();
                    let mut conditional = false;
                    for c in &mut *cursors {
                        let Some(slot) = self.slot_for_argument(c, *explicit) else {
                            return;
                        };
                        // An explicit tag can add a second written argument to a
                        // taken place. A description cannot select just one of them.
                        if slots
                            .iter()
                            .any(|&(frame, previous)| frame == c.frame && previous != slot)
                            || matches!(slot,PlaceSlot::Numbered(n) if c.taken[usize::from(n.get()/64)] & (1u64<<(n.get()%64)) != 0)
                        {
                            conditional = true;
                        }
                        slots.push((c.frame, slot));
                        // A wrapper records the union, but each branch receives
                        // only the slot reached by its own cursor (CLL 14.54).
                        for &wrapper in &c.wrappers {
                            self.record_route(
                                wrapper,
                                slot,
                                *sumti,
                                term,
                                source,
                                false,
                                c.taken,
                                &mut emitted,
                            );
                        }
                        self.add_assignment_recursive(
                            c.frame,
                            slot,
                            *sumti,
                            term,
                            source,
                            false,
                            c.taken,
                            &mut emitted,
                        );
                    }
                    if conditional {
                        self.paths.conditional.extend(emitted.into_values());
                    }
                }
            }
            if cursors.len() > 1 {
                merge_positions(cursors);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn co_seltau_term_frame(&self, frame: SelbriPlaceFrameId) -> Option<SelbriPlaceFrameId> {
        let frame_data = self.places.frames.get(frame.0)?;
        match &frame_data.propagation {
            PlaceFramePropagation::Co { trailing, .. } => Some(*trailing),
            PlaceFramePropagation::Forward { inner } => self.co_seltau_term_frame(*inner),
            PlaceFramePropagation::None
            | PlaceFramePropagation::Conversion { .. }
            | PlaceFramePropagation::Jai { .. }
            | PlaceFramePropagation::ConnectiveBranches { .. }
            | PlaceFramePropagation::Compound { .. } => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn raw_for_node<N: GeneratedSyntaxTreeNode>(&self, node: &'tree N) -> RawSyntaxNodeId {
        self.index.id_for_tree_node(node).unwrap_or_else(|| {
            panic!(
                "generated syntax node belongs to indexed syntax tree: {:?}",
                node.as_node_ref().map(|node| node.constructor_name())
            )
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn raw_for_elided_sumti(
        &self,
        sumti: &'tree generated::TaggedElidedSumtiSyntax,
    ) -> RawSyntaxNodeId {
        self.index
            .id_of(GeneratedSyntaxNodeRef::TaggedElidedSumtiSyntax(sumti))
            .expect("elided generated sumti node belongs to indexed syntax tree")
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_node<N>(&mut self, node: &'tree N)
    where
        N: GeneratedSyntaxTreeWalkable<'tree> + ?Sized,
    {
        // One acquire load per node. A set flag stops descent, so the rest of
        // the tree is not turned into place frames.
        if self.cancellation.is_cancelled() {
            self.error = Some(ReferenceAnalysisError::Interrupted);
            return;
        }
        if self.error.is_none() {
            GeneratedSyntaxTreeWalkable::walk_with(node, self);
        }
    }

    /// Walk one term leaf, whichever hierarchy level listed it.
    #[requires(true)]
    #[ensures(true)]
    fn walk_simple_term_leaf(&mut self, term: GeneratedSimpleTermRef<'tree>) {
        match term {
            GeneratedSimpleTermRef::SumtiTerm(term) => {
                self.walk_node(&term.0);
            }
            GeneratedSimpleTermRef::PlaceTaggedSumtiTerm(term) => {
                self.walk_node(&term.sumti);
            }
            GeneratedSimpleTermRef::FaChainTaggedSumtiTerm(term) => {
                self.walk_node(term.sumti);
            }
            GeneratedSimpleTermRef::TaggedSumtiTerm(term) => {
                self.walk_node(term.tense_modal);
                self.walk_node(term.sumti);
            }
            GeneratedSimpleTermRef::ElidedNaheFihoTagTerm(term) => {
                self.walk_node(&term.tense_modal);
                self.walk_node(&term.sumti);
            }
            GeneratedSimpleTermRef::FihoiProposalAdverbialTerm(term) => {
                self.walk_node(&term.subsentence);
            }
            GeneratedSimpleTermRef::ExpSoiAdverbialTerm(term) => {
                self.walk_node(&term.0.subsentence);
            }
            // The operand tree is walked directly rather than through the whole termset node, so
            // the opening forethought connective is skipped exactly as it is for the NUhI-present
            // termset below: this walk visits term operands, not the connective that joins them.
            GeneratedSimpleTermRef::GekTermset(term) => {
                self.walk_node(term.0.operands.as_ref());
            }
            GeneratedSimpleTermRef::ForethoughtTermset(term) => {
                for term in &term.terms {
                    self.walk_node(term);
                }
                for term in &term.first_branch.terms {
                    self.walk_node(term);
                }
            }
            GeneratedSimpleTermRef::NuhiTermset(term) => {
                for term in &term.termset {
                    self.walk_node(term);
                }
            }
            GeneratedSimpleTermRef::TaggedSumtiBeforeTagTerm(term) => {
                self.walk_node(&term.0);
            }
            GeneratedSimpleTermRef::NaKuTerm(_) | GeneratedSimpleTermRef::BareNaTerm(_) => {}
        }
    }
}

impl<'index, 'tree> GeneratedSyntaxTreeWalker<'tree>
    for GeneratedPlaceAnalysisBuilder<'index, 'tree>
{
    #[requires(true)]
    #[ensures(true)]
    fn walk_text(&mut self, node: &'tree GeneratedTextSyntax) {
        for free_modifier in &node.leading_free_modifiers {
            self.walk_node(free_modifier);
        }
        for statement in &node.leading_i_statements {
            for free_modifier in &statement.free_modifiers {
                self.walk_node(free_modifier);
            }
        }
        if let Some(paragraphs) = node.paragraphs.as_deref() {
            self.walk_node(paragraphs);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_text_body(&mut self, node: &'tree generated::TextBodySyntax) {
        for statement in &node.leading_i_statements {
            for free_modifier in &statement.free_modifiers {
                self.walk_node(free_modifier);
            }
        }
        if let Some(paragraphs) = node.paragraphs.as_deref() {
            self.walk_node(paragraphs);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_text_paragraphs(&mut self, node: &'tree generated::TextParagraphsSyntax) {
        match node {
            generated::TextParagraphsSyntax::TextParagraphWithAdditionalNiho(paragraphs) => {
                self.walk_node(paragraphs);
            }
            generated::TextParagraphsSyntax::TextNihoParagraphs(paragraphs) => {
                for paragraph in &paragraphs.0 {
                    self.walk_node(paragraph);
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_text_paragraph_with_additional_niho(
        &mut self,
        node: &'tree generated::TextParagraphWithAdditionalNihoSyntax,
    ) {
        self.walk_node(&node.first);
        for paragraph in &node.additional_niho {
            self.walk_node(paragraph);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_paragraph(&mut self, node: &'tree generated::ParagraphSyntax) {
        self.walk_node(&node.0);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_niho_paragraph(&mut self, node: &'tree generated::NihoParagraphSyntax) {
        for free_modifier in &node.free_modifiers {
            self.walk_node(free_modifier);
        }
        if let Some(statements) = node.statements.as_deref() {
            self.walk_node(statements);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_paragraph_statement_sequence(
        &mut self,
        node: &'tree generated::ParagraphStatementSequenceSyntax,
    ) {
        self.walk_node(&node.initial.0);
        for statement in &node.following {
            for free_modifier in &statement.free_modifiers {
                self.walk_node(free_modifier);
            }
            if let Some(statement) = statement.statement.as_deref() {
                self.walk_node(statement);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_statement_or_fragment(&mut self, node: &'tree generated::StatementOrFragmentSyntax) {
        match node {
            generated::StatementOrFragmentSyntax::StatementOrFragmentStatement(statement) => {
                self.walk_node(&statement.0);
            }
            generated::StatementOrFragmentSyntax::FragmentStatement(fragment) => {
                self.walk_node(fragment);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_statement(&mut self, node: &'tree generated::StatementSyntax) {
        match node {
            generated::StatementSyntax::StatementBase(statement) => {
                self.walk_node(statement);
            }
            generated::StatementSyntax::IStatementConnection(connection) => {
                self.walk_node(&connection.leading_statement);
                for continuation in &connection.continuations {
                    self.walk_node(continuation);
                }
            }
            generated::StatementSyntax::BoStatementConnection(connection) => {
                self.walk_node(connection);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_statement_join(&mut self, node: &'tree generated::StatementJoinSyntax) {
        if let Some(statement) = node.trailing_statement.as_deref() {
            self.walk_node(statement);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bo_statement_connection(
        &mut self,
        node: &'tree generated::BoStatementConnectionSyntax,
    ) {
        self.walk_node(&node.leading_statement);
        if let Some(statement) = node.trailing_statement.as_deref() {
            self.walk_node(statement);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_sentence_trailer(&mut self, node: &'tree generated::ExpSentenceTrailerSyntax) {
        for modifier in &node.free_modifiers {
            self.walk_node(modifier);
        }
        self.walk_node(&node.subsentence);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_statement_atom(&mut self, node: &'tree generated::StatementAtomSyntax) {
        match node {
            generated::StatementAtomSyntax::BridiStatement(statement) => {
                self.walk_node(statement);
            }
            generated::StatementAtomSyntax::TextGroupStatement(statement) => {
                self.walk_node(statement);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_text_group_statement(&mut self, node: &'tree generated::TextGroupStatementSyntax) {
        if let Some(tense_modal) = node.tense_modal.as_deref() {
            self.walk_node(tense_modal);
        }
        self.walk_node(&node.text);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_statement(&mut self, node: &'tree generated::BridiStatementSyntax) {
        self.analyze_predicate(&node.0);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_statement_base(&mut self, node: &'tree generated::StatementBaseSyntax) {
        match node {
            generated::StatementBaseSyntax::PrenexStatement(statement) => {
                for term in &statement.prenex_terms {
                    self.walk_node(term);
                }
                self.walk_node(&statement.inner_statement);
            }
            generated::StatementBaseSyntax::BridiStatement(statement) => {
                self.walk_node(statement);
            }
            generated::StatementBaseSyntax::TextGroupStatement(statement) => {
                self.walk_node(statement);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_subbridi(&mut self, node: &'tree generated::SubbridiSyntax) {
        match node {
            generated::SubbridiSyntax::BridiSubbridi(subbridi) => {
                self.analyze_predicate(&subbridi.0);
            }
            generated::SubbridiSyntax::PrenexSubbridi(subbridi) => {
                for term in &subbridi.prenex_terms {
                    self.walk_node(term);
                }
                self.walk_node(&subbridi.inner_subbridi);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi(&mut self, node: &'tree generated::BridiSyntax) {
        self.analyze_predicate(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_term(&mut self, node: &'tree generated::TermSyntax) {
        match node {
            generated::TermSyntax::PeheTermsetConnection(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::TermSyntax::TermsetGroup(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::TermSyntax::ConnectedTerm(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::TermSyntax::StagBoundTermConnection(term) => self.walk_node(term),
            _ => generated::walk::term(self, node),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_simple_term(&mut self, node: &'tree generated::SimpleTermSyntax) {
        self.walk_simple_term_leaf(GeneratedSimpleTermRef::from_simple(node));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_cehe_term(&mut self, node: &'tree generated::CeheTermSyntax) {
        match node {
            generated::CeheTermSyntax::TermsetGroup(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::CeheTermSyntax::ConnectedTerm(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::CeheTermSyntax::StagBoundTermConnection(term) => self.walk_node(term),
            _ => {
                let Some(leaf) = GeneratedSimpleTermRef::from_cehe(node) else {
                    unreachable!("CEhE-level leaf conversion rejected a non-connection variant")
                };
                self.walk_simple_term_leaf(leaf);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_loose_term(&mut self, node: &'tree generated::LooseTermSyntax) {
        match node {
            generated::LooseTermSyntax::ConnectedTerm(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::LooseTermSyntax::StagBoundTermConnection(term) => self.walk_node(term),
            _ => {
                let Some(leaf) = GeneratedSimpleTermRef::from_loose(node) else {
                    unreachable!("loose-level leaf conversion rejected a non-connection variant")
                };
                self.walk_simple_term_leaf(leaf);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_nonabs_term(&mut self, node: &'tree generated::NonabsTermSyntax) {
        match node {
            generated::NonabsTermSyntax::ConnectedTerm(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::NonabsTermSyntax::StagBoundTermConnection(term) => self.walk_node(term),
            _ => {
                let Some(leaf) = GeneratedSimpleTermRef::from_nonabs(node) else {
                    unreachable!("nonabs-level leaf conversion rejected a non-connection variant")
                };
                self.walk_simple_term_leaf(leaf);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bound_term(&mut self, node: &'tree generated::BoundTermSyntax) {
        let Some(node) = GeneratedSimpleTermRef::from_bound(node) else {
            return;
        };
        self.walk_simple_term_leaf(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_sumti(&mut self, node: &'tree generated::SumtiSyntax) {
        generated::walk::sumti(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_selbri(&mut self, node: &'tree generated::SelbriSyntax) {
        self.analyze_relation(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_relative_clause_list(&mut self, node: &'tree generated::RelativeClauseListSyntax) {
        generated::walk::relative_clause_list(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_text_quote(&mut self, node: &'tree generated::TextQuoteSyntax) {
        self.walk_node(&node.text);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_quote(&mut self, node: &'tree generated::QuoteSyntax) {
        if let generated::QuoteSyntax::TextQuote(quote) = node {
            self.walk_node(&quote.text);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_linkargs(&mut self, node: &'tree generated::LinkargsSyntax) {
        generated::walk::linkargs(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bei_link(&mut self, node: &'tree generated::BeiLinkSyntax) {
        self.walk_node(&node.link);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_quantifier(&mut self, node: &'tree generated::QuantifierSyntax) {
        match node {
            generated::QuantifierSyntax::MeksoQuantifier(quantifier) => {
                self.walk_node(&quantifier.mekso);
            }
            generated::QuantifierSyntax::ExpMeksoQuantifier(quantifier) => {
                self.walk_node(&quantifier.0);
            }
            generated::QuantifierSyntax::PaRunQuantifier(_) => {}
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso(&mut self, node: &'tree generated::MeksoSyntax) {
        match node {
            generated::MeksoSyntax::InfixMekso(expression) => {
                self.walk_node(&expression.first_expression);
                for continuation in &expression.continuations {
                    self.walk_node(&continuation.operator);
                    self.walk_node(&continuation.right_expression);
                }
            }
            generated::MeksoSyntax::ReversePolishMekso(expression) => {
                self.walk_node(&expression.parts);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_precedence(&mut self, node: &'tree generated::MeksoPrecedenceSyntax) {
        self.walk_node(&node.left_expression);
        if let Some(tail) = &node.tail {
            self.walk_node(&tail.operator);
            self.walk_node(&tail.right_expression);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_base(&mut self, node: &'tree generated::MeksoBaseSyntax) {
        match node {
            generated::MeksoBaseSyntax::MeksoOperand(operand) => {
                self.walk_node(operand);
            }
            generated::MeksoBaseSyntax::ForethoughtCallMekso(call) => {
                self.walk_node(&call.operator);
                for operand in &call.operands {
                    self.walk_node(operand);
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_operand(&mut self, node: &'tree generated::MeksoOperandSyntax) {
        let connected = &node.connected_expression.0;
        self.walk_node(&connected.first);
        for continuation in &connected.links {
            self.walk_node(&continuation.trailing_expression);
        }
        if let Some(group) = &node.grouped_continuation {
            if let Some(tense_modal) = group.tense_modal.as_deref() {
                self.walk_node(tense_modal);
            }
            self.walk_node(&group.inner_expression);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bound_or_simple_mekso_operand(
        &mut self,
        node: &'tree generated::BoundOrSimpleMeksoOperandSyntax,
    ) {
        match node {
            generated::BoundOrSimpleMeksoOperandSyntax::BoundMeksoOperand(operand) => {
                self.walk_node(&operand.left_expression);
                if let Some(tense_modal) = operand.tense_modal.as_deref() {
                    self.walk_node(tense_modal);
                }
                self.walk_node(&operand.right_expression);
            }
            generated::BoundOrSimpleMeksoOperandSyntax::SimpleMeksoOperand(operand) => {
                self.walk_node(operand);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_simple_mekso_operand(&mut self, node: &'tree generated::SimpleMeksoOperandSyntax) {
        match node {
            generated::SimpleMeksoOperandSyntax::ExpNaheBoMexOperand(operand) => {
                self.walk_node(operand);
            }
            generated::SimpleMeksoOperandSyntax::ExpNaheMexOperand(operand) => {
                self.walk_node(operand);
            }
            generated::SimpleMeksoOperandSyntax::ExpLaheMexOperand(operand) => {
                self.walk_node(operand);
            }
            generated::SimpleMeksoOperandSyntax::ForethoughtMeksoOperand(operand) => {
                self.walk_node(&operand.left_expression);
                self.walk_node(&operand.right_expression);
            }
            generated::SimpleMeksoOperandSyntax::QualifiedMeksoOperand(operand) => {
                self.walk_node(&operand.inner_expression);
            }
            generated::SimpleMeksoOperandSyntax::ScalarNegatedMeksoOperand(operand) => {
                self.walk_node(&operand.inner_expression);
            }
            generated::SimpleMeksoOperandSyntax::LaheQualifiedMeksoOperand(operand) => {
                self.walk_node(&operand.inner_expression);
            }
            generated::SimpleMeksoOperandSyntax::ParenthesizedMeksoOperand(operand) => {
                self.walk_node(&operand.inner_expression);
            }
            generated::SimpleMeksoOperandSyntax::SumtiMeksoOperand(operand) => {
                self.walk_node(&operand.sumti);
            }
            generated::SimpleMeksoOperandSyntax::SelbriMeksoOperand(operand) => {
                self.analyze_relation(&operand.selbri);
            }
            generated::SimpleMeksoOperandSyntax::ArrayMeksoOperand(operand) => {
                for expression in &operand.expressions {
                    self.walk_node(expression);
                }
            }
            generated::SimpleMeksoOperandSyntax::NumberMekso(_)
            | generated::SimpleMeksoOperandSyntax::LerfuStringMekso(_) => {}
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_reverse_polish_parts(&mut self, node: &'tree generated::ReversePolishPartsSyntax) {
        self.walk_node(&node.first_operand);
        for tail in &node.tails {
            self.walk_node(&tail.right_parts);
            self.walk_node(&tail.operator);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_operator(&mut self, node: &'tree generated::MeksoOperatorSyntax) {
        self.walk_node(&node.leading_operator);
        for continuation in &node.continuations {
            match continuation.as_ref() {
                generated::MeksoOperatorContinuationSyntax::AfterthoughtMeksoOperatorContinuation(
                    continuation,
                ) => {
                    self.walk_node(&continuation.trailing_operator);
                }
                generated::MeksoOperatorContinuationSyntax::GroupedMeksoOperatorContinuation(
                    continuation,
                ) => {
                    if let Some(tense_modal) = &continuation.tense_modal {
                        self.walk_node(tense_modal);
                    }
                    self.walk_node(&continuation.inner_operator);
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_inner_mekso_operator(&mut self, node: &'tree generated::InnerMeksoOperatorSyntax) {
        match node {
            generated::InnerMeksoOperatorSyntax::ForethoughtMeksoOperator(operator) => {
                self.walk_node(&operator.left_operator);
                self.walk_node(&operator.right_operator);
            }
            generated::InnerMeksoOperatorSyntax::BoundMeksoOperator(operator) => {
                self.walk_node(&operator.left_operator);
                if let Some(tense_modal) = &operator.tense_modal {
                    self.walk_node(tense_modal);
                }
                self.walk_node(&operator.right_operator);
            }
            generated::InnerMeksoOperatorSyntax::SimpleMeksoOperator(operator) => {
                self.walk_node(operator);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_simple_mekso_operator(&mut self, node: &'tree generated::SimpleMeksoOperatorSyntax) {
        match node {
            generated::SimpleMeksoOperatorSyntax::AtomicMeksoOperator(operator) => {
                self.walk_node(operator);
            }
            generated::SimpleMeksoOperatorSyntax::GroupedMeksoOperator(operator) => {
                self.walk_node(&operator.inner_operator);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_atomic_mekso_operator(&mut self, node: &'tree generated::AtomicMeksoOperatorSyntax) {
        match node {
            generated::AtomicMeksoOperatorSyntax::ConvertedMeksoOperator(operator) => {
                self.walk_node(&operator.inner_operator);
            }
            generated::AtomicMeksoOperatorSyntax::ScalarNegatedMeksoOperator(operator) => {
                self.walk_node(&operator.inner_operator);
            }
            generated::AtomicMeksoOperatorSyntax::SelbriMeksoOperator(operator) => {
                self.analyze_relation(&operator.selbri);
            }
            generated::AtomicMeksoOperatorSyntax::OperandMeksoOperator(operator) => {
                self.walk_node(&operator.mekso);
            }
            generated::AtomicMeksoOperatorSyntax::ExperimentalConnectiveMeksoOperator(_)
            | generated::AtomicMeksoOperatorSyntax::PrimitiveMeksoOperator(_) => {}
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_leading_term_tag_tense_modal(
        &mut self,
        node: &'tree generated::LeadingTermTagTenseModalSyntax,
    ) {
        if let generated::LeadingTermTagTenseModalSyntax::TenseModal(tense_modal) = node {
            self.walk_node(tense_modal);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_tense_modal(&mut self, node: &'tree generated::TenseModalSyntax) {
        self.walk_node(&node.0);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_tense_modal_body(&mut self, node: &'tree generated::TenseModalBodySyntax) {
        match node {
            generated::TenseModalBodySyntax::ConnectedTenseModal(tense_modal) => {
                self.walk_node(&tense_modal.first);
                for continuation in &tense_modal.continuations {
                    self.walk_node(&continuation.tense_modal);
                }
            }
            generated::TenseModalBodySyntax::TenseModalAtom(tense_modal) => {
                self.walk_node(tense_modal);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_tense_modal_atom(&mut self, node: &'tree generated::TenseModalAtomSyntax) {
        if let generated::TenseModalAtomSyntax::FihoTense(fiho) = node {
            self.analyze_relation(&fiho.selbri);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_free_modifier(&mut self, node: &'tree generated::FreeModifierSyntax) {
        match node {
            generated::FreeModifierSyntax::SeiFreeModifier(free_modifier) => {
                for term in &free_modifier.terms {
                    self.walk_node(term);
                }
                self.analyze_relation(&free_modifier.selbri);
            }
            generated::FreeModifierSyntax::ParentheticalText(free_modifier) => {
                self.walk_node(&free_modifier.text);
            }
            generated::FreeModifierSyntax::XiFreeModifier(free_modifier) => {
                match free_modifier.as_ref() {
                    generated::XiFreeModifierSyntax::XiParenthesizedFreeModifier(free_modifier) => {
                        self.walk_node(&free_modifier.expression.inner_expression);
                    }
                    generated::XiFreeModifierSyntax::ExpMex2XiFreeModifier(free_modifier) => {
                        self.walk_node(free_modifier.expression.as_ref());
                    }
                    generated::XiFreeModifierSyntax::XiNumberFreeModifier(_)
                    | generated::XiFreeModifierSyntax::XiLerfuStringFreeModifier(_) => {}
                }
            }
            generated::FreeModifierSyntax::SoiFreeModifier(free_modifier) => {
                self.walk_node(&free_modifier.leading_sumti);
                if let Some(sumti) = free_modifier.trailing_sumti.as_deref() {
                    self.walk_node(sumti);
                }
            }
            generated::FreeModifierSyntax::VocativeFreeModifier(free_modifier) => {
                if let Some(sumti) = free_modifier.sumti.as_deref() {
                    self.walk_node(sumti);
                }
            }
            generated::FreeModifierSyntax::ExpMex2MaiFreeModifier(free_modifier) => {
                self.walk_node(free_modifier.expression.as_ref());
            }
            generated::FreeModifierSyntax::TextReplacementFreeModifier(_)
            | generated::FreeModifierSyntax::MaiFreeModifier(_) => {}
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_vocative_sumti(&mut self, node: &'tree generated::VocativeSumtiSyntax) {
        match node {
            generated::VocativeSumtiSyntax::SelbriVocativeSumti(sumti) => {
                if let Some(clauses) = &sumti.leading_relative_clauses {
                    self.walk_node(clauses);
                }
                self.analyze_relation(&sumti.selbri);
                if let Some(clauses) = &sumti.trailing_relative_clauses {
                    self.walk_node(clauses);
                }
            }
            generated::VocativeSumtiSyntax::CmevlaVocativeSumti(sumti) => {
                if let Some(clauses) = &sumti.leading_relative_clauses {
                    self.walk_node(clauses);
                }
                if let Some(clauses) = &sumti.trailing_relative_clauses {
                    self.walk_node(clauses);
                }
            }
            generated::VocativeSumtiSyntax::Sumti(sumti) => self.walk_node(sumti),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_i_paragraph_statement_connective(
        &mut self,
        _node: &'tree generated::IParagraphStatementConnectiveSyntax,
    ) {
    }

    // Boundary: these paragraph/statement connective nodes are not descended
    // for place analysis. The #219 TreeVisitor spike proved that descending
    // into the `i ... bo` connective `fi'o` selbri for corpus.camxes.157/.159
    // creates frames for connective material instead of only the main
    // statement. The leading-`i` wrapper itself remains traversed because it
    // can carry semantic free modifiers such as vocatives.

    #[requires(true)]
    #[ensures(true)]
    fn walk_tagged_or_elided_sumti_tagged_elided_sumti(
        &mut self,
        _node: &'tree Arc<generated::TaggedElidedSumtiSyntax>,
    ) {
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_sumti_base_pro_sumti(&mut self, _node: &'tree Arc<generated::ProSumtiSyntax>) {}

    #[requires(true)]
    #[ensures(true)]
    fn walk_sumti_base_name_sumti(&mut self, node: &'tree Arc<generated::NameSumtiSyntax>) {
        generated::walk::name_sumti(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_sumti_base_lerfu_string_sumti(
        &mut self,
        _node: &'tree Arc<generated::LerfuStringSumtiSyntax>,
    ) {
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_fragment_statement_ek_fragment(
        &mut self,
        _node: &'tree Arc<generated::EkFragmentSyntax>,
    ) {
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_fragment_statement_gihek_fragment(
        &mut self,
        _node: &'tree Arc<generated::GihekFragmentSyntax>,
    ) {
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_fragment_statement_multiple_na_fragment(
        &mut self,
        _node: &'tree Arc<generated::MultipleNaFragmentSyntax>,
    ) {
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_fragment_statement_single_na_fragment(
        &mut self,
        _node: &'tree Arc<generated::SingleNaFragmentSyntax>,
    ) {
    }
}

// The generated walk visits leading terms outside in and trailing terms
// inside out. Only the central GIK separates the two arms (CLL 14.77).
#[invariant(true)]
struct NormalTermPlan<'pass, 'index, 'tree> {
    builder: &'pass mut GeneratedPlaceAnalysisBuilder<'index, 'tree>,
    outer: Option<&'tree generated::TermSyntax>,
    before: Option<Vec<PlacementOp>>,
    current: Vec<PlacementOp>,
}

impl<'tree> generated::TreeWalker<'tree> for NormalTermPlan<'_, '_, 'tree> {
    #[requires(self.before.is_none())]
    #[ensures(self.before.is_some() && self.current.is_empty())]
    fn walk_gik_connective(&mut self, _: &'tree generated::GikConnectiveSyntax) {
        self.before = Some(std::mem::take(&mut self.current));
    }
    #[requires(true)]
    #[ensures(true)]
    fn walk_normal_term(&mut self, node: &'tree generated::NormalTermSyntax) {
        if let Some(simple) = GeneratedSimpleTermRef::from_normal(node) {
            self.builder.assign_simple_term(
                &mut self.current,
                self.outer,
                simple,
                AssignmentSource::TermsetBranch,
            );
        } else {
            generated::walk::normal_term(self, node)
        }
    }
    #[requires(true)]
    #[ensures(true)]
    fn walk_bound_normal_term(&mut self, node: &'tree generated::BoundNormalTermSyntax) {
        if let Some(simple) = GeneratedSimpleTermRef::from_bound_normal(node) {
            self.builder.assign_simple_term(
                &mut self.current,
                self.outer,
                simple,
                AssignmentSource::TermsetBranch,
            );
        } else {
            generated::walk::bound_normal_term(self, node)
        }
    }
    #[requires(true)]
    #[ensures(true)]
    fn walk_normal_term_atom(&mut self, node: &'tree generated::NormalTermAtomSyntax) {
        self.builder.assign_simple_term(
            &mut self.current,
            self.outer,
            GeneratedSimpleTermRef::from_normal_atom(node),
            AssignmentSource::TermsetBranch,
        );
    }
    #[requires(true)]
    #[ensures(true)]
    fn walk_term_afterthought_connective(
        &mut self,
        node: &'tree generated::TermAfterthoughtConnectiveSyntax,
    ) {
        self.builder.walk_node(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_tense_modal(&mut self, node: &'tree generated::TenseModalSyntax) {
        self.builder.walk_node(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_free_modifier(&mut self, node: &'tree generated::FreeModifierSyntax) {
        // A modifier's internal terms belong to that modifier, not to the BE cursor.
        self.builder.walk_node(node);
    }
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct GeneratedBridiTailAnalysis<'tree> {
    shared: bool,
    frames: Vec<SelbriPlaceFrameId>,
    terms: Vec<&'tree [Arc<generated::TermSyntax>]>,
    steps: Vec<PlacementOp>,
}

#[invariant(true)]
#[derive(Debug)]
struct PlacementPlan {
    frame: SelbriPlaceFrameId,
    predicate: Option<Vec<PlacementOp>>,
}

#[invariant(::Argument => true)]
#[invariant(::Branches(_) => true)]
#[invariant(::Termset(_) => true)]
#[invariant(::Wrapper(_) => true)]
#[invariant(::Destination(_) => true)]
#[invariant(::Modifier(_) => true)]
#[derive(Debug, Clone)]
enum PlacementOp {
    Wrapper(SelbriPlaceFrameId),
    Destination(SelbriPlaceFrameId),
    Modifier(SelbriPlaceFrameId),
    Tail,
    Branches(Vec<Vec<PlacementOp>>),
    Termset(Vec<Vec<PlacementOp>>),
    Argument {
        sumti: SumtiNodeId,
        term: Option<TermNodeId>,
        explicit: Option<PlaceSlot>,
        source: AssignmentSource,
    },
}

#[requires(true)]
#[ensures(true)]
fn govern_unmarked(steps: &mut [PlacementOp], tag: RawSyntaxNodeId) {
    for step in steps {
        match step {
            PlacementOp::Termset(arms) => {
                for arm in arms {
                    govern_unmarked(arm, tag);
                }
            }
            PlacementOp::Argument {
                explicit, source, ..
            } if explicit.is_none() => {
                *explicit = Some(modal_slot(Some(tag)));
                *source = AssignmentSource::ModalTerm;
            }
            _ => {}
        }
    }
}

// Exhaustion sorts after every supported place, so minimum-place updates preserve it.
#[invariant(::Numbered(_) => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum NextPlace {
    Numbered(NonZeroU8),
    Exhausted,
}

impl NextPlace {
    const FIRST: Self = Self::Numbered(NonZeroU8::MIN);
    const SECOND: Self = Self::Numbered(NonZeroU8::new(2).expect("two is non-zero"));

    #[requires(true)]
    #[ensures(ret > NextPlace::Numbered(place))]
    fn after(place: NonZeroU8) -> Self {
        place.checked_add(1).map_or(Self::Exhausted, Self::Numbered)
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FramePlace {
    frame: SelbriPlaceFrameId,
    slot: PlaceSlot,
}

#[derive(Debug, Default)]
#[invariant(true)]
struct PlaceSites {
    nodes: HashSet<RawSyntaxNodeId>,
    empty: bool,
    deleted: bool,
}

impl PlaceSites {
    #[requires(true)]
    #[ensures(true)]
    fn target(&self) -> Option<ReferenceTarget> {
        match self.nodes.len() {
            1 if !self.empty && !self.deleted => {
                self.nodes.iter().next().copied().map(target_resolved_node)
            }
            0 if self.empty || !self.deleted => Some(target_unresolved("place value unspecified")),
            0 => Some(target_unresolved("place deleted")),
            _ => None,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Default)]
struct SavedRoutes {
    crossed_join: bool,
    // Dictionary destination and nearest written row, if any.
    paths: SmallVec<[(FramePlace, Option<(FramePlace, Mask)>); 1]>,
}

#[invariant(filled[0] & 1 == 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlacePosition {
    next: NextPlace,
    filled: [u64; 4],
}

impl PlacePosition {
    #[requires(true)]
    #[ensures(ret.next == next && ret.filled == [0; 4])]
    fn empty(next: NextPlace) -> Self {
        new!(PlacePosition {
            next,
            filled: [0; 4]
        })
    }

    #[requires(true)]
    #[ensures(ret == (self.filled[usize::from(place.get() / 64)] & (1u64 << (place.get() % 64)) != 0))]
    fn contains(self, place: NonZeroU8) -> bool {
        self.filled[usize::from(place.get() / 64)] & (1u64 << (place.get() % 64)) != 0
    }

    #[requires(true)]
    #[ensures(ret >= self.next)]
    #[ensures(!matches!(ret, NextPlace::Numbered(p) if self.contains(p)))]
    #[expensive_ensures((1..=u8::MAX).filter_map(NonZeroU8::new).all(|p| {
        let n = NextPlace::Numbered(p);
        n < self.next || n >= ret || self.contains(p)
    }))]
    fn first_free(self) -> NextPlace {
        match self.next {
            NextPlace::Numbered(start) => clear_place(&self.filled, start, NonZeroU8::MIN)
                .map_or(NextPlace::Exhausted, NextPlace::Numbered),
            NextPlace::Exhausted => NextPlace::Exhausted,
        }
    }
}

// CLL §5.7, example 5.69 and https://github.com/int19h/cll/issues/658.
// A closed list exposes the clear places in order, starting at x1.
// Within a list the cursor asks for the first clear place from its current position.
#[requires(filled[0] & 1 == 0)]
#[ensures(ret.is_none_or(|p| p >= start && p >= rank &&
    filled[usize::from(p.get()/64)] & (1u64 << (p.get()%64)) == 0))]
#[ensures(*filled == [0;4] -> ret == start.checked_add(rank.get()-1))]
#[expensive_ensures({
    let end = ret.unwrap_or(NonZeroU8::MAX);
    let clear = (start.get()..=end.get()).filter(|n|
        filled[usize::from(*n/64)] & (1u64 << (*n%64)) == 0).count();
    if ret.is_some() { clear == usize::from(rank.get()) } else { clear < usize::from(rank.get()) }
})]
fn clear_place(filled: &[u64; 4], start: NonZeroU8, rank: NonZeroU8) -> Option<NonZeroU8> {
    let mut left = rank.get();
    for n in start.get()..=u8::MAX {
        if filled[usize::from(n / 64)] & (1u64 << (n % 64)) == 0 {
            left -= 1;
            if left == 0 {
                return NonZeroU8::new(n);
            }
        }
    }
    None
}

#[invariant(match slot {
    PlaceSlot::Numbered(place) => position.contains(*place) && position.next == NextPlace::after(*place),
    _ => true,
})]
#[derive(Debug, Clone, Copy)]
struct PlaceStep {
    slot: PlaceSlot,
    position: PlacePosition,
}

// CLL §9.3 permits a repeated FA. A modal or fai leaves the count alone
// (CLL 9.26 and 9.83). A place question advances without claiming a place.
#[requires(true)]
#[ensures(match explicit {
    Some(slot) => ret.is_some_and(|step| step.slot == slot),
    None => ret.map_or(NextPlace::Exhausted, |step| match step.slot {
        PlaceSlot::Numbered(p) => NextPlace::Numbered(p),
        _ => unreachable!(),
    }) == position.first_free(),
})]
#[ensures(ret.is_none_or(|step| match step.slot {
    PlaceSlot::Numbered(p) => {
        let mut bits = position.filled;
        bits[usize::from(p.get() / 64)] |= 1u64 << (p.get() % 64);
        step.position.filled == bits
    }
    PlaceSlot::Modal(_) | PlaceSlot::Fai => step.position == position,
    PlaceSlot::PlaceQuestion => step.position.filled == position.filled &&
        step.position.next == match position.next {
            NextPlace::Numbered(p) => NextPlace::after(p),
            NextPlace::Exhausted => NextPlace::Exhausted,
        },
}))]
fn advance_place(position: PlacePosition, explicit: Option<PlaceSlot>) -> Option<PlaceStep> {
    let slot = match explicit {
        Some(slot) => slot,
        None => match position.first_free() {
            NextPlace::Numbered(p) => numbered_slot(p),
            NextPlace::Exhausted => return None,
        },
    };
    let mut data = position.into_data();
    match slot {
        PlaceSlot::Numbered(p) => {
            data.filled[usize::from(p.get() / 64)] |= 1u64 << (p.get() % 64);
            data.next = NextPlace::after(p);
        }
        PlaceSlot::PlaceQuestion => {
            if let NextPlace::Numbered(p) = data.next {
                data.next = NextPlace::after(p);
            }
        }
        PlaceSlot::Modal(_) | PlaceSlot::Fai => {}
    }
    Some(new!(PlaceStep {
        slot,
        position: PlacePosition::from_data(data)
    }))
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
struct PlaceCursor {
    taken: Mask,
    wrappers: Vec<SelbriPlaceFrameId>,
    frame: SelbriPlaceFrameId,
    position: PlacePosition,
}

// The next operation is common to these paths. Preserve source order.
#[requires(true)]
#[expensive_ensures(cursors.iter().enumerate().all(|(i,c)| !cursors[..i].contains(c)))]
#[expensive_ensures({let before=old(cursors.clone()); before.iter().all(|c|cursors.contains(c)) && cursors.iter().all(|c|before.contains(c))})]
fn merge_positions(cursors: &mut Vec<PlaceCursor>) {
    let mut kept = 0;
    for i in 0..cursors.len() {
        if !cursors[..kept].contains(&cursors[i]) {
            cursors.swap(kept, i);
            kept += 1;
        }
    }
    cursors.truncate(kept);
}

impl PlaceCursor {
    #[requires(true)]
    #[ensures(ret.frame == frame && ret.position.next == start)]
    fn new_at(frame: SelbriPlaceFrameId, start: NextPlace) -> Self {
        Self {
            frame,
            taken: [0; 4],
            wrappers: Vec::new(),
            position: PlacePosition::empty(start),
        }
    }

    #[requires(true)]
    #[ensures(ret.is_err() -> explicit.is_none() && self.position.first_free() == NextPlace::Exhausted)]
    fn advance(
        &mut self,
        explicit: Option<PlaceSlot>,
    ) -> Result<PlaceSlot, ReferenceAnalysisError> {
        let step = advance_place(self.position, explicit)
            .ok_or(ReferenceAnalysisError::NumberedPlaceExhausted { frame: self.frame })?;
        self.position = step.position;
        Ok(step.slot)
    }

    #[requires(true)]
    #[ensures(self.position.next >= minimum)]
    fn ensure_next_place_at_least(&mut self, minimum: NextPlace) {
        self.position = self
            .position
            .with_data(data! { next: self.position.next.max(minimum) });
    }
}

#[derive(Debug)]
#[invariant(true)]
pub struct GeneratedSyntaxIndex<'tree> {
    nodes: Vec<GeneratedIndexedSyntaxNode<'tree>>,
    soi: Vec<RawSyntaxNodeId>,
    by_ref: HashMap<GeneratedSyntaxNodeRef<'tree>, RawSyntaxNodeId>,
    root: TextNodeId,
}

#[derive(Debug)]
#[invariant(true)]
struct GeneratedIndexedSyntaxNode<'tree> {
    node: GeneratedSyntaxNodeRef<'tree>,
    metadata: SyntaxNodeMetadata,
}

impl<'tree> GeneratedSyntaxIndex<'tree> {
    /// Index `root`, stopping further mutation once `cancellation` is set.
    ///
    /// `visit_in_order` cannot abort, so a flag set mid-walk still visits the
    /// remaining nodes. Those visits do not record nodes. The partial index is
    /// dropped and the caller receives [`ReferenceAnalysisError::Interrupted`].
    #[requires(true)]
    #[ensures(ret.as_ref().is_ok_and(|index| !index.nodes.is_empty()) || ret.is_err())]
    pub fn new(
        root: &'tree GeneratedTextSyntax,
        cancellation: &CancellationToken,
    ) -> Result<Self, ReferenceAnalysisError> {
        if cancellation.is_cancelled_entry() {
            return Err(ReferenceAnalysisError::Interrupted);
        }
        let mut builder = GeneratedSyntaxIndexBuilder::new(cancellation);
        {
            let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
                "semantics.index",
            ));
            root.visit_in_order(&mut builder);
        }
        if builder.cancelled {
            return Err(ReferenceAnalysisError::Interrupted);
        }
        let root_ref = root
            .as_node_ref()
            .ok_or(ReferenceAnalysisError::MissingRootNode)?;
        let root_raw = builder
            .by_ref
            .get(&root_ref)
            .copied()
            .ok_or(ReferenceAnalysisError::MissingRootNode)?;
        Ok(Self {
            nodes: builder.nodes,
            soi: builder.soi,
            by_ref: builder.by_ref,
            root: TextNodeId(root_raw),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn root(&self) -> TextNodeId {
        self.root
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn node_count(&self) -> usize {
        self.nodes.len()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn node(&self, id: RawSyntaxNodeId) -> Option<GeneratedSyntaxNodeRef<'tree>> {
        self.nodes.get(id.0).map(|node| node.node)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn metadata(&self, id: RawSyntaxNodeId) -> Option<&SyntaxNodeMetadata> {
        self.nodes.get(id.0).map(|node| &node.metadata)
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn id_of(&self, node: GeneratedSyntaxNodeRef<'tree>) -> Option<RawSyntaxNodeId> {
        self.by_ref.get(&node).copied()
    }

    #[requires(true)]
    #[ensures(true)]
    fn id_for_tree_node<N: GeneratedSyntaxTreeNode>(
        &self,
        node: &'tree N,
    ) -> Option<RawSyntaxNodeId> {
        node.as_node_ref().and_then(|node| self.id_of(node))
    }
}

#[derive(Debug)]
#[invariant(true)]
struct GeneratedSyntaxIndexBuilder<'tree> {
    nodes: Vec<GeneratedIndexedSyntaxNode<'tree>>,
    soi: Vec<RawSyntaxNodeId>,
    by_ref: HashMap<GeneratedSyntaxNodeRef<'tree>, RawSyntaxNodeId>,
    stack: Vec<RawSyntaxNodeId>,
    leaf_index: usize,
    cancellation: CancellationToken,
    cancelled: bool,
    /// Enters that happened after the flag was set. Their exits only unwind this count.
    skipped: usize,
}

impl<'tree> GeneratedSyntaxIndexBuilder<'tree> {
    #[requires(true)]
    #[ensures(ret.nodes.is_empty())]
    fn new(cancellation: &CancellationToken) -> Self {
        Self {
            nodes: Vec::new(),
            soi: Vec::new(),
            by_ref: HashMap::new(),
            stack: Vec::new(),
            leaf_index: 0,
            cancellation: cancellation.clone(),
            cancelled: false,
            skipped: 0,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn record_source_span(&mut self, span: &SourceSpan) {
        for id in &self.stack {
            if let Some(node) = self.nodes.get_mut(id.0) {
                let mut metadata = node.metadata.clone().into_data();
                if metadata.first_source_span.is_none() {
                    metadata.first_source_span = Some(span.clone());
                }
                metadata.last_source_span = Some(span.clone());
                node.metadata = SyntaxNodeMetadata::from_data(metadata);
            }
        }
        self.leaf_index += 1;
    }
}

impl<'tree> TreeVisitor<'tree> for GeneratedSyntaxIndexBuilder<'tree> {
    type Node = GeneratedSyntaxNodeRef<'tree>;
    type Atom = GeneratedSyntaxAtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        if self.cancelled || self.skipped > 0 || self.cancellation.is_cancelled() {
            self.cancelled = true;
            self.skipped += 1;
            return;
        }
        let id = RawSyntaxNodeId(self.nodes.len());
        // The generated traversal sees every free modifier, including
        // those on tokens that the discourse walk otherwise skips.
        if matches!(
            node,
            GeneratedSyntaxNodeRef::FreeModifierSyntaxSoiFreeModifier(_)
        ) {
            self.soi.push(id);
        }
        let parent = self.stack.last().copied();
        let metadata = new!(SyntaxNodeMetadata {
            id: id,
            parent: parent,
            preorder: id.0,
            depth: self.stack.len(),
            leaf_start: self.leaf_index,
            leaf_end: self.leaf_index,
            first_source_span: None,
            last_source_span: None,
        });
        self.nodes
            .push(GeneratedIndexedSyntaxNode { node, metadata });
        self.by_ref.insert(node, id);
        self.stack.push(id);
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, node: Self::Node) {
        if self.skipped > 0 {
            self.skipped -= 1;
            return;
        }
        let Some(id) = self.stack.pop() else {
            return;
        };
        debug_assert_eq!(self.nodes[id.0].node, node);
        self.nodes[id.0].metadata = self.nodes[id.0].metadata.clone().with_data(data! {
            leaf_end: self.leaf_index,
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        if self.cancelled || self.skipped > 0 || self.cancellation.is_cancelled() {
            self.cancelled = true;
            return;
        }
        match atom {
            GeneratedSyntaxAtomRef::Token(token) => {
                for span in token.source_spans() {
                    self.record_source_span(span);
                }
            }
        }
    }
}

#[derive(Debug, Clone)]
#[invariant(true)]
struct SumtiMention {
    source: SumtiNodeId,
    target: SumtiNodeId,
    position: usize,
    available_to_ri: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct NodeMention {
    source: RawSyntaxNodeId,
    target: RawSyntaxNodeId,
    position: usize,
}

#[requires(true)]
#[ensures(ret.0 == mention.position)]
fn sumti_mention_sort_key(mention: &SumtiMention) -> (usize, usize) {
    (mention.position, mention.source.0.0)
}

#[requires(true)]
#[ensures(ret.0 == mention.position)]
fn node_mention_sort_key(mention: &NodeMention) -> (usize, usize) {
    (mention.position, mention.source.0)
}

#[requires(true)]
#[ensures(mentions.len() == old(mentions.len()) + 1)]
fn insert_sumti_mention_sorted(mentions: &mut Vec<SumtiMention>, mention: SumtiMention) {
    let key = sumti_mention_sort_key(&mention);
    if mentions
        .last()
        .is_none_or(|existing| sumti_mention_sort_key(existing) <= key)
    {
        mentions.push(mention);
        return;
    }
    let index = mentions.partition_point(|existing| sumti_mention_sort_key(existing) <= key);
    mentions.insert(index, mention);
}

#[requires(true)]
#[ensures(mentions.len() == old(mentions.len()) + 1)]
fn insert_node_mention_sorted(mentions: &mut Vec<NodeMention>, mention: NodeMention) {
    let key = node_mention_sort_key(&mention);
    if mentions
        .last()
        .is_none_or(|existing| node_mention_sort_key(existing) <= key)
    {
        mentions.push(mention);
        return;
    }
    let index = mentions.partition_point(|existing| node_mention_sort_key(existing) <= key);
    mentions.insert(index, mention);
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
enum CeiLabel {
    Broda,
    Brode,
    Brodi,
    Brodo,
    Brodu,
    Buha,
    Buhe,
    Buhi,
}

impl CeiLabel {
    #[requires(true)]
    #[ensures(true)]
    fn from_broda_word_like(word_like: &WordLike) -> Option<Self> {
        let word = word_like.bare_word()?;
        match word.canonical_phonemes().as_str() {
            "broda" => Some(Self::Broda),
            "brode" => Some(Self::Brode),
            "brodi" => Some(Self::Brodi),
            "brodo" => Some(Self::Brodo),
            "brodu" => Some(Self::Brodu),
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_buha_cmavo(cmavo: Cmavo) -> Option<Self> {
        match cmavo {
            Cmavo::Buha => Some(Self::Buha),
            Cmavo::Buhe => Some(Self::Buhe),
            Cmavo::Buhi => Some(Self::Buhi),
            _ => None,
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct CeiAssignmentSource {
    label: CeiLabel,
    node: RawSyntaxNodeId,
}

#[derive(Debug)]
#[invariant(true)]
struct GeneratedPrenexCeiAssignmentSourceCollector<'index, 'tree> {
    index: &'index GeneratedSyntaxIndex<'tree>,
    skip_depth: usize,
    sources: Vec<CeiAssignmentSource>,
}

impl<'index, 'tree> GeneratedPrenexCeiAssignmentSourceCollector<'index, 'tree> {
    #[requires(true)]
    #[ensures(ret.skip_depth == 0)]
    #[ensures(ret.sources.is_empty())]
    fn new(index: &'index GeneratedSyntaxIndex<'tree>) -> Self {
        Self {
            index,
            skip_depth: 0,
            sources: Vec::new(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn into_sources(self) -> Vec<CeiAssignmentSource> {
        self.sources
    }

    #[requires(true)]
    #[ensures(true)]
    fn raw_for_node<N: GeneratedSyntaxTreeNode>(&self, node: &'tree N) -> RawSyntaxNodeId {
        self.index.id_for_tree_node(node).unwrap_or_else(|| {
            panic!(
                "generated syntax node belongs to indexed syntax tree: {:?}",
                node.as_node_ref().map(|node| node.constructor_name())
            )
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn record_assignment(&mut self, unit: &'tree generated::LinkedTanruUnitForCeiSyntax) {
        if let Some(label) = generated_relation_unit_assignment_label(unit) {
            let node = self.raw_for_node(unit);
            self.sources.push(CeiAssignmentSource { label, node });
        }
    }
}

impl<'index, 'tree> TreeVisitor<'tree>
    for GeneratedPrenexCeiAssignmentSourceCollector<'index, 'tree>
{
    type Node = GeneratedSyntaxNodeRef<'tree>;
    type Atom = GeneratedSyntaxAtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        if self.skip_depth > 0 {
            self.skip_depth += 1;
            return;
        }
        // A description has already bound its own relation during the term walk.
        if generated_prenex_binding_should_skip_node(node)
            || matches!(
                node,
                GeneratedSyntaxNodeRef::SumtiBaseSyntaxDescriptorWithOuterQuantifierSumti(_)
                    | GeneratedSyntaxNodeRef::SumtiBaseSyntaxDescriptorWithGadriSumti(_)
                    | GeneratedSyntaxNodeRef::SumtiBaseSyntaxExpDescriptorWithLeadingSumtiSumti(_)
                    | GeneratedSyntaxNodeRef::SumtiBaseSyntaxDescriptorWithoutGadriSumti(_)
            )
        {
            self.skip_depth = 1;
            return;
        }
        if let GeneratedSyntaxNodeRef::TanruUnitSyntax(unit) = node {
            for assignment in &unit.assignments {
                self.record_assignment(assignment.tanru_unit.as_ref());
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        if self.skip_depth > 0 {
            self.skip_depth -= 1;
        }
    }
}

#[derive(Debug)]
#[invariant(true)]
struct GeneratedPrenexRelationVariableBindingCollector<'index, 'tree> {
    index: &'index GeneratedSyntaxIndex<'tree>,
    skip_depth: usize,
    bindings: Vec<(Cmavo, SelbriNodeId)>,
}

impl<'index, 'tree> GeneratedPrenexRelationVariableBindingCollector<'index, 'tree> {
    #[requires(true)]
    #[ensures(ret.skip_depth == 0)]
    #[ensures(ret.bindings.is_empty())]
    fn new(index: &'index GeneratedSyntaxIndex<'tree>) -> Self {
        Self {
            index,
            skip_depth: 0,
            bindings: Vec::new(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn into_bindings(self) -> Vec<(Cmavo, SelbriNodeId)> {
        self.bindings
    }

    #[requires(true)]
    #[ensures(true)]
    fn raw_for_node<N: GeneratedSyntaxTreeNode>(&self, node: &'tree N) -> RawSyntaxNodeId {
        self.index.id_for_tree_node(node).unwrap_or_else(|| {
            panic!(
                "generated syntax node belongs to indexed syntax tree: {:?}",
                node.as_node_ref().map(|node| node.constructor_name())
            )
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn bind_relation(&mut self, selbri: &'tree generated::SelbriSyntax) {
        if let Some(cmavo @ (Cmavo::Buha | Cmavo::Buhe | Cmavo::Buhi)) =
            generated_relation_pro_bridi_cmavo(selbri)
        {
            let target = SelbriNodeId(self.raw_for_node(selbri));
            self.bindings.push((cmavo, target));
        }
    }
}

impl<'index, 'tree> TreeVisitor<'tree>
    for GeneratedPrenexRelationVariableBindingCollector<'index, 'tree>
{
    type Node = GeneratedSyntaxNodeRef<'tree>;
    type Atom = GeneratedSyntaxAtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn enter_node(&mut self, node: Self::Node) {
        if self.skip_depth > 0 {
            self.skip_depth += 1;
            return;
        }
        if generated_prenex_binding_should_skip_node(node) {
            self.skip_depth = 1;
            return;
        }
        match node {
            GeneratedSyntaxNodeRef::DescriptorWithoutGadriSumtiSyntax(description) => {
                self.bind_relation(&description.selbri);
            }
            GeneratedSyntaxNodeRef::RelationDescriptionTailSyntax(tail) => {
                self.bind_relation(&tail.selbri);
            }
            GeneratedSyntaxNodeRef::QuantifierRelationDescriptionTailSyntax(tail) => {
                self.bind_relation(&tail.selbri);
            }
            GeneratedSyntaxNodeRef::SelbriFragmentSyntax(fragment) => {
                self.bind_relation(&fragment.0);
            }
            GeneratedSyntaxNodeRef::SelbriSimpleBridiTailSyntax(tail) => {
                self.bind_relation(&tail.selbri);
            }
            GeneratedSyntaxNodeRef::SelbriSimpleBridiTailWithoutTailTermsSyntax(tail) => {
                self.bind_relation(&tail.selbri);
            }
            _ => {}
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn exit_node(&mut self, _node: Self::Node) {
        if self.skip_depth > 0 {
            self.skip_depth -= 1;
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_prenex_binding_should_skip_node(node: GeneratedSyntaxNodeRef<'_>) -> bool {
    matches!(
        node,
        GeneratedSyntaxNodeRef::SimpleTermSyntaxFihoiProposalAdverbialTerm(_)
            | GeneratedSyntaxNodeRef::SimpleTermSyntaxExpSoiAdverbialTerm(_)
            | GeneratedSyntaxNodeRef::SimpleTermSyntaxTaggedSumtiBeforeTagTerm(_)
            | GeneratedSyntaxNodeRef::SimpleTermSyntaxNaKuTerm(_)
            | GeneratedSyntaxNodeRef::SimpleTermSyntaxBareNaTerm(_)
            | GeneratedSyntaxNodeRef::TaggedOrElidedSumtiSyntaxTaggedElidedSumti(_)
            | GeneratedSyntaxNodeRef::SumtiBaseSyntaxNumberSumti(_)
            | GeneratedSyntaxNodeRef::SumtiBaseSyntaxLerfuStringSumti(_)
            | GeneratedSyntaxNodeRef::SumtiBaseSyntaxQuotedSumti(_)
            | GeneratedSyntaxNodeRef::SumtiBaseSyntaxProSumti(_)
            | GeneratedSyntaxNodeRef::FragmentStatementSyntaxEkFragment(_)
            | GeneratedSyntaxNodeRef::FragmentStatementSyntaxGihekFragment(_)
            | GeneratedSyntaxNodeRef::FragmentStatementSyntaxMeksoFragment(_)
            | GeneratedSyntaxNodeRef::FragmentStatementSyntaxMultipleNaFragment(_)
            | GeneratedSyntaxNodeRef::FragmentStatementSyntaxSingleNaFragment(_)
            | GeneratedSyntaxNodeRef::NormalTermSyntaxNaKuTerm(_)
            | GeneratedSyntaxNodeRef::SimpleBridiTailSyntaxForethoughtSimpleBridiTail(_)
            | GeneratedSyntaxNodeRef::SimpleBridiTailWithoutTailTermsSyntaxForethoughtSimpleBridiTailWithoutTailTerms(_)
            | GeneratedSyntaxNodeRef::FreeModifierSyntaxTextReplacementFreeModifier(_)
            | GeneratedSyntaxNodeRef::FreeModifierSyntaxSeiFreeModifier(_)
            | GeneratedSyntaxNodeRef::FreeModifierSyntaxXiFreeModifier(_)
            | GeneratedSyntaxNodeRef::FreeModifierSyntaxMaiFreeModifier(_)
            | GeneratedSyntaxNodeRef::FreeModifierSyntaxSoiFreeModifier(_)
            | GeneratedSyntaxNodeRef::FreeModifierSyntaxParentheticalText(_)
            | GeneratedSyntaxNodeRef::FreeModifierSyntaxVocativeFreeModifier(_)
    )
}

#[invariant(::Ready => true)]
#[invariant(::Project => true)]
#[invariant(::Selection => true)]
#[invariant(::Reflexive => true)]
#[derive(Debug)]
enum PendingReference {
    Ready {
        kind: ReferenceKind,
        source: RawSyntaxNodeId,
        target: ReferenceTarget,
        rule: ReferenceRule,
    },
    Project {
        use_frame: SelbriPlaceFrameId,
    },
    Selection {
        argument: SumtiNodeId,
        node: RawSyntaxNodeId,
    },
    Reflexive {
        source: RawSyntaxNodeId,
        scope: ReflexiveScope,
        slot: Option<PlaceSlot>,
    },
}

#[invariant(::Sentence(_) => true)]
#[invariant(::Leading(_) => true)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
enum ReflexiveScope {
    #[default]
    Fragment,
    Parenthetical,
    Leading(usize),
    Sentence(SelbriPlaceFrameId),
}

// Boundary inventory for the prenex-binding flat scan.
//
// Prenex binding deliberately uses `TreeVisitor` instead of the recursive
// walker because it is an in-order collection pass over a bounded term slice,
// not a stateful grammar-directed traversal. These skips keep that flat scan
// aligned with the semantic boundaries enforced by the recursive walkers.
//
// Provenance:
// - Statement-connective material is a deliberate scope boundary. The failed
//   #219 spike proved that descending into the `i ... bo` connective `fi'o`
//   selbri for `corpus.camxes.157`/`.159` creates place frames for connective
//   material instead of only the main statement. The leading-`i` wrapper itself
//   is not skipped because it can carry semantic free modifiers such as
//   vocatives; only its connective child is a boundary.
// - Empty/elided, NA, fragment-connective, quote, and replacement nodes are
//   wrapper or token-only leaves for these semantic reference families.
// - Free modifiers are handled only through explicit nested entry points so
//   quote/utterance and prenex scopes remain under caller control.
#[invariant(true)]
#[derive(Debug, Default, Clone)]
struct DiscourseScope {
    koha_bindings: HashMap<Cmavo, SumtiNodeId>,
    in_description: bool,
    cei_bindings: HashMap<CeiLabel, RawSyntaxNodeId>,
    selbri_variable_bindings: HashMap<Cmavo, SelbriNodeId>,
    da_bindings: HashMap<Cmavo, SumtiNodeId>,
    sumti_mentions: Vec<SumtiMention>,
    letter_sumti_mentions: HashMap<String, Vec<SumtiMention>>,
    predicate_mentions: Vec<NodeMention>,
    current_bridi: Option<BridiNodeId>,
    predicate_stack: Vec<RawSyntaxNodeId>,
    discourse_predicate_stack: Vec<RawSyntaxNodeId>,
    abstraction_stack: Vec<RawSyntaxNodeId>,
    utterance_history: Vec<RawSyntaxNodeId>,
    current_utterance: Option<RawSyntaxNodeId>,
    pending_next_utterance_sources: Vec<RawSyntaxNodeId>,
    reflexive_scope: ReflexiveScope,
    relative_heads: Vec<SumtiNodeId>,
    dialogue: Option<Box<DiscourseScope>>,
}

#[derive(Debug)]
#[invariant(true)]
struct GeneratedDiscourseReferenceBuilder<'index, 'tree> {
    index: &'index GeneratedSyntaxIndex<'tree>,
    placement: GeneratedPlaceAnalysisBuilder<'index, 'tree>,
    pending: Vec<PendingReference>,
    saved_routes: HashMap<(FramePlace, bool, Mask), SavedRoutes>,
    projections: HashMap<SumtiPlaceAssignmentId, Vec<UseProjection>>,
    scope: DiscourseScope,
    soi: &'index [RawSyntaxNodeId],
    cancellation: CancellationToken,
    stopped: bool,
}

impl<'index, 'tree> GeneratedDiscourseReferenceBuilder<'index, 'tree> {
    #[requires(true)]
    #[ensures(ret.pending.is_empty())]
    fn new(placement: GeneratedPlaceAnalysisBuilder<'index, 'tree>) -> Self {
        Self {
            index: placement.index,
            soi: &placement.index.soi,
            cancellation: placement.cancellation.clone(),
            placement,
            pending: Vec::new(),
            saved_routes: HashMap::new(),
            projections: HashMap::new(),
            scope: DiscourseScope::default(),
            stopped: false,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(
        mut self,
    ) -> Result<(PlaceAnalysis, LinkMasks, DiscourseReferences), ReferenceAnalysisError> {
        // A cancelled walk must not flush partial utterance state into edges
        // that a caller could read as a finished analysis.
        if self.stopped || self.cancellation.is_cancelled_exit() {
            return Err(ReferenceAnalysisError::Interrupted);
        }
        self.flush_unresolved_pending_next_utterance_sources();
        if self.cancellation.is_cancelled_exit() {
            return Err(ReferenceAnalysisError::Interrupted);
        }
        self.placement.place_arguments()?;
        // Keep the original edge order even when a description has no target.
        let mut edges = Vec::with_capacity(self.pending.len());
        for request in std::mem::take(&mut self.pending) {
            let (kind, source, target, rule) = match request {
                PendingReference::Ready {
                    kind,
                    source,
                    target,
                    rule,
                } => (kind, source, target, rule),
                PendingReference::Project { use_frame } => {
                    if let Some(&row) = self.placement.bindings.get(&use_frame) {
                        self.project_row(use_frame, row);
                    }
                    continue;
                }
                PendingReference::Selection { argument, node } => {
                    let Some(target) = self.select_place(node) else {
                        continue;
                    };
                    (
                        ReferenceKind::PlaceSelection,
                        argument.0,
                        target,
                        ReferenceRule::SelectedBridiPlace,
                    )
                }
                PendingReference::Reflexive {
                    source,
                    scope,
                    slot,
                } => {
                    // Read the exposed rank before conversion or linking maps it to
                    // the dictionary (CLL §7.8 and int19h/cll#658).
                    let target =
                        if let (ReflexiveScope::Sentence(frame), Some(slot)) = (scope, slot) {
                            let mut sites = PlaceSites::default();
                            self.collect_sites(FramePlace { frame, slot }, &mut sites);
                            // Only the requesting occurrence itself is circular. A
                            // larger sumti containing it remains a possible referent.
                            if indexed_koha(self.index, SumtiNodeId(source)).and_then(voha_slot)
                                == Some(slot)
                            {
                                sites.nodes.remove(&source);
                            }
                            if !sites.nodes.is_empty() {
                                sites.deleted = false;
                            }
                            let Some(target) = sites.target() else {
                                continue;
                            };
                            target
                        } else {
                            target_unresolved(if scope == ReflexiveScope::Parenthetical {
                                "parenthetical bridi"
                            } else {
                                "no outer bridi"
                            })
                        };
                    (
                        ReferenceKind::VohaSeries,
                        source,
                        target,
                        ReferenceRule::VohaCurrentBridiPlace,
                    )
                }
            };
            edges.push(ReferenceEdge {
                id: ReferenceEdgeId(edges.len()),
                kind,
                source,
                target,
                rule,
            });
        }
        Ok((
            self.placement.places,
            self.placement.link_masks,
            DiscourseReferences {
                edges,
                projections: self.projections,
            },
        ))
    }

    #[requires(true)]
    #[ensures(self.scope.pending_next_utterance_sources.is_empty())]
    fn flush_unresolved_pending_next_utterance_sources(&mut self) {
        for source in std::mem::take(&mut self.scope.pending_next_utterance_sources) {
            self.add_edge(
                ReferenceKind::Utterance,
                source,
                target_unresolved("di'e has no following utterance"),
                ReferenceRule::DiheFollowingWhenPresent,
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_statement(&mut self, statement: &'tree generated::StatementSyntax) {
        let statement_id = StatementNodeId(self.raw_for_node(statement));
        for source in std::mem::take(&mut self.scope.pending_next_utterance_sources) {
            self.add_edge(
                ReferenceKind::Utterance,
                source,
                target_resolved_node(statement_id.0),
                ReferenceRule::DiheFollowing,
            );
        }
        let previous_utterance = self.scope.current_utterance.replace(statement_id.0);
        match statement {
            generated::StatementSyntax::StatementBase(statement) => {
                self.visit_statement_base(statement);
            }
            generated::StatementSyntax::IStatementConnection(connection) => {
                self.walk_node(&connection.leading_statement);
                for continuation in &connection.continuations {
                    self.walk_node(continuation);
                }
            }
            generated::StatementSyntax::BoStatementConnection(connection) => {
                self.walk_node(connection);
            }
        }
        self.scope.current_utterance = previous_utterance;
        self.scope.utterance_history.push(statement_id.0);
    }

    #[requires(true)]
    #[ensures(true)]
    fn begin_sentence(&mut self) {
        if self.scope.reflexive_scope != ReflexiveScope::Parenthetical {
            self.scope.reflexive_scope = ReflexiveScope::Leading(self.pending.len());
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn enter_sentence(&mut self, bridi: BridiNodeId) -> ReflexiveScope {
        let previous = self.scope.reflexive_scope;
        if previous != ReflexiveScope::Parenthetical {
            self.scope.reflexive_scope = self
                .placement
                .places
                .frames_for_node(bridi.0)
                .first()
                .copied()
                .map_or(ReflexiveScope::Fragment, ReflexiveScope::Sentence);
        }
        // SOI can precede the sentence (CLL 7.62–63). Complete just
        // these requests in place, without revisiting the modifiers.
        if let ReflexiveScope::Leading(start) = previous {
            for request in &mut self.pending[start..] {
                if let PendingReference::Reflexive { scope, .. } = request
                    && *scope == previous
                {
                    *scope = self.scope.reflexive_scope;
                }
            }
            return ReflexiveScope::Fragment;
        }
        previous
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_statement_base(&mut self, statement: &'tree generated::StatementBaseSyntax) {
        match statement {
            generated::StatementBaseSyntax::PrenexStatement(statement) => {
                let outer = self
                    .statement_main_predicate_id(&statement.inner_statement)
                    .map(|id| self.enter_sentence(id));
                let previous_da_bindings = self.scope.da_bindings.clone();
                let previous_cei_bindings = self.scope.cei_bindings.clone();
                for term in &statement.prenex_terms {
                    self.walk_node(term);
                }
                let previous_selbri_variable_bindings = self.scope.selbri_variable_bindings.clone();
                self.bind_prenex_relation_variables(&statement.prenex_terms);
                self.bind_prenex_cei_predicate_targets_for_statement(
                    &statement.prenex_terms,
                    &statement.inner_statement,
                );
                self.visit_statement(&statement.inner_statement);
                if let Some(previous) = outer {
                    self.scope.reflexive_scope = previous;
                }
                self.scope.cei_bindings = previous_cei_bindings;
                self.scope.selbri_variable_bindings = previous_selbri_variable_bindings;
                self.scope.da_bindings = previous_da_bindings;
            }
            generated::StatementBaseSyntax::BridiStatement(statement) => {
                self.walk_node(statement);
            }
            generated::StatementBaseSyntax::TextGroupStatement(statement) => {
                self.walk_node(statement);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_subbridi(&mut self, subbridi: &'tree generated::SubbridiSyntax) {
        match subbridi {
            generated::SubbridiSyntax::BridiSubbridi(subbridi) => self.visit_predicate(&subbridi.0),
            generated::SubbridiSyntax::PrenexSubbridi(subbridi) => {
                let previous_da_bindings = self.scope.da_bindings.clone();
                let previous_cei_bindings = self.scope.cei_bindings.clone();
                for term in &subbridi.prenex_terms {
                    self.walk_node(term);
                }
                let previous_selbri_variable_bindings = self.scope.selbri_variable_bindings.clone();
                self.bind_prenex_relation_variables(&subbridi.prenex_terms);
                self.bind_prenex_cei_predicate_targets_for_subbridi(
                    &subbridi.prenex_terms,
                    &subbridi.inner_subbridi,
                );
                self.visit_subbridi(&subbridi.inner_subbridi);
                self.scope.cei_bindings = previous_cei_bindings;
                self.scope.selbri_variable_bindings = previous_selbri_variable_bindings;
                self.scope.da_bindings = previous_da_bindings;
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_predicate(&mut self, bridi: &'tree generated::BridiSyntax) {
        let predicate_id = BridiNodeId(self.raw_for_node(bridi));
        let outer_description = std::mem::take(&mut self.scope.in_description);
        let previous_predicate = self.scope.current_bridi.replace(predicate_id);
        let was_top_predicate = self.scope.predicate_stack.is_empty();
        let is_in_abstraction = !self.scope.abstraction_stack.is_empty();
        self.scope.predicate_stack.push(predicate_id.0);
        if !is_in_abstraction {
            self.scope.discourse_predicate_stack.push(predicate_id.0);
        }
        for term in generated_bridi_leading_terms(bridi) {
            self.walk_node(term);
        }
        self.visit_sentence_bridi_tail(generated_bridi_tail(bridi));
        self.soi_through(bridi);
        if !is_in_abstraction {
            self.scope.discourse_predicate_stack.pop();
        }
        self.scope.predicate_stack.pop();
        self.scope.current_bridi = previous_predicate;
        self.scope.in_description = outer_description;
        if was_top_predicate {
            self.note_predicate_mention(predicate_id.0);
        }
        if let generated::BridiSyntax::ExpTrailedBridi(sentence) = bridi {
            for trailer in &sentence.trailers {
                self.walk_node(trailer);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_sentence_bridi_tail(&mut self, tail: &'tree generated::SentenceBridiTailSyntax) {
        match tail {
            generated::SentenceBridiTailSyntax::ExpIntervalConnectedBridiTail(tail) => {
                self.visit_bridi_tail(&tail.first);
                for joint in interval_bridi_tail_joints(tail) {
                    if let Some(tense_modal) = joint.tense_modal {
                        self.walk_node(tense_modal);
                    }
                    self.visit_bridi_tail(joint.bridi_tail);
                }
            }
            generated::SentenceBridiTailSyntax::BridiTailWithPossibleTailTerms(tail) => {
                self.visit_bridi_tail_with_possible_tail_terms(tail);
            }
            generated::SentenceBridiTailSyntax::BridiTailWithoutTailTerms(tail) => {
                self.visit_bridi_tail_without_tail_terms(tail);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bridi_tail(&mut self, tail: &'tree generated::BridiTailSyntax) {
        match tail {
            generated::BridiTailSyntax::BridiTailWithPossibleTailTerms(tail) => {
                self.visit_bridi_tail_with_possible_tail_terms(tail);
            }
            generated::BridiTailSyntax::BridiTailWithoutTailTerms(tail) => {
                self.visit_bridi_tail_without_tail_terms(tail);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bridi_tail_with_possible_tail_terms(
        &mut self,
        tail: &'tree generated::BridiTailWithPossibleTailTermsSyntax,
    ) {
        self.visit_afterthought_bridi_tail(&tail.first);
        if let Some(continuation) = tail.ke_continuation.as_deref() {
            self.visit_gihek_bridi_tail_ke_continuation(continuation);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bridi_tail_without_tail_terms(
        &mut self,
        tail: &'tree generated::BridiTailWithoutTailTermsSyntax,
    ) {
        self.visit_afterthought_bridi_tail_without_tail_terms(&tail.first);
        if let Some(continuation) = tail.ke_continuation.as_deref() {
            self.visit_gihek_bridi_tail_ke_continuation(continuation);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_gihek_bridi_tail_ke_continuation(
        &mut self,
        continuation: &'tree generated::GihekBridiTailKeContinuationSyntax,
    ) {
        if let Some(tense_modal) = continuation.tense_modal.as_deref() {
            self.walk_node(tense_modal);
        }
        self.visit_bridi_tail(&continuation.bridi_tail);
        for term in &continuation.tail_terms {
            self.walk_node(term);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_afterthought_bridi_tail(
        &mut self,
        tail: &'tree generated::AfterthoughtBridiTailSyntax,
    ) {
        self.visit_bo_grouped_bridi_tail(&tail.0.first);
        for continuation in &tail.0.links {
            self.visit_bo_grouped_bridi_tail(&continuation.bridi_tail);
            for term in &continuation.tail_terms {
                self.walk_node(term);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_afterthought_bridi_tail_without_tail_terms(
        &mut self,
        tail: &'tree generated::AfterthoughtBridiTailWithoutTailTermsSyntax,
    ) {
        self.visit_bo_grouped_bridi_tail_without_tail_terms(&tail.0.first);
        for continuation in &tail.0.links {
            self.visit_bo_grouped_bridi_tail_without_tail_terms(&continuation.bridi_tail);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bo_grouped_bridi_tail(&mut self, tail: &'tree generated::BoGroupedBridiTailSyntax) {
        self.visit_simple_bridi_tail(&tail.first);
        if let Some(continuation) = tail.bo_continuation.as_deref() {
            let continuation = GeneratedBridiTailBoJointRef::from_joint(continuation);
            if let Some(tense_modal) = continuation.tense_modal {
                self.walk_node(tense_modal);
            }
            self.visit_bo_grouped_bridi_tail(continuation.bridi_tail);
            for term in continuation.tail_terms {
                self.walk_node(term);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bo_grouped_bridi_tail_without_tail_terms(
        &mut self,
        tail: &'tree generated::BoGroupedBridiTailWithoutTailTermsSyntax,
    ) {
        self.visit_simple_bridi_tail_without_tail_terms(&tail.first);
        if let Some(continuation) = tail.bo_continuation.as_deref() {
            let continuation =
                GeneratedBridiTailBoJointWithoutTailTermsRef::from_joint(continuation);
            if let Some(tense_modal) = continuation.tense_modal {
                self.walk_node(tense_modal);
            }
            self.visit_bo_grouped_bridi_tail_without_tail_terms(continuation.bridi_tail);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_simple_bridi_tail(&mut self, tail: &'tree generated::SimpleBridiTailSyntax) {
        match tail {
            generated::SimpleBridiTailSyntax::SelbriSimpleBridiTail(_)
            | generated::SimpleBridiTailSyntax::ExpPrefixedSimpleBridiTail(_) => {
                let Some(selbri_tail) = GeneratedSelbriBridiTailRef::from_simple(tail) else {
                    return;
                };
                for term in selbri_tail.prefix_terms() {
                    self.walk_node(term);
                }
                self.visit_relation(&selbri_tail.tail.selbri);
                for term in &selbri_tail.tail.terms {
                    self.walk_node(term);
                }
            }
            generated::SimpleBridiTailSyntax::ForethoughtSimpleBridiTail(tail) => {
                self.visit_forethought_bridi_connection(&tail.0);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_simple_bridi_tail_without_tail_terms(
        &mut self,
        tail: &'tree generated::SimpleBridiTailWithoutTailTermsSyntax,
    ) {
        match tail {
            generated::SimpleBridiTailWithoutTailTermsSyntax::SelbriSimpleBridiTailWithoutTailTerms(_)
            | generated::SimpleBridiTailWithoutTailTermsSyntax::ExpPrefixedSimpleBridiTailWithoutTailTerms(_) => {
                let Some(selbri_tail) =
                    GeneratedSelbriBridiTailWithoutTailTermsRef::from_simple(tail)
                else {
                    return;
                };
                for term in selbri_tail.prefix_terms() {
                    self.walk_node(term);
                }
                self.visit_relation(&selbri_tail.tail.selbri);
            }
            generated::SimpleBridiTailWithoutTailTermsSyntax::ForethoughtSimpleBridiTailWithoutTailTerms(tail) => {
                self.visit_forethought_bridi_connection_without_tail_terms(&tail.0);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_forethought_bridi_connection(
        &mut self,
        connection: &'tree generated::ForethoughtBridiConnectionSyntax,
    ) {
        match connection {
            generated::ForethoughtBridiConnectionSyntax::DirectForethoughtBridiConnection(
                connection,
            ) => {
                self.visit_subbridi(&connection.first);
                self.visit_subbridi(&connection.first_branch.branch);
                for term in &connection.tail_terms {
                    self.walk_node(term);
                }
            }
            generated::ForethoughtBridiConnectionSyntax::GroupedForethoughtBridiConnection(
                connection,
            ) => {
                for tense_modal in &connection.tense_modals {
                    self.walk_node(tense_modal);
                }
                self.visit_forethought_bridi_connection(&connection.inner);
            }
            generated::ForethoughtBridiConnectionSyntax::NegatedForethoughtBridiConnection(
                connection,
            ) => {
                self.visit_forethought_bridi_connection(&connection.inner);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_forethought_bridi_connection_without_tail_terms(
        &mut self,
        connection: &'tree generated::ForethoughtBridiConnectionWithoutTailTermsSyntax,
    ) {
        match connection {
            generated::ForethoughtBridiConnectionWithoutTailTermsSyntax::DirectForethoughtBridiConnectionWithoutTailTerms(
                connection,
            ) => {
                self.visit_subbridi(&connection.first);
                self.visit_subbridi(&connection.first_branch.branch);
            }
            generated::ForethoughtBridiConnectionWithoutTailTermsSyntax::GroupedForethoughtBridiConnectionWithoutTailTerms(
                connection,
            ) => {
                for tense_modal in &connection.tense_modals {
                    self.walk_node(tense_modal);
                }
                self.visit_forethought_bridi_connection_without_tail_terms(&connection.inner);
            }
            generated::ForethoughtBridiConnectionWithoutTailTermsSyntax::NegatedForethoughtBridiConnectionWithoutTailTerms(
                connection,
            ) => {
                self.visit_forethought_bridi_connection_without_tail_terms(&connection.inner);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bind_prenex_relation_variables(&mut self, terms: &'tree [Arc<generated::TermSyntax>]) {
        let mut collector = GeneratedPrenexRelationVariableBindingCollector::new(self.index);
        for term in terms {
            term.visit_in_order(&mut collector);
        }
        for (cmavo, target) in collector.into_bindings() {
            self.scope.selbri_variable_bindings.insert(cmavo, target);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bind_prenex_cei_predicate_targets_for_statement(
        &mut self,
        terms: &'tree [Arc<generated::TermSyntax>],
        statement: &'tree generated::StatementSyntax,
    ) {
        if let Some(bridi) = self.statement_main_predicate_id(statement) {
            self.bind_prenex_cei_predicate_targets(terms, bridi);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bind_prenex_cei_predicate_targets_for_subbridi(
        &mut self,
        terms: &'tree [Arc<generated::TermSyntax>],
        subbridi: &'tree generated::SubbridiSyntax,
    ) {
        if let Some(bridi) = self.subbridi_main_predicate_id(subbridi) {
            self.bind_prenex_cei_predicate_targets(terms, bridi);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bind_prenex_cei_predicate_targets(
        &mut self,
        terms: &'tree [Arc<generated::TermSyntax>],
        bridi: BridiNodeId,
    ) {
        for source in self.prenex_cei_assignment_sources(terms) {
            self.scope.cei_bindings.insert(source.label, bridi.0);
            self.add_edge(
                ReferenceKind::ProBridiAssignment,
                source.node,
                target_resolved_node(bridi.0),
                ReferenceRule::PrenexCeiAssignment,
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn statement_main_predicate_id(
        &self,
        statement: &'tree generated::StatementSyntax,
    ) -> Option<BridiNodeId> {
        match statement {
            generated::StatementSyntax::StatementBase(statement) => {
                self.statement_base_main_predicate_id(statement)
            }
            _ => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn statement_base_main_predicate_id(
        &self,
        statement: &'tree generated::StatementBaseSyntax,
    ) -> Option<BridiNodeId> {
        match statement {
            generated::StatementBaseSyntax::BridiStatement(statement) => {
                Some(BridiNodeId(self.raw_for_node(&statement.0)))
            }
            generated::StatementBaseSyntax::PrenexStatement(statement) => {
                self.statement_main_predicate_id(&statement.inner_statement)
            }
            generated::StatementBaseSyntax::TextGroupStatement(_) => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn subbridi_main_predicate_id(
        &self,
        subbridi: &'tree generated::SubbridiSyntax,
    ) -> Option<BridiNodeId> {
        match subbridi {
            generated::SubbridiSyntax::BridiSubbridi(subbridi) => {
                Some(BridiNodeId(self.raw_for_node(&subbridi.0)))
            }
            generated::SubbridiSyntax::PrenexSubbridi(subbridi) => {
                self.subbridi_main_predicate_id(&subbridi.inner_subbridi)
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn prenex_cei_assignment_sources(
        &self,
        terms: &'tree [Arc<generated::TermSyntax>],
    ) -> Vec<CeiAssignmentSource> {
        let mut collector = GeneratedPrenexCeiAssignmentSourceCollector::new(self.index);
        for term in terms {
            term.visit_in_order(&mut collector);
        }
        collector.into_sources()
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_free_modifier(&mut self, node: &'tree generated::FreeModifierSyntax) {
        match node {
            generated::FreeModifierSyntax::SeiFreeModifier(free_modifier) => {
                for term in &free_modifier.terms {
                    self.walk_node(term);
                }
                self.visit_relation(&free_modifier.selbri);
            }
            generated::FreeModifierSyntax::ParentheticalText(free_modifier) => {
                self.walk_node(&free_modifier.text);
            }
            generated::FreeModifierSyntax::XiFreeModifier(free_modifier) => {
                match free_modifier.as_ref() {
                    generated::XiFreeModifierSyntax::XiParenthesizedFreeModifier(free_modifier) => {
                        self.walk_node(&free_modifier.expression.inner_expression);
                    }
                    generated::XiFreeModifierSyntax::ExpMex2XiFreeModifier(free_modifier) => {
                        self.walk_node(free_modifier.expression.as_ref());
                    }
                    generated::XiFreeModifierSyntax::XiNumberFreeModifier(_)
                    | generated::XiFreeModifierSyntax::XiLerfuStringFreeModifier(_) => {}
                }
            }
            generated::FreeModifierSyntax::SoiFreeModifier(free_modifier) => {
                self.visit_argument(&free_modifier.leading_sumti);
                if let Some(sumti) = free_modifier.trailing_sumti.as_deref() {
                    self.visit_argument(sumti);
                }
            }
            generated::FreeModifierSyntax::VocativeFreeModifier(free_modifier) => {
                if let Some(sumti) = free_modifier.sumti.as_deref() {
                    self.walk_node(sumti);
                }
            }
            generated::FreeModifierSyntax::ExpMex2MaiFreeModifier(free_modifier) => {
                self.walk_node(free_modifier.expression.as_ref());
            }
            generated::FreeModifierSyntax::TextReplacementFreeModifier(_)
            | generated::FreeModifierSyntax::MaiFreeModifier(_) => {}
        }
    }

    #[requires(true)]
    #[ensures(self.scope.reflexive_scope == ReflexiveScope::Parenthetical)]
    fn enter_remark(&mut self) -> DiscourseScope {
        let outer = self.scope.clone();
        self.scope.pending_next_utterance_sources.clear();
        self.scope.reflexive_scope = ReflexiveScope::Parenthetical;
        outer
    }

    #[requires(true)]
    #[ensures(true)]
    fn leave_remark(&mut self, outer: DiscourseScope) {
        self.flush_unresolved_pending_next_utterance_sources();
        self.scope = outer;
    }

    #[requires(true)]
    #[ensures(true)]
    fn soi_through<N: GeneratedSyntaxTreeNode>(&mut self, node: &'tree N) {
        if !self.soi.is_empty() {
            let id = self.raw_for_node(node);
            self.soi_before(self.index.nodes[id.0].metadata.leaf_end);
        }
    }

    // Merge the index's SOI occurrences into the discourse walk (CLL
    // 7.60–63). Consume each occurrence before entering its sumti, which
    // may themselves carry a modifier.
    #[requires(true)]
    #[ensures(true)]
    fn soi_before(&mut self, end: usize) {
        while let Some((&id, rest)) = self.soi.split_first() {
            let entry = &self.index.nodes[id.0];
            if entry.metadata.leaf_start >= end || self.stopped {
                return;
            }
            self.soi = rest;
            let GeneratedSyntaxNodeRef::FreeModifierSyntaxSoiFreeModifier(modifier) = entry.node
            else {
                unreachable!()
            };
            // A skipped host can itself contain a remark. Its SOI must
            // not acquire the enclosing sentence's places or leave mentions.
            let mut parent = entry.metadata.parent;
            let mut outside = None;
            while let Some(id) = parent {
                let ancestor = &self.index.nodes[id.0];
                match ancestor.node {
                    GeneratedSyntaxNodeRef::TextQuoteSyntax(_) => break,
                    GeneratedSyntaxNodeRef::FreeModifierSyntaxParentheticalText(_)
                    | GeneratedSyntaxNodeRef::FreeModifierSyntaxSeiFreeModifier(_) => {
                        if self.scope.reflexive_scope != ReflexiveScope::Parenthetical {
                            outside = Some(self.enter_remark());
                        }
                        break;
                    }
                    _ => parent = ancestor.metadata.parent,
                }
            }
            self.visit_free_modifier(modifier);
            if let Some(outer) = outside {
                self.leave_remark(outer);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_argument(&mut self, sumti: &'tree generated::SumtiSyntax) {
        let id = self.raw_for_node(sumti);
        let argument_id = SumtiNodeId(id);
        if !self.soi.is_empty() {
            self.soi_before(self.index.nodes[id.0].metadata.leaf_start);
        }
        let handled_mention = self.visit_sumti_grouped(argument_id, &sumti.base_sumti);
        if let Some(attachment) = &sumti.vuho_attachment {
            self.visit_vuho_attachment(argument_id, attachment);
        }
        if !handled_mention {
            self.note_self_sumti_mention_with_availability(
                argument_id,
                !generated_argument_wraps_ri(sumti),
            );
        }
        self.note_letter_sumti_antecedent(argument_id, sumti);
        self.soi_through(sumti);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_sumti_grouped(
        &mut self,
        argument_id: SumtiNodeId,
        sumti: &'tree generated::SumtiGroupedSyntax,
    ) -> bool {
        let handled = self.visit_sumti_afterthought(argument_id, &sumti.leading_sumti);
        if let Some(tail) = sumti.grouped_tail.as_ref() {
            if let Some(tense_modal) = tail.tense_modal.as_deref() {
                self.walk_node(tense_modal);
            }
            self.visit_argument(&tail.inner_sumti);
            return false;
        }
        handled
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_sumti_afterthought(
        &mut self,
        argument_id: SumtiNodeId,
        sumti: &'tree generated::SumtiAfterthoughtSyntax,
    ) -> bool {
        let handled = self.visit_sumti_bound(argument_id, &sumti.leading_sumti);
        if sumti.continuations.is_empty() {
            return handled;
        }
        for continuation in &sumti.continuations {
            self.visit_sumti_bound(argument_id, &continuation.sumti);
        }
        false
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_sumti_bound(
        &mut self,
        argument_id: SumtiNodeId,
        sumti: &'tree generated::SumtiBoundSyntax,
    ) -> bool {
        let handled = self.visit_sumti_forethought(argument_id, &sumti.leading_sumti);
        if let Some(tail) = sumti.bound_tail.as_ref() {
            let tail = GeneratedBoundSumtiTailRef::from_tail(tail);
            if let Some(tense_modal) = tail.tense_modal {
                self.walk_node(tense_modal);
            }
            self.visit_sumti_bound(argument_id, tail.trailing_sumti);
            return false;
        }
        handled
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_sumti_forethought(
        &mut self,
        argument_id: SumtiNodeId,
        sumti: &'tree generated::SumtiForethoughtSyntax,
    ) -> bool {
        match sumti {
            generated::SumtiForethoughtSyntax::ForethoughtSumti(sumti) => {
                self.visit_argument(&sumti.leading_sumti);
                self.visit_sumti_forethought(argument_id, &sumti.first_branch.sumti);
                false
            }
            generated::SumtiForethoughtSyntax::SimpleSumti(sumti) => {
                self.visit_simple_sumti(argument_id, sumti)
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_simple_sumti(
        &mut self,
        argument_id: SumtiNodeId,
        sumti: &'tree generated::SimpleSumtiSyntax,
    ) -> bool {
        let handled = self.visit_sumti_atom(argument_id, &sumti.base_sumti);
        if let Some(clauses) = &sumti.relative_clauses {
            self.record_wrapped_sumti_atom_koha_reference(argument_id, &sumti.base_sumti);
            self.visit_relative_clause_list(argument_id, argument_id, clauses);
            return false;
        }
        handled
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_sumti_atom(
        &mut self,
        argument_id: SumtiNodeId,
        sumti: &'tree generated::SumtiAtomSyntax,
    ) -> bool {
        match sumti {
            generated::SumtiAtomSyntax::SumtiBase(sumti) => {
                self.visit_sumti_base(argument_id, sumti)
            }
            generated::SumtiAtomSyntax::QuantifiedSumti(sumti) => {
                self.walk_node(&sumti.quantifier);
                let inner_id = SumtiNodeId(self.raw_for_node(sumti.inner_sumti.as_ref()));
                self.visit_sumti_base(inner_id, &sumti.inner_sumti);
                false
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_sumti_base(
        &mut self,
        argument_id: SumtiNodeId,
        sumti: &'tree generated::SumtiBaseSyntax,
    ) -> bool {
        match sumti {
            generated::SumtiBaseSyntax::ProSumti(koha) => {
                let cmavo = koha.0.value.cmavo();
                let resolved_target = self.resolve_koha(
                    argument_id,
                    cmavo,
                    generated_koha_subscript_index(&koha.0.free_modifiers),
                );
                for free_modifier in &koha.0.free_modifiers {
                    self.walk_node(free_modifier);
                }
                if let Some(target) = resolved_target {
                    self.note_sumti_mention_with_availability(
                        argument_id,
                        target,
                        cmavo.is_some_and(koha_mention_available_to_ri),
                    );
                } else if cmavo.is_some_and(koha_records_self_mention) {
                    self.note_self_sumti_mention_with_availability(
                        argument_id,
                        cmavo.is_some_and(koha_mention_available_to_ri),
                    );
                }
                true
            }
            generated::SumtiBaseSyntax::LerfuStringSumti(sumti) => {
                if let Some(initials) = generated_letter_string_initial_key(&sumti.words) {
                    if let Some(target) = self.resolve_letter_target(&initials) {
                        self.add_edge(
                            ReferenceKind::Letter,
                            argument_id.0,
                            target_resolved_node(target.0),
                            ReferenceRule::LetteralProSumtiLatestInitial,
                        );
                        self.note_sumti_mention_with_availability(argument_id, target, false);
                    } else {
                        self.note_self_sumti_mention_with_availability(argument_id, false);
                    }
                } else {
                    self.note_self_sumti_mention_with_availability(argument_id, false);
                }
                for free_modifier in &sumti.free_modifiers {
                    self.walk_node(free_modifier);
                }
                true
            }
            generated::SumtiBaseSyntax::NumberSumti(sumti) => {
                self.walk_node(&sumti.expression);
                false
            }
            generated::SumtiBaseSyntax::QuotedSumti(sumti) => {
                self.visit_quote(&sumti.0);
                false
            }
            generated::SumtiBaseSyntax::BridiDescriptionSumti(sumti) => {
                self.visit_subbridi(&sumti.subbridi);
                false
            }
            generated::SumtiBaseSyntax::LaheSumti(sumti) => {
                if let Some(clauses) = &sumti.relative_clauses {
                    self.visit_relative_clause_list(argument_id, argument_id, clauses);
                }
                self.visit_argument(&sumti.inner_sumti);
                false
            }
            generated::SumtiBaseSyntax::ScalarNegatedSumti(sumti) => {
                self.visit_argument(&sumti.inner_sumti);
                false
            }
            generated::SumtiBaseSyntax::ScalarNegatedSumtiWithBo(sumti) => {
                if let Some(clauses) = &sumti.relative_clauses {
                    self.visit_relative_clause_list(argument_id, argument_id, clauses);
                }
                self.visit_argument(&sumti.inner_sumti);
                false
            }
            generated::SumtiBaseSyntax::LaheTermWrapper(sumti) => {
                self.walk_node(&sumti.inner_term);
                false
            }
            generated::SumtiBaseSyntax::ScalarNegatedTermWrapper(sumti) => {
                self.walk_node(&sumti.inner_term);
                false
            }
            generated::SumtiBaseSyntax::ScalarNegatedTermWrapperWithBo(sumti) => {
                self.walk_node(&sumti.inner_term);
                false
            }
            generated::SumtiBaseSyntax::DescriptorWithOuterQuantifierSumti(sumti) => {
                self.walk_node(&sumti.outer_quantifier);
                self.visit_description_tail(
                    argument_id,
                    SumtiNodeId(self.raw_for_node(sumti.as_ref())),
                    &sumti.tail,
                );
                false
            }
            generated::SumtiBaseSyntax::DescriptorWithGadriSumti(sumti) => {
                self.visit_description_tail(
                    argument_id,
                    SumtiNodeId(self.raw_for_node(sumti.as_ref())),
                    &sumti.tail,
                );
                false
            }
            // camxes-exp's full-sumti leading element: the leading sumti is an argument in its
            // own right, and the body is the shared one.
            generated::SumtiBaseSyntax::ExpDescriptorWithLeadingSumtiSumti(sumti) => {
                self.visit_argument(&sumti.tail.leading_sumti);
                self.visit_description_tail_body(
                    argument_id,
                    SumtiNodeId(self.raw_for_node(sumti.as_ref())),
                    sumti.tail.tail.as_ref(),
                );
                false
            }
            generated::SumtiBaseSyntax::DescriptorWithoutGadriSumti(sumti) => {
                self.walk_node(&sumti.quantifier);
                self.visit_description_relation(
                    SumtiNodeId(self.raw_for_node(sumti.as_ref())),
                    &sumti.selbri,
                );
                if let Some(clauses) = &sumti.relative_clauses {
                    self.visit_relative_clause_list(argument_id, argument_id, clauses);
                }
                false
            }
            generated::SumtiBaseSyntax::NameSumti(name) => {
                if let Some(clauses) = &name.relative_clauses {
                    self.visit_relative_clause_list(argument_id, argument_id, clauses);
                }
                false
            }
        }
    }

    /// Visit a VUhO attachment on the argument `argument_id`, which is the sumti
    /// itself or, for a transparent grouped sumti, the enclosing argument.
    #[requires(true)]
    #[ensures(true)]
    fn visit_vuho_attachment(
        &mut self,
        argument_id: SumtiNodeId,
        attachment: &'tree generated::VuhoSumtiAttachmentTailSyntax,
    ) {
        match attachment {
            generated::VuhoSumtiAttachmentTailSyntax::VuhoRelativeSumtiAttachmentTail(
                attachment,
            ) => self.visit_relative_clause_list(
                argument_id,
                argument_id,
                &attachment.relative_clauses,
            ),
            generated::VuhoSumtiAttachmentTailSyntax::ExperimentalVuhoScopedSumtiAttachmentTail(
                attachment,
            ) => {
                self.visit_relative_clause_list(
                    argument_id,
                    argument_id,
                    &attachment.relative_clauses,
                );
                // A connected scoped child is a distinct argument node. Unlike the
                // argument the attachment hangs on, it owns its identity and must
                // receive the full argument traversal (including attachments and
                // letter antecedents).
                self.visit_argument(&attachment.sumti_connection.sumti);
            }
            generated::VuhoSumtiAttachmentTailSyntax::ExperimentalBareVuhoSumtiAttachmentTail(
                _,
            ) => {}
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_description_tail(
        &mut self,
        argument_id: SumtiNodeId,
        description: SumtiNodeId,
        tail: &'tree generated::DescriptionTailSyntax,
    ) {
        let mut current_relative_head = None;
        if let Some(tail_sumti) = &tail.leading_tail_elements.tail_sumti {
            self.visit_sumti_base(argument_id, &tail_sumti.0);
            current_relative_head = Some(argument_id);
        }
        if let Some(clauses) = &tail.leading_tail_elements.relative_clauses {
            if let Some(head) = current_relative_head {
                self.visit_relative_clause_list(head, head, clauses);
            } else {
                self.visit_relative_clause_list_without_head(clauses);
            }
        }
        self.visit_description_tail_body(argument_id, description, tail.tail.as_ref());
    }

    /// The shared body of a description tail, whichever leading-element route reached it.
    #[requires(true)]
    #[ensures(true)]
    fn visit_description_tail_body(
        &mut self,
        argument_id: SumtiNodeId,
        description: SumtiNodeId,
        body: &'tree generated::DescriptionTailBodySyntax,
    ) {
        match body {
            generated::DescriptionTailBodySyntax::RelationDescriptionTail(tail) => {
                self.visit_description_relation(description, &tail.selbri);
                if let Some(clauses) = &tail.relative_clauses {
                    self.visit_relative_clause_list(argument_id, argument_id, clauses);
                }
            }
            generated::DescriptionTailBodySyntax::QuantifierRelationDescriptionTail(tail) => {
                self.walk_node(&tail.quantifier);
                self.visit_description_relation(description, &tail.selbri);
                if let Some(clauses) = &tail.relative_clauses {
                    self.visit_relative_clause_list(argument_id, argument_id, clauses);
                }
            }
            generated::DescriptionTailBodySyntax::QuantifierSumtiDescriptionTail(tail) => {
                self.walk_node(&tail.quantifier);
                self.visit_argument(&tail.sumti);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_quote(&mut self, quote: &'tree generated::QuoteSyntax) {
        if let generated::QuoteSyntax::TextQuote(quote) = quote {
            self.visit_text_with_quote_anaphora_context(&quote.text);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_text_with_quote_anaphora_context(&mut self, text: &'tree GeneratedTextSyntax) {
        // Sibling quotes share a conversation (CLL 7.48). Each level
        // has its own conversation, separate from the enclosing speaker.
        let mut outer = std::mem::take(&mut self.scope);
        if let Some(dialogue) = outer.dialogue.take() {
            self.scope = *dialogue;
        }
        self.walk_node(text);
        self.flush_unresolved_pending_next_utterance_sources();
        outer.dialogue = Some(Box::new(std::mem::take(&mut self.scope)));
        self.scope = outer;
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_relative_clause_list_without_head(
        &mut self,
        clauses: &'tree generated::RelativeClauseListSyntax,
    ) {
        self.visit_relative_clause_without_head(&clauses.first);
        for tail in &clauses.additional {
            match tail.as_ref() {
                generated::RelativeClauseTailSyntax::JoinedRelativeClauseTail(tail) => {
                    self.visit_relative_clause_without_head(&tail.inner);
                }
                generated::RelativeClauseTailSyntax::RelativeClauseExpContinuation(tail) => {
                    self.visit_relative_clause_without_head(&tail.0.inner);
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_relative_clause_list(
        &mut self,
        assignment_head_id: SumtiNodeId,
        reference_head_id: SumtiNodeId,
        clauses: &'tree generated::RelativeClauseListSyntax,
    ) {
        self.visit_relative_clause(assignment_head_id, reference_head_id, &clauses.first);
        for tail in &clauses.additional {
            match tail.as_ref() {
                generated::RelativeClauseTailSyntax::JoinedRelativeClauseTail(tail) => {
                    self.visit_relative_clause(assignment_head_id, reference_head_id, &tail.inner);
                }
                generated::RelativeClauseTailSyntax::RelativeClauseExpContinuation(tail) => {
                    self.visit_relative_clause(
                        assignment_head_id,
                        reference_head_id,
                        &tail.0.inner,
                    );
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_relative_clause_without_head(
        &mut self,
        clause: &'tree generated::RelativeClauseAtomSyntax,
    ) {
        match clause {
            generated::RelativeClauseAtomSyntax::SumtiAssociationRelativeClause(clause) => {
                self.visit_relative_sumti(&clause.sumti);
            }
            generated::RelativeClauseAtomSyntax::BridiRelativeClause(clause) => match clause
                .as_ref()
            {
                generated::BridiRelativeClauseSyntax::RestrictiveBridiRelativeClause(clause) => {
                    self.visit_subbridi(&clause.subbridi);
                }
                generated::BridiRelativeClauseSyntax::IncidentalBridiRelativeClause(clause) => {
                    self.visit_subbridi(&clause.subbridi);
                }
            },
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_relative_clause(
        &mut self,
        assignment_head_id: SumtiNodeId,
        reference_head_id: SumtiNodeId,
        clause: &'tree generated::RelativeClauseAtomSyntax,
    ) {
        match clause {
            generated::RelativeClauseAtomSyntax::SumtiAssociationRelativeClause(clause) => {
                self.visit_sumti_association_relative_clause(assignment_head_id, clause);
            }
            generated::RelativeClauseAtomSyntax::BridiRelativeClause(clause) => match clause
                .as_ref()
            {
                generated::BridiRelativeClauseSyntax::RestrictiveBridiRelativeClause(clause) => {
                    self.scope.relative_heads.push(reference_head_id);
                    self.visit_subbridi(&clause.subbridi);
                    self.scope.relative_heads.pop();
                }
                generated::BridiRelativeClauseSyntax::IncidentalBridiRelativeClause(clause) => {
                    self.scope.relative_heads.push(reference_head_id);
                    self.visit_subbridi(&clause.subbridi);
                    self.scope.relative_heads.pop();
                }
            },
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_sumti_association_relative_clause(
        &mut self,
        base_id: SumtiNodeId,
        clause: &'tree generated::SumtiAssociationRelativeClauseSyntax,
    ) {
        self.visit_relative_sumti(&clause.sumti);
        let Some(goi_argument_id) = self.relative_sumti_id(&clause.sumti) else {
            return;
        };
        let Some(marker) = clause.association_marker.value.cmavo() else {
            return;
        };
        if marker != Cmavo::Goi {
            self.add_relative_phrase_place_edges(base_id, clause, goi_argument_id);
            return;
        }
        let source = goi_argument_id.0;
        self.add_edge(
            ReferenceKind::SumtiAssociation,
            source,
            target_resolved_node(base_id.0),
            ReferenceRule::GoiEquatesHead,
        );
        if let Some(cmavo) = generated_koha_assignable_cmavo_from_relative_sumti(&clause.sumti) {
            self.scope.koha_bindings.insert(cmavo, base_id);
        } else if let Some(cmavo) = generated_argument_koha_cmavo_from_index(self.index, base_id) {
            self.scope.koha_bindings.insert(cmavo, goi_argument_id);
            self.add_edge(
                ReferenceKind::SumtiAssociation,
                base_id.0,
                target_resolved_node(goi_argument_id.0),
                ReferenceRule::GoiAssignsHeadProSumti,
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_relative_phrase_place_edges(
        &mut self,
        base_id: SumtiNodeId,
        clause: &'tree generated::SumtiAssociationRelativeClauseSyntax,
        goi_argument_id: SumtiNodeId,
    ) {
        let Some(marker) = clause.association_marker.value.cmavo() else {
            return;
        };
        if !cmavo_is_relative_phrase_marker(marker) {
            return;
        }
        let source = self.raw_for_node(clause);
        self.add_edge(
            ReferenceKind::RelativePhraseHead,
            source,
            target_resolved_node(base_id.0),
            ReferenceRule::GoiX1RelativeHead,
        );
        self.add_edge(
            ReferenceKind::RelativePhraseArgument,
            source,
            target_resolved_node(goi_argument_id.0),
            ReferenceRule::GoiX2AttachedSumti,
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_relative_sumti(&mut self, sumti: &'tree generated::NormalTermSyntax) {
        match GeneratedAssociationPayloadRef::from_payload(sumti) {
            Some(GeneratedAssociationPayloadRef::Plain(sumti)) => {
                self.visit_argument(&sumti.0);
            }
            Some(GeneratedAssociationPayloadRef::Tagged(term)) => {
                self.walk_node(term.tense_modal);
                self.walk_node(term.sumti);
            }
            Some(GeneratedAssociationPayloadRef::PlaceTagged(term)) => {
                self.walk_node(&term.sumti);
            }
            Some(GeneratedAssociationPayloadRef::NaKu) => {}
            // A payload with no association reading still contributes ordinary references from
            // whatever it is; the shared term walk is exactly what every other term position uses.
            None => self.walk_node(sumti),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn relative_sumti_id(&self, sumti: &'tree generated::NormalTermSyntax) -> Option<SumtiNodeId> {
        match GeneratedAssociationPayloadRef::from_payload(sumti)? {
            GeneratedAssociationPayloadRef::Plain(sumti) => {
                Some(SumtiNodeId(self.raw_for_node(sumti.0.as_ref())))
            }
            payload @ (GeneratedAssociationPayloadRef::Tagged(_)
            | GeneratedAssociationPayloadRef::PlaceTagged(_)) => {
                match payload.tagged_sumti()?.as_ref() {
                    generated::TaggedOrElidedSumtiSyntax::Sumti(sumti) => {
                        Some(SumtiNodeId(self.raw_for_node(sumti)))
                    }
                    generated::TaggedOrElidedSumtiSyntax::TaggedElidedSumti(_) => None,
                }
            }
            GeneratedAssociationPayloadRef::NaKu => None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_description_relation(
        &mut self,
        argument: SumtiNodeId,
        relation: &'tree generated::SelbriSyntax,
    ) {
        let outer = std::mem::replace(&mut self.scope.in_description, true);
        let node = self.visit_relation(relation);
        self.scope.in_description = outer;
        self.pending
            .push(PendingReference::Selection { argument, node });
    }

    #[requires(true)]
    #[ensures(true)]
    fn select_place(&mut self, node: RawSyntaxNodeId) -> Option<ReferenceTarget> {
        let [frame] = self.placement.places.frames_for_node(node) else {
            return None;
        };
        let Ok(ends) = mapped_places(
            &self.placement.places.frames,
            &self.placement.link_masks,
            FramePlace {
                frame: *frame,
                slot: numbered_slot(NonZeroU8::MIN),
            },
        ) else {
            return None;
        };
        let mut sites = PlaceSites::default();
        for place in ends {
            // A local link already supplies the selected place. The
            // description cannot point past it to the saved argument.
            if self
                .placement
                .places
                .assignments_for_frame_slot(place.frame, place.slot)
                .iter()
                .any(|id| self.placement.reserved_links.contains(id))
            {
                return None;
            }
            let &frame = self.placement.bindings.get(&place.frame)?;
            self.collect_sites(FramePlace { frame, ..place }, &mut sites);
        }
        sites.target()
    }

    // Replacements are local to each tail (CLL 7.26, 7.41 and int19h/cll#658).
    #[requires(place.frame.0 < self.placement.places.frames.len())]
    #[ensures(true)]
    fn collect_sites(&mut self, place: FramePlace, sites: &mut PlaceSites) {
        self.visit_routes(place, false, None, |pass, _, ids| {
            sites.empty |= ids.is_empty();
            for id in ids {
                let assignment = &pass.placement.places.assignments[id.0];
                if assignment.term.is_none() && !pass.placement.reserved_links.contains(id) {
                    continue;
                }
                let site = assignment.sumti;
                sites.empty |= pass.placement.paths.conditional.contains(id);
                if matches!(
                    pass.index.node(site.0),
                    Some(GeneratedSyntaxNodeRef::TaggedElidedSumtiSyntax(_))
                ) {
                    sites.empty = true;
                } else if indexed_koha(pass.index, site) == Some(Cmavo::Ziho) {
                    sites.deleted = true;
                } else {
                    sites.nodes.insert(site.0);
                }
            }
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_relation(&mut self, selbri: &'tree generated::SelbriSyntax) -> RawSyntaxNodeId {
        match selbri {
            generated::SelbriSyntax::TaggedSelbri(selbri) => {
                self.walk_node(&selbri.tense_modal);
                self.visit_untagged_relation(&selbri.inner_selbri)
            }
            generated::SelbriSyntax::UntaggedSelbri(selbri) => self.visit_untagged_relation(selbri),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_untagged_relation(
        &mut self,
        selbri: &'tree generated::UntaggedSelbriSyntax,
    ) -> RawSyntaxNodeId {
        match selbri {
            generated::UntaggedSelbriSyntax::NegatedSelbri(selbri) => {
                self.visit_relation(&selbri.inner_selbri)
            }
            generated::UntaggedSelbriSyntax::CoSelbri(selbri) => {
                self.visit_co_selbri(selbri);
                self.raw_for_node(selbri.as_ref())
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_co_selbri(&mut self, selbri: &'tree generated::CoSelbriSyntax) {
        self.visit_tanru_selbri(&selbri.leading_selbri);
        if let Some(tail) = selbri.co_tail.as_ref() {
            self.visit_co_selbri(&tail.trailing_selbri);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_connected_selbri(&mut self, selbri: &'tree generated::ConnectedSelbriSyntax) {
        self.visit_bound_selbri(&selbri.leading_selbri);
        for continuation in &selbri.continuations {
            match continuation.as_ref() {
                generated::ConnectedSelbriContinuationSyntax::SimpleConnectedSelbriContinuation(
                    continuation,
                ) => self.visit_bound_selbri(&continuation.trailing_selbri),
                generated::ConnectedSelbriContinuationSyntax::GroupedConnectedSelbriContinuation(
                    continuation,
                ) => {
                    if let Some(tense_modal) = continuation.tense_modal.as_deref() {
                        self.walk_node(tense_modal);
                    }
                    self.visit_tanru_selbri(&continuation.inner_selbri);
                }
                generated::ConnectedSelbriContinuationSyntax::ExpJaGroupedConnectedSelbriContinuation(
                    continuation,
                ) => {
                    if let Some(tense_modal) = continuation.tense_modal.as_deref() {
                        self.walk_node(tense_modal);
                    }
                    self.visit_tanru_selbri(&continuation.inner_selbri);
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_tanru_selbri(&mut self, selbri: &'tree generated::TanruSelbriSyntax) {
        self.visit_connected_selbri(&selbri.first_selbri);
        for unit in &selbri.additional_selbri {
            self.visit_connected_selbri(unit);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_relation_unit(&mut self, unit: &'tree generated::TanruUnitSyntax) {
        if !self.soi.is_empty() {
            let id = self.raw_for_node(unit);
            self.soi_before(self.index.nodes[id.0].metadata.leaf_start);
        }
        self.visit_linked_tanru_unit(&unit.base);
        for assignment in &unit.assignments {
            self.visit_linked_tanru_unit(&assignment.tanru_unit);
            let (target, rule) = if self.scope.in_description {
                (
                    self.raw_for_node(unit.base.as_ref()),
                    ReferenceRule::CeiAssignsDescriptionRelation,
                )
            } else if let Some(bridi) = self.scope.current_bridi {
                (bridi.0, ReferenceRule::CeiAssignsEnclosingBridi)
            } else {
                continue;
            };
            if let Some(label) = generated_relation_unit_assignment_label(&assignment.tanru_unit) {
                self.scope.cei_bindings.insert(label, target);
            }
            self.add_edge(
                ReferenceKind::ProBridiAssignment,
                self.raw_for_node(assignment.tanru_unit.as_ref()),
                target_resolved_node(target),
                rule,
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_bound_selbri(&mut self, selbri: &'tree generated::BoundSelbriSyntax) {
        self.visit_plain_bo_selbri(&selbri.leading_selbri);
        if let Some(tail) = selbri.bo_tail.as_deref() {
            if let Some(tense_modal) = tail.tense_modal.as_deref() {
                self.walk_node(tense_modal);
            }
            self.visit_bound_selbri(&tail.trailing_selbri);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_plain_bo_selbri(&mut self, selbri: &'tree generated::PlainBoSelbriSyntax) {
        match selbri {
            generated::PlainBoSelbriSyntax::PlainBoTanruUnit(unit) => {
                self.visit_relation_unit(&unit.leading_unit);
                if let Some(tail) = unit.bo_tail.as_deref() {
                    self.visit_plain_bo_selbri(&tail.trailing_selbri);
                }
            }
            generated::PlainBoSelbriSyntax::ExpRelativeTanruUnit(unit) => {
                self.visit_relation_unit(&unit.leading_unit);
                self.walk_node(unit.relative_clauses.as_ref());
                if let Some(tail) = unit.bo_tail.as_deref() {
                    self.visit_plain_bo_selbri(&tail.trailing_selbri);
                }
            }
            generated::PlainBoSelbriSyntax::ForethoughtSelbriConnection(selbri) => {
                self.visit_relation(&selbri.leading_selbri);
                self.visit_plain_bo_selbri(&selbri.first_branch.selbri);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_linked_tanru_unit(&mut self, unit: &'tree generated::LinkedTanruUnitSyntax) {
        self.visit_tanru_unit_atom(&unit.base);
        if let Some(linkargs) = &unit.linkargs {
            self.walk_node(linkargs);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_tanru_unit_atom(&mut self, unit: &'tree generated::TanruUnitAtomSyntax) {
        self.visit_tanru_unit_atom_base(&unit.base);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_tanru_unit_atom_base(&mut self, base: &'tree generated::TanruUnitAtomBaseSyntax) {
        match base {
            generated::TanruUnitAtomBaseSyntax::ProBridiTanruUnit(unit) => {
                self.resolve_goha_source(
                    self.raw_for_node(base),
                    self.raw_for_node(unit),
                    unit.goha.value.cmavo(),
                    &unit.goha.free_modifiers,
                );
            }
            generated::TanruUnitAtomBaseSyntax::GohaWordTanruUnit(unit) => {
                self.resolve_goha_source(
                    self.raw_for_node(base),
                    self.raw_for_node(unit),
                    unit.0.value.cmavo(),
                    &unit.0.free_modifiers,
                );
            }
            generated::TanruUnitAtomBaseSyntax::WordTanruUnit(unit) => {
                if let Some(label) = CeiLabel::from_broda_word_like(unit.0.value.core_word()) {
                    self.resolve_broda_source(
                        self.raw_for_node(base),
                        self.raw_for_node(unit),
                        label,
                    );
                }
            }
            generated::TanruUnitAtomBaseSyntax::ScalarNegatedTanruUnit(unit) => {
                self.visit_tanru_unit_atom(&unit.inner_unit);
            }
            generated::TanruUnitAtomBaseSyntax::JaiModalTanruUnit(unit) => {
                if let Some(tense_modal) = unit.tense_modal.as_deref() {
                    self.walk_node(tense_modal);
                }
                self.visit_tanru_unit_atom(&unit.inner_unit);
            }
            generated::TanruUnitAtomBaseSyntax::PreposedLinkargsTanruUnit(unit) => {
                self.walk_node(&unit.linkargs);
                self.visit_linked_tanru_unit(&unit.base);
            }
            generated::TanruUnitAtomBaseSyntax::AbstractionTanruUnit(unit) => {
                self.visit_abstraction(unit);
            }
            generated::TanruUnitAtomBaseSyntax::SumtiSelbriTanruUnit(unit) => {
                self.walk_node(&unit.sumti);
            }
            generated::TanruUnitAtomBaseSyntax::ExpMeksoSelbriTanruUnit(unit) => {
                self.walk_node(&unit.mekso);
            }
            generated::TanruUnitAtomBaseSyntax::ExpMeksoMoiTanruUnit(unit) => {
                self.walk_node(&unit.mekso);
            }
            generated::TanruUnitAtomBaseSyntax::OperatorSelbriTanruUnit(unit) => {
                self.walk_node(&unit.mekso_operator);
            }
            generated::TanruUnitAtomBaseSyntax::GroupedTanruUnit(unit) => {
                self.visit_tanru_selbri(&unit.selbri);
            }
            generated::TanruUnitAtomBaseSyntax::OrdinalTanruUnit(_)
            | generated::TanruUnitAtomBaseSyntax::MehoiTanruUnit(_) => {}
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_abstraction(&mut self, abstraction: &'tree generated::AbstractionTanruUnitSyntax) {
        let abstraction_id = self.raw_for_node(abstraction);
        self.scope.abstraction_stack.push(abstraction_id);
        self.visit_subbridi(&abstraction.subbridi);
        self.scope.abstraction_stack.pop();
    }

    #[requires(true)]
    #[ensures(self.scope.predicate_mentions.len() == old(self.scope.predicate_mentions.len()) + 1)]
    fn note_predicate_mention(&mut self, source: RawSyntaxNodeId) {
        let position = self
            .index
            .metadata(source)
            .and_then(|metadata| {
                metadata
                    .first_source_span
                    .as_ref()
                    .map(|span| span.byte_start)
                    .or(Some(metadata.preorder))
            })
            .unwrap_or(source.0);
        insert_node_mention_sorted(
            &mut self.scope.predicate_mentions,
            NodeMention {
                source,
                target: source,
                position,
            },
        );
    }

    #[requires(true)]
    #[ensures(self.scope.sumti_mentions.len() == old(self.scope.sumti_mentions.len()) + 1)]
    fn note_self_sumti_mention_with_availability(
        &mut self,
        source: SumtiNodeId,
        available_to_ri: bool,
    ) {
        self.note_sumti_mention_with_availability(source, source, available_to_ri);
    }

    #[requires(true)]
    #[ensures(self.scope.sumti_mentions.len() == old(self.scope.sumti_mentions.len()) + 1)]
    fn note_sumti_mention_with_availability(
        &mut self,
        source: SumtiNodeId,
        target: SumtiNodeId,
        available_to_ri: bool,
    ) {
        let position = self.sumti_mention_position(source);
        insert_sumti_mention_sorted(
            &mut self.scope.sumti_mentions,
            SumtiMention {
                source,
                target,
                position,
                available_to_ri,
            },
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn note_letter_sumti_antecedent(
        &mut self,
        source: SumtiNodeId,
        sumti: &'tree generated::SumtiSyntax,
    ) {
        let keys = generated_argument_letter_keys(sumti);
        let position = self.sumti_mention_position(source);
        for key in keys {
            self.scope
                .letter_sumti_mentions
                .entry(key)
                .or_default()
                .push(SumtiMention {
                    source,
                    target: source,
                    position,
                    available_to_ri: false,
                });
        }
    }

    #[requires(!base_letter.is_empty())]
    #[ensures(true)]
    fn resolve_letter_target(&self, base_letter: &str) -> Option<SumtiNodeId> {
        self.scope
            .letter_sumti_mentions
            .get(base_letter)
            .and_then(|mentions| mentions.last())
            .map(|mention| mention.target)
    }

    #[requires(true)]
    #[ensures(true)]
    fn record_wrapped_sumti_atom_koha_reference(
        &mut self,
        source: SumtiNodeId,
        base_sumti: &'tree generated::SumtiAtomSyntax,
    ) {
        self.record_wrapped_koha_reference_from_parts(
            source,
            generated_sumti_atom_koha_cmavo_with_subscript(base_sumti),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn record_wrapped_koha_reference_from_parts(
        &mut self,
        source: SumtiNodeId,
        koha: Option<(Cmavo, Option<usize>)>,
    ) {
        let Some((cmavo, subscript)) = koha else {
            return;
        };
        match cmavo {
            Cmavo::Ri => {
                if let Some(target) =
                    self.latest_argument_mention_target_before(source, subscript.unwrap_or(1))
                {
                    self.add_edge(
                        ReferenceKind::Ri,
                        source.0,
                        target_resolved_node(target.0),
                        ReferenceRule::WrappedRiReferenceSource,
                    );
                }
            }
            Cmavo::Keha => {
                if let Some(target) = subscript
                    .unwrap_or(1)
                    .checked_sub(1)
                    .and_then(|index| self.scope.relative_heads.iter().rev().nth(index).copied())
                {
                    self.add_edge(
                        ReferenceKind::Keha,
                        source.0,
                        target_resolved_node(target.0),
                        ReferenceRule::WrappedKehaReferenceSource,
                    );
                }
            }
            _ => {}
        }
    }

    #[requires(recency_index > 0)]
    #[ensures(true)]
    fn predicate_mention_target_by_recency(&self, recency_index: usize) -> Option<RawSyntaxNodeId> {
        self.scope
            .predicate_mentions
            .iter()
            .rev()
            .nth(recency_index - 1)
            .map(|mention| mention.target)
    }

    #[requires(true)]
    #[ensures(true)]
    fn sumti_mention_position(&self, source: SumtiNodeId) -> usize {
        self.index
            .metadata(source.0)
            .and_then(|metadata| {
                metadata
                    .first_source_span
                    .as_ref()
                    .map(|span| span.byte_start)
            })
            .or_else(|| {
                self.index
                    .metadata(source.0)
                    .map(|metadata| metadata.preorder)
            })
            .unwrap_or(source.0.0)
    }

    #[requires(true)]
    #[ensures(true)]
    fn latest_argument_mention_target_before(
        &self,
        source: SumtiNodeId,
        recency_index: usize,
    ) -> Option<SumtiNodeId> {
        if recency_index == 0 {
            return None;
        }
        let source_position = self.sumti_mention_position(source);
        self.scope
            .sumti_mentions
            .iter()
            .filter(|mention| mention.available_to_ri && mention.position < source_position)
            .rev()
            .nth(recency_index - 1)
            .map(|mention| mention.target)
    }

    #[requires(true)]
    #[ensures(true)]
    fn resolve_koha(
        &mut self,
        source: SumtiNodeId,
        cmavo: Option<Cmavo>,
        subscript: Option<usize>,
    ) -> Option<SumtiNodeId> {
        let Some(cmavo) = cmavo else {
            return None;
        };
        match cmavo {
            Cmavo::Ri => {
                let target_argument =
                    self.latest_argument_mention_target_before(source, subscript.unwrap_or(1));
                let target = target_argument
                    .map(|sumti| target_resolved_node(sumti.0))
                    .unwrap_or_else(|| target_unresolved("ri has no prior sumti"));
                self.add_edge(
                    ReferenceKind::Ri,
                    source.0,
                    target,
                    ReferenceRule::RiPreviousSumti,
                );
                target_argument
            }
            Cmavo::Cehu => {
                let target = subscript
                    .unwrap_or(1)
                    .checked_sub(1)
                    .and_then(|index| {
                        self.scope
                            .abstraction_stack
                            .iter()
                            .rev()
                            .nth(index)
                            .copied()
                    })
                    .map(target_resolved_node)
                    .unwrap_or_else(|| target_unresolved("ce'u is outside an abstraction"));
                self.add_edge(
                    ReferenceKind::Cehu,
                    source.0,
                    target,
                    ReferenceRule::CehuCurrentAbstraction,
                );
                None
            }
            Cmavo::Ra => {
                self.add_edge(
                    ReferenceKind::Ra,
                    source.0,
                    target_vague(VagueReferenceKind::DistantSumti),
                    ReferenceRule::RaVague,
                );
                None
            }
            Cmavo::Ru => {
                self.add_edge(
                    ReferenceKind::Ru,
                    source.0,
                    target_vague(VagueReferenceKind::DistantSumti),
                    ReferenceRule::RuVague,
                );
                None
            }
            Cmavo::Keha => {
                let target = subscript
                    .unwrap_or(1)
                    .checked_sub(1)
                    .and_then(|index| self.scope.relative_heads.iter().rev().nth(index).copied())
                    .map(|sumti| target_resolved_node(sumti.0))
                    .unwrap_or_else(|| target_unresolved("ke'a is outside a relative clause"));
                self.add_edge(
                    ReferenceKind::Keha,
                    source.0,
                    target,
                    ReferenceRule::KehaCurrentRelativeHead,
                );
                None
            }
            Cmavo::Dihe => {
                self.scope.pending_next_utterance_sources.push(source.0);
                None
            }
            Cmavo::Dei | Cmavo::Dihu => {
                let target_node = match cmavo {
                    Cmavo::Dei => self.scope.current_utterance,
                    Cmavo::Dihu => self.scope.utterance_history.last().copied(),
                    _ => unreachable!("utterance arm only handles dei and di'u"),
                };
                let target = target_node.map(target_resolved_node).unwrap_or_else(|| {
                    target_unresolved("utterance reference has no determinate target")
                });
                self.add_edge(
                    ReferenceKind::Utterance,
                    source.0,
                    target,
                    ReferenceRule::NeighborUtteranceByForm,
                );
                None
            }
            Cmavo::Voha | Cmavo::Vohe | Cmavo::Vohi | Cmavo::Voho | Cmavo::Vohu => {
                self.pending.push(PendingReference::Reflexive {
                    source: source.0,
                    scope: self.scope.reflexive_scope,
                    slot: voha_slot(cmavo),
                });
                None
            }
            Cmavo::Da | Cmavo::De | Cmavo::Di => {
                if let Some(target) = self.scope.da_bindings.get(&cmavo).copied() {
                    self.add_edge(
                        ReferenceKind::DaSeries,
                        source.0,
                        target_resolved_node(target.0),
                        ReferenceRule::DaActiveVariableBinding,
                    );
                    Some(target)
                } else {
                    self.scope.da_bindings.insert(cmavo, source);
                    None
                }
            }
            _ => {
                if let Some(target) = self.scope.koha_bindings.get(&cmavo).copied() {
                    self.add_edge(
                        ReferenceKind::Koha,
                        source.0,
                        target_resolved_node(target.0),
                        ReferenceRule::KohaGoiBinding,
                    );
                    Some(target)
                } else {
                    None
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bind_row(&mut self, base: RawSyntaxNodeId, target: RawSyntaxNodeId) {
        let ([use_frame], [row]) = (
            self.placement.places.frames_for_node(base),
            self.placement.places.frames_for_node(target),
        ) else {
            return;
        };
        // An enclosing bridi can already have a CEI name. It is still
        // being defined and cannot supply a completed row to itself.
        if self.scope.predicate_stack.contains(&target) {
            return;
        }
        self.placement.bindings.insert(*use_frame, *row);
        self.pending.push(PendingReference::Project {
            use_frame: *use_frame,
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn project_row(&mut self, use_frame: SelbriPlaceFrameId, row: SelbriPlaceFrameId) {
        for i in 0..self.placement.places.assignments_for_frame(use_frame).len() {
            let id = self.placement.places.assignments_for_frame(use_frame)[i];
            let a = &self.placement.places.assignments[id.0];
            if !matches!(a.slot, PlaceSlot::Numbered(_) | PlaceSlot::Fai) {
                continue;
            };
            let mut routes = Vec::new();
            let mut raised = false;
            let crossed_join = self.visit_routes(
                FramePlace {
                    frame: row,
                    slot: a.slot,
                },
                self.placement.paths.joined.contains(&id),
                Some(id),
                |pass, place, _| {
                    let PlaceSlot::Numbered(rank) = place.slot else {
                        return;
                    };
                    let promoted_tag = match pass
                        .index
                        .node(pass.placement.places.frames[place.frame.0].node)
                    {
                        Some(GeneratedSyntaxNodeRef::TanruUnitAtomBaseSyntaxWordTanruUnit(_)) => {
                            None
                        }
                        Some(GeneratedSyntaxNodeRef::JaiModalTanruUnitSyntax(unit))
                            if rank.get() == 1 =>
                        {
                            let Some(tag) = unit.tense_modal.as_deref() else {
                                // Bare JAI raises a sumti into a new x1. Keep its site
                                // for selection, but it has no dictionary place
                                // (CLL §§9.12, 11.10 and int19h/cll#658).
                                raised = true;
                                return;
                            };
                            Some(pass.raw_for_node(tag))
                        }
                        _ => return,
                    };
                    let projection = UseProjection {
                        origin: place.frame,
                        place: rank,
                        promoted_tag,
                    };
                    if !routes.contains(&projection) {
                        routes.push(projection);
                    }
                },
            );
            if raised || crossed_join || !routes.is_empty() {
                self.projections.insert(id, routes);
            }
        }
    }

    // Keep the closest replacement along each route. Delay the join's arity
    // check until all saved conversions and links have run (CLL 7.26, 7.41).
    #[requires(start.frame.0 < self.placement.places.frames.len())]
    #[ensures(true)]
    fn visit_routes(
        &mut self,
        start: FramePlace,
        joined: bool,
        assignment: Option<SumtiPlaceAssignmentId>,
        mut visit: impl FnMut(&Self, FramePlace, &[SumtiPlaceAssignmentId]),
    ) -> bool {
        // A completed definition cannot change. Fill the cache from the
        // leaves up so two GIhA tails can share the entire earlier dialogue.
        let roots: SmallVec<[_; 1]> = self
            .placement
            .rows(start.frame)
            .iter()
            .filter(|r| assignment.is_none_or(|id| self.placement.follows(id, r.taken)))
            .map(|r| (start, joined, r.taken))
            .collect();
        let mut pending = roots.to_vec();
        while let Some(key @ (place, joined, taken)) = pending.pop() {
            if self.saved_routes.contains_key(&key) {
                continue;
            }
            let frame = &self.placement.places.frames[place.frame.0];
            let selbri_join = frame.kind == PlaceFrameKind::ConnectiveBranching;
            let child_join = joined || selbri_join;
            let mut result = SavedRoutes {
                crossed_join: child_join,
                ..Default::default()
            };
            let children: SmallVec<[FramePlace; 1]> =
                if let Some(&row) = self.placement.bindings.get(&place.frame) {
                    smallvec![FramePlace {
                        frame: row,
                        ..place
                    }]
                } else if let PlaceFramePropagation::ConnectiveBranches { branches } =
                    &frame.propagation
                {
                    branches
                        .iter()
                        .map(|&frame| FramePlace { frame, ..place })
                        .collect()
                } else if let Ok(next) = inner_places(
                    &self.placement.places.frames,
                    &self.placement.link_masks,
                    place,
                ) {
                    next
                } else {
                    self.saved_routes.insert(key, result);
                    continue;
                };
            let children: SmallVec<[_; 1]> = children
                .into_iter()
                .flat_map(|child| {
                    self.placement
                        .inner_masks(place.frame, taken, child.frame)
                        .into_iter()
                        .map(move |m| (child, child_join, m))
                })
                .collect();
            if children.iter().any(|p| !self.saved_routes.contains_key(p)) {
                pending.push(key);
                pending.extend(children.iter().rev().copied());
                continue;
            }
            // Structural wrappers union their arms. Only a reserved link remains visible.
            let sites = (selbri_join
                || !matches!(
                    frame.propagation,
                    PlaceFramePropagation::ConnectiveBranches { .. }
                ))
            .then_some(place)
            .filter(|p| {
                self.placement
                    .places
                    .assignments_for_frame_slot(p.frame, p.slot)
                    .iter()
                    .any(|id| {
                        self.placement.follows(*id, taken)
                            && (self.placement.places.assignments[id.0].term.is_some()
                                || self.placement.reserved_links.contains(id))
                    })
            })
            .map(|p| (p, taken));
            if children.is_empty()
                && (!joined
                    || !matches!(place.slot,PlaceSlot::Numbered(n) if !base_place_available(self.index,frame,n)))
            {
                result.paths.push((place, sites));
            }
            for child in children {
                let inner = &self.saved_routes[&child];
                result.crossed_join |= inner.crossed_join;
                for &(end, inherited) in &inner.paths {
                    let route = (end, sites.or(inherited));
                    if !result.paths.contains(&route) {
                        result.paths.push(route);
                    }
                }
            }
            self.saved_routes.insert(key, result);
        }
        let mut crossed = false;
        for key in roots {
            let result = &self.saved_routes[&key];
            crossed |= result.crossed_join;
            for &(end, site) in &result.paths {
                let mut ids: SmallVec<[_; 2]> = SmallVec::new();
                if let Some((s, m)) = site {
                    ids.extend(
                        self.placement
                            .places
                            .assignments_for_frame_slot(s.frame, s.slot)
                            .iter()
                            .copied()
                            .filter(|id| self.placement.follows(*id, m)),
                    );
                }
                visit(self, end, &ids);
            }
        }
        crossed
    }

    #[requires(true)]
    #[ensures(true)]
    fn resolve_goha_source(
        &mut self,
        base: RawSyntaxNodeId,
        source: RawSyntaxNodeId,
        cmavo: Option<Cmavo>,
        modifiers: &[Arc<generated::FreeModifierSyntax>],
    ) {
        let Some(cmavo) = cmavo else {
            return;
        };
        match cmavo {
            Cmavo::Gohi => {
                // CLL §7.6 equates go'e with go'i xi re.
                let mut index = None;
                for modifier in modifiers {
                    if let generated::FreeModifierSyntax::XiFreeModifier(xi) = modifier.as_ref() {
                        let generated::XiFreeModifierSyntax::XiNumberFreeModifier(number) =
                            xi.as_ref()
                        else {
                            return;
                        };
                        let Some(n @ 1..) =
                            generated_number_words_to_usize(&number.expression.0.number)
                        else {
                            return;
                        };
                        if index.replace(n).is_some()
                            || number
                                .expression
                                .0
                                .free_modifiers
                                .iter()
                                .chain(
                                    number
                                        .expression
                                        .0
                                        .boi
                                        .iter()
                                        .flat_map(|boi| &boi.free_modifiers),
                                )
                                .any(|m| {
                                    matches!(
                                        m.as_ref(),
                                        generated::FreeModifierSyntax::XiFreeModifier(_)
                                    )
                                })
                        {
                            return;
                        }
                    }
                }
                let prior = self.predicate_mention_target_by_recency(index.unwrap_or(1));
                if let Some(node) = prior {
                    self.bind_row(base, node);
                }
                let target = prior
                    .map(target_resolved_node)
                    .unwrap_or_else(|| target_unresolved("go'i has no prior bridi"));
                self.add_edge(
                    ReferenceKind::GohaSeries,
                    source,
                    target,
                    if index.is_some() {
                        ReferenceRule::GohiByRecency
                    } else {
                        ReferenceRule::GohiPreviousBridi
                    },
                );
            }
            Cmavo::Gohe => {
                let prior = self.predicate_mention_target_by_recency(2);
                if let Some(node) = prior {
                    self.bind_row(base, node);
                }
                let target = prior
                    .map(target_resolved_node)
                    .unwrap_or_else(|| target_unresolved("go'e has no second-prior bridi"));
                self.add_edge(
                    ReferenceKind::GohaSeries,
                    source,
                    target,
                    ReferenceRule::GoheSecondPriorBridi,
                );
            }
            Cmavo::Goha | Cmavo::Gohu | Cmavo::Goho => {
                self.add_edge(
                    ReferenceKind::GohaSeries,
                    source,
                    target_vague(VagueReferenceKind::Bridi),
                    ReferenceRule::GohaUnresolvedContextSensitive,
                );
            }
            Cmavo::Nei => {
                let target = self
                    .scope
                    .discourse_predicate_stack
                    .last()
                    .copied()
                    .map(target_resolved_node)
                    .unwrap_or_else(|| target_unresolved("nei is outside a current bridi"));
                self.add_edge(
                    ReferenceKind::GohaSeries,
                    source,
                    target,
                    ReferenceRule::NeiCurrentBridi,
                );
            }
            Cmavo::Noha => {
                let target = self
                    .scope
                    .predicate_stack
                    .iter()
                    .rev()
                    .nth(1)
                    .copied()
                    .map(target_resolved_node)
                    .unwrap_or_else(|| {
                        target_unresolved("no'a outer-bridi stack has no outer bridi")
                    });
                self.add_edge(
                    ReferenceKind::GohaSeries,
                    source,
                    target,
                    ReferenceRule::NohaOuterBridi,
                );
            }
            Cmavo::Buha | Cmavo::Buhe | Cmavo::Buhi => {
                if let Some(target) = self.scope.selbri_variable_bindings.get(&cmavo).copied() {
                    self.add_edge(
                        ReferenceKind::BrodaSeries,
                        source,
                        target_resolved_node(target.0),
                        ReferenceRule::PrenexBindingProSelbri,
                    );
                }
                if let Some(label) = CeiLabel::from_buha_cmavo(cmavo)
                    && let Some(target) = self.scope.cei_bindings.get(&label).copied()
                {
                    self.bind_row(base, target);
                    self.add_edge(
                        ReferenceKind::BrodaSeries,
                        source,
                        target_resolved_node(target),
                        ReferenceRule::CeiBindingProBridi,
                    );
                }
            }
            _ => {}
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn resolve_broda_source(
        &mut self,
        base: RawSyntaxNodeId,
        source: RawSyntaxNodeId,
        label: CeiLabel,
    ) {
        if let Some(target) = self.scope.cei_bindings.get(&label).copied() {
            self.bind_row(base, target);
            self.add_edge(
                ReferenceKind::BrodaSeries,
                source,
                target_resolved_node(target),
                ReferenceRule::CeiBindingBroda,
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_edge(
        &mut self,
        kind: ReferenceKind,
        source: RawSyntaxNodeId,
        target: ReferenceTarget,
        rule: ReferenceRule,
    ) {
        self.pending.push(PendingReference::Ready {
            kind,
            source,
            target,
            rule,
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn raw_for_node<N: GeneratedSyntaxTreeNode>(&self, node: &'tree N) -> RawSyntaxNodeId {
        self.index.id_for_tree_node(node).unwrap_or_else(|| {
            panic!(
                "generated syntax node belongs to indexed syntax tree: {:?}",
                node.as_node_ref().map(|node| node.constructor_name())
            )
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_node<N>(&mut self, node: &'tree N)
    where
        N: GeneratedSyntaxTreeWalkable<'tree> + ?Sized,
    {
        if self.stopped || self.cancellation.is_cancelled() {
            self.stopped = true;
            return;
        }
        GeneratedSyntaxTreeWalkable::walk_with(node, self);
    }

    /// Visit one term leaf, whichever hierarchy level listed it.
    #[requires(true)]
    #[ensures(true)]
    fn visit_term_leaf(&mut self, node: GeneratedSimpleTermRef<'tree>) {
        match node {
            GeneratedSimpleTermRef::SumtiTerm(term) => self.visit_argument(&term.0),
            GeneratedSimpleTermRef::PlaceTaggedSumtiTerm(term) => self.walk_node(&term.sumti),
            GeneratedSimpleTermRef::FaChainTaggedSumtiTerm(term) => {
                if let generated::TaggedOrElidedSumtiSyntax::Sumti(sumti) = term.sumti.as_ref() {
                    self.visit_argument(sumti);
                }
            }
            GeneratedSimpleTermRef::TaggedSumtiTerm(term) => {
                self.walk_node(term.tense_modal);
                self.walk_node(term.sumti);
            }
            GeneratedSimpleTermRef::ElidedNaheFihoTagTerm(term) => {
                self.walk_node(&term.tense_modal);
                self.walk_node(&term.sumti);
            }
            // The operand tree is walked directly rather than through the whole termset node, so
            // the opening forethought connective is skipped exactly as it is for the NUhI-present
            // termset below: this walk visits term operands, not the connective that joins them.
            GeneratedSimpleTermRef::GekTermset(term) => {
                self.walk_node(term.0.operands.as_ref());
            }
            GeneratedSimpleTermRef::ForethoughtTermset(term) => {
                for term in &term.terms {
                    self.walk_node(term.as_ref());
                }
                for term in &term.first_branch.terms {
                    self.walk_node(term.as_ref());
                }
            }
            GeneratedSimpleTermRef::NuhiTermset(term) => {
                for term in &term.termset {
                    self.walk_node(term.as_ref());
                }
            }
            GeneratedSimpleTermRef::FihoiProposalAdverbialTerm(term) => {
                self.visit_subbridi(&term.subsentence);
            }
            GeneratedSimpleTermRef::ExpSoiAdverbialTerm(term) => {
                self.visit_subbridi(&term.0.subsentence);
            }
            GeneratedSimpleTermRef::TaggedSumtiBeforeTagTerm(term) => self.walk_node(&term.0),
            GeneratedSimpleTermRef::NaKuTerm(_) | GeneratedSimpleTermRef::BareNaTerm(_) => {}
        }
    }
}

impl<'index, 'tree> GeneratedSyntaxTreeWalker<'tree>
    for GeneratedDiscourseReferenceBuilder<'index, 'tree>
{
    #[requires(true)]
    #[ensures(true)]
    fn walk_text(&mut self, node: &'tree GeneratedTextSyntax) {
        let outer = self.scope.reflexive_scope;
        self.begin_sentence();
        for free_modifier in &node.leading_free_modifiers {
            self.walk_node(free_modifier);
        }
        for statement in &node.leading_i_statements {
            self.begin_sentence();
            for free_modifier in &statement.free_modifiers {
                self.walk_node(free_modifier);
            }
        }
        if let Some(paragraphs) = node.paragraphs.as_deref() {
            self.walk_node(paragraphs);
        }
        self.soi_through(node);
        self.scope.reflexive_scope = outer;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_text_body(&mut self, node: &'tree generated::TextBodySyntax) {
        let outer = self.scope.reflexive_scope;
        for statement in &node.leading_i_statements {
            self.begin_sentence();
            for free_modifier in &statement.free_modifiers {
                self.walk_node(free_modifier);
            }
        }
        if let Some(paragraphs) = node.paragraphs.as_deref() {
            self.walk_node(paragraphs);
        }
        self.soi_through(node);
        self.scope.reflexive_scope = outer;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_text_paragraphs(&mut self, node: &'tree generated::TextParagraphsSyntax) {
        match node {
            generated::TextParagraphsSyntax::TextParagraphWithAdditionalNiho(paragraphs) => {
                self.walk_node(paragraphs);
            }
            generated::TextParagraphsSyntax::TextNihoParagraphs(paragraphs) => {
                for paragraph in &paragraphs.0 {
                    self.walk_node(paragraph);
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_text_paragraph_with_additional_niho(
        &mut self,
        node: &'tree generated::TextParagraphWithAdditionalNihoSyntax,
    ) {
        self.walk_node(&node.first);
        for paragraph in &node.additional_niho {
            self.walk_node(paragraph);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_paragraph(&mut self, node: &'tree generated::ParagraphSyntax) {
        self.walk_node(&node.0);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_niho_paragraph(&mut self, node: &'tree generated::NihoParagraphSyntax) {
        self.begin_sentence();
        for free_modifier in &node.free_modifiers {
            self.walk_node(free_modifier);
        }
        if let Some(statements) = node.statements.as_deref() {
            self.walk_node(statements);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_paragraph_statement_sequence(
        &mut self,
        node: &'tree generated::ParagraphStatementSequenceSyntax,
    ) {
        self.walk_node(&node.initial.0);
        for statement in &node.following {
            self.begin_sentence();
            for free_modifier in &statement.free_modifiers {
                self.walk_node(free_modifier);
            }
            if let Some(statement) = statement.statement.as_deref() {
                self.walk_node(statement);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_statement_or_fragment(&mut self, node: &'tree generated::StatementOrFragmentSyntax) {
        match node {
            generated::StatementOrFragmentSyntax::StatementOrFragmentStatement(statement) => {
                self.visit_statement(&statement.0);
            }
            generated::StatementOrFragmentSyntax::FragmentStatement(fragment) => {
                if matches!(self.scope.reflexive_scope, ReflexiveScope::Leading(_)) {
                    self.scope.reflexive_scope = ReflexiveScope::Fragment;
                }
                self.walk_node(fragment);
            }
        }
        self.soi_through(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_statement(&mut self, node: &'tree generated::StatementSyntax) {
        self.visit_statement(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_statement_join(&mut self, node: &'tree generated::StatementJoinSyntax) {
        self.begin_sentence();
        if let Some(statement) = node.trailing_statement.as_deref() {
            self.walk_node(statement);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bo_statement_connection(
        &mut self,
        node: &'tree generated::BoStatementConnectionSyntax,
    ) {
        self.walk_node(&node.leading_statement);
        self.begin_sentence();
        if let Some(statement) = node.trailing_statement.as_deref() {
            self.walk_node(statement);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_sentence_trailer(&mut self, node: &'tree generated::ExpSentenceTrailerSyntax) {
        for modifier in &node.free_modifiers {
            self.walk_node(modifier);
        }
        self.walk_node(&node.subsentence);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_statement_atom(&mut self, node: &'tree generated::StatementAtomSyntax) {
        match node {
            generated::StatementAtomSyntax::BridiStatement(statement) => {
                self.walk_node(statement);
            }
            generated::StatementAtomSyntax::TextGroupStatement(statement) => {
                self.walk_node(statement);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_text_group_statement(&mut self, node: &'tree generated::TextGroupStatementSyntax) {
        if let Some(tense_modal) = node.tense_modal.as_deref() {
            self.walk_node(tense_modal);
        }
        self.walk_node(&node.text);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi_statement(&mut self, node: &'tree generated::BridiStatementSyntax) {
        let outer = self.enter_sentence(BridiNodeId(self.raw_for_node(&node.0)));
        self.visit_predicate(&node.0);
        self.scope.reflexive_scope = outer;
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bridi(&mut self, node: &'tree generated::BridiSyntax) {
        self.visit_predicate(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_term(&mut self, node: &'tree generated::TermSyntax) {
        match node {
            generated::TermSyntax::PeheTermsetConnection(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::TermSyntax::TermsetGroup(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::TermSyntax::ConnectedTerm(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::TermSyntax::StagBoundTermConnection(term) => self.walk_node(term),
            _ => {
                let Some(leaf) = GeneratedSimpleTermRef::from_term(node) else {
                    unreachable!("term leaf conversion rejected a non-connection variant")
                };
                self.visit_term_leaf(leaf);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_cehe_term(&mut self, node: &'tree generated::CeheTermSyntax) {
        match node {
            generated::CeheTermSyntax::TermsetGroup(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::CeheTermSyntax::ConnectedTerm(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::CeheTermSyntax::StagBoundTermConnection(term) => self.walk_node(term),
            _ => {
                let Some(leaf) = GeneratedSimpleTermRef::from_cehe(node) else {
                    unreachable!("CEhE-level leaf conversion rejected a non-connection variant")
                };
                self.visit_term_leaf(leaf);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_loose_term(&mut self, node: &'tree generated::LooseTermSyntax) {
        match node {
            generated::LooseTermSyntax::ConnectedTerm(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::LooseTermSyntax::StagBoundTermConnection(term) => self.walk_node(term),
            _ => {
                let Some(leaf) = GeneratedSimpleTermRef::from_loose(node) else {
                    unreachable!("loose-level leaf conversion rejected a non-connection variant")
                };
                self.visit_term_leaf(leaf);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_nonabs_term(&mut self, node: &'tree generated::NonabsTermSyntax) {
        match node {
            generated::NonabsTermSyntax::ConnectedTerm(term) => {
                self.walk_node(&term.leading_term);
                for continuation in &term.continuations {
                    self.walk_node(&continuation.trailing_term);
                }
            }
            generated::NonabsTermSyntax::StagBoundTermConnection(term) => self.walk_node(term),
            _ => {
                let Some(leaf) = GeneratedSimpleTermRef::from_nonabs(node) else {
                    unreachable!("nonabs-level leaf conversion rejected a non-connection variant")
                };
                self.visit_term_leaf(leaf);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_simple_term(&mut self, node: &'tree generated::SimpleTermSyntax) {
        self.visit_term_leaf(GeneratedSimpleTermRef::from_simple(node));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bound_term(&mut self, node: &'tree generated::BoundTermSyntax) {
        let Some(node) = GeneratedSimpleTermRef::from_bound(node) else {
            return;
        };
        self.visit_term_leaf(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_sumti(&mut self, node: &'tree generated::SumtiSyntax) {
        self.visit_argument(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_selbri(&mut self, node: &'tree generated::SelbriSyntax) {
        self.visit_relation(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_relative_clause_list(&mut self, node: &'tree generated::RelativeClauseListSyntax) {
        self.visit_relative_clause_list_without_head(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_text_quote(&mut self, node: &'tree generated::TextQuoteSyntax) {
        self.visit_text_with_quote_anaphora_context(&node.text);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_linkargs(&mut self, node: &'tree generated::LinkargsSyntax) {
        generated::walk::linkargs(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bei_link(&mut self, node: &'tree generated::BeiLinkSyntax) {
        generated::walk::bei_link(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_quantifier(&mut self, node: &'tree generated::QuantifierSyntax) {
        generated::walk::quantifier(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso(&mut self, node: &'tree generated::MeksoSyntax) {
        generated::walk::mekso(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_mekso_operator(&mut self, node: &'tree generated::MeksoOperatorSyntax) {
        generated::walk::mekso_operator(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_leading_term_tag_tense_modal(
        &mut self,
        node: &'tree generated::LeadingTermTagTenseModalSyntax,
    ) {
        if let generated::LeadingTermTagTenseModalSyntax::TenseModal(tense_modal) = node {
            self.walk_node(tense_modal);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_tense_modal(&mut self, node: &'tree generated::TenseModalSyntax) {
        self.walk_node(&node.0);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_tense_modal_body(&mut self, node: &'tree generated::TenseModalBodySyntax) {
        match node {
            generated::TenseModalBodySyntax::ConnectedTenseModal(tense_modal) => {
                self.walk_node(&tense_modal.first);
                for continuation in &tense_modal.continuations {
                    self.walk_node(&continuation.tense_modal);
                }
            }
            generated::TenseModalBodySyntax::TenseModalAtom(tense_modal) => {
                self.walk_node(tense_modal);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_tense_modal_atom(&mut self, node: &'tree generated::TenseModalAtomSyntax) {
        if let generated::TenseModalAtomSyntax::FihoTense(fiho) = node {
            self.visit_relation(&fiho.selbri);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_free_modifier(&mut self, node: &'tree generated::FreeModifierSyntax) {
        // The index also contains SOI on hosts reached by this walk.
        // Only the index consumes them so their sumti are visited once.
        if matches!(node, generated::FreeModifierSyntax::SoiFreeModifier(_)) {
            self.soi_through(node);
            return;
        }
        if !self.soi.is_empty() {
            let id = self.raw_for_node(node);
            self.soi_before(self.index.nodes[id.0].metadata.leaf_start);
        }
        // A remark can refer out, but cannot publish names or advance
        // the surrounding conversation (CLL §19.12).
        let outside = matches!(
            node,
            generated::FreeModifierSyntax::SeiFreeModifier(_)
                | generated::FreeModifierSyntax::ParentheticalText(_)
        )
        .then(|| self.enter_remark());
        self.visit_free_modifier(node);
        self.soi_through(node);
        if let Some(outer) = outside {
            self.leave_remark(outer);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_vocative_sumti(&mut self, node: &'tree generated::VocativeSumtiSyntax) {
        match node {
            generated::VocativeSumtiSyntax::SelbriVocativeSumti(sumti) => {
                if let Some(clauses) = &sumti.leading_relative_clauses {
                    self.visit_relative_clause_list_without_head(clauses);
                }
                self.visit_relation(&sumti.selbri);
                if let Some(clauses) = &sumti.trailing_relative_clauses {
                    self.visit_relative_clause_list_without_head(clauses);
                }
            }
            generated::VocativeSumtiSyntax::CmevlaVocativeSumti(sumti) => {
                if let Some(clauses) = &sumti.leading_relative_clauses {
                    self.visit_relative_clause_list_without_head(clauses);
                }
                if let Some(clauses) = &sumti.trailing_relative_clauses {
                    self.visit_relative_clause_list_without_head(clauses);
                }
            }
            generated::VocativeSumtiSyntax::Sumti(sumti) => self.visit_argument(sumti),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_i_paragraph_statement_connective(
        &mut self,
        _node: &'tree generated::IParagraphStatementConnectiveSyntax,
    ) {
    }

    // Boundary: these paragraph/statement connective nodes are not descended
    // for discourse references. The #219 TreeVisitor spike proved that
    // descending into the `i ... bo` connective `fi'o` selbri for
    // corpus.camxes.157/.159 creates references for connective material
    // instead of only the main statement. The leading-`i` wrapper itself
    // remains traversed because it can carry semantic free modifiers.

    #[requires(true)]
    #[ensures(true)]
    fn walk_tagged_or_elided_sumti_tagged_elided_sumti(
        &mut self,
        _node: &'tree Arc<generated::TaggedElidedSumtiSyntax>,
    ) {
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_sumti_base_name_sumti(&mut self, node: &'tree Arc<generated::NameSumtiSyntax>) {
        generated::walk::name_sumti(self, node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_fragment_statement_ek_fragment(
        &mut self,
        _node: &'tree Arc<generated::EkFragmentSyntax>,
    ) {
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_fragment_statement_gihek_fragment(
        &mut self,
        _node: &'tree Arc<generated::GihekFragmentSyntax>,
    ) {
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_fragment_statement_multiple_na_fragment(
        &mut self,
        _node: &'tree Arc<generated::MultipleNaFragmentSyntax>,
    ) {
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_fragment_statement_single_na_fragment(
        &mut self,
        _node: &'tree Arc<generated::SingleNaFragmentSyntax>,
    ) {
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_bridi_leading_terms(bridi: &generated::BridiSyntax) -> &[Arc<generated::TermSyntax>] {
    match bridi {
        generated::BridiSyntax::ExpTrailedBridi(sentence) => match sentence.first.as_ref() {
            generated::PlainBridiSyntax::BridiWithLeadingTerms(bridi) => &bridi.leading_terms,
            generated::PlainBridiSyntax::BareCuBridi(_)
            | generated::PlainBridiSyntax::RelationOnlyBridi(_) => &[],
        },
        generated::BridiSyntax::BridiWithLeadingTerms(bridi) => &bridi.leading_terms,
        generated::BridiSyntax::BareCuBridi(_) | generated::BridiSyntax::RelationOnlyBridi(_) => {
            &[]
        }
    }
}

/// One joint of camxes-exp's sentence-level interval connection: the tag before its BO or KE,
/// if any, and the bridi tail it joins.
#[invariant(true)]
#[derive(Clone, Copy)]
struct IntervalBridiTailJointRef<'tree> {
    tense_modal: Option<&'tree generated::TenseModalSyntax>,
    bridi_tail: &'tree generated::BridiTailSyntax,
}

/// The joints of an interval connection after its first tail, in source order.
#[requires(true)]
#[ensures(true)]
fn interval_bridi_tail_joints(
    tail: &generated::ExpIntervalConnectedBridiTailSyntax,
) -> impl Iterator<Item = IntervalBridiTailJointRef<'_>> {
    #[requires(true)]
    #[ensures(true)]
    fn ke(joint: &generated::ExpIntervalKeBridiTailJointSyntax) -> IntervalBridiTailJointRef<'_> {
        IntervalBridiTailJointRef {
            tense_modal: joint.tense_modal.as_deref(),
            bridi_tail: &joint.bridi_tail,
        }
    }
    #[requires(true)]
    #[ensures(true)]
    fn flat(
        joint: &generated::ExpIntervalFlatBridiTailJointSyntax,
    ) -> IntervalBridiTailJointRef<'_> {
        IntervalBridiTailJointRef {
            tense_modal: None,
            bridi_tail: &joint.bridi_tail,
        }
    }
    let leading = match tail.first_joint.as_ref() {
        generated::ExpIntervalLeadingBridiTailJointSyntax::ExpIntervalBoLedBridiTailJoints(
            joints,
        ) => [
            Some(IntervalBridiTailJointRef {
                tense_modal: joints.bo_joint.tense_modal.as_deref(),
                bridi_tail: &joints.bo_joint.bridi_tail,
            }),
            joints.ke_joint.as_deref().map(ke),
        ],
        generated::ExpIntervalLeadingBridiTailJointSyntax::ExpIntervalKeBridiTailJoint(joint) => {
            [Some(ke(joint)), None]
        }
        generated::ExpIntervalLeadingBridiTailJointSyntax::ExpIntervalFlatBridiTailJoint(joint) => {
            [Some(flat(joint)), None]
        }
    };
    #[requires(true)]
    #[ensures(true)]
    fn further(
        joint: &generated::ExpIntervalFurtherBridiTailJointSyntax,
    ) -> IntervalBridiTailJointRef<'_> {
        match joint {
            generated::ExpIntervalFurtherBridiTailJointSyntax::ExpIntervalFlatBridiTailJoint(
                joint,
            ) => flat(joint),
            generated::ExpIntervalFurtherBridiTailJointSyntax::ExpIntervalKeBridiTailJoint(
                joint,
            ) => ke(joint),
        }
    }
    leading
        .into_iter()
        .flatten()
        .chain(tail.further_joints.iter().map(|joint| further(joint)))
}

#[requires(true)]
#[ensures(true)]
fn generated_bridi_tail(bridi: &generated::BridiSyntax) -> &generated::SentenceBridiTailSyntax {
    match bridi {
        generated::BridiSyntax::ExpTrailedBridi(sentence) => match sentence.first.as_ref() {
            generated::PlainBridiSyntax::BridiWithLeadingTerms(bridi) => &bridi.bridi_tail,
            generated::PlainBridiSyntax::BareCuBridi(bridi) => &bridi.bridi_tail,
            generated::PlainBridiSyntax::RelationOnlyBridi(bridi) => &bridi.0,
        },
        generated::BridiSyntax::BridiWithLeadingTerms(bridi) => &bridi.bridi_tail,
        generated::BridiSyntax::BareCuBridi(bridi) => &bridi.bridi_tail,
        generated::BridiSyntax::RelationOnlyBridi(bridi) => &bridi.0,
    }
}

#[requires(true)]
#[ensures(ret.is_none_or(|place| (2..=5).contains(&place)))]
fn generated_se_conversion_place<F>(se: &WithFreeModifiers<Token, F>) -> Option<u8> {
    match se.value.cmavo() {
        Some(Cmavo::Se) => Some(2),
        Some(Cmavo::Te) => Some(3),
        Some(Cmavo::Ve) => Some(4),
        Some(Cmavo::Xe) => Some(5),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_fa_place_slot<F>(fa: &WithFreeModifiers<Token, F>) -> Option<PlaceSlot> {
    match fa.value.cmavo() {
        Some(Cmavo::Fa) => PlaceSlot::numbered(1),
        Some(Cmavo::Fe) => PlaceSlot::numbered(2),
        Some(Cmavo::Fi) => PlaceSlot::numbered(3),
        Some(Cmavo::Fo) => PlaceSlot::numbered(4),
        Some(Cmavo::Fu) => PlaceSlot::numbered(5),
        Some(Cmavo::Fiha) => Some(place_question_slot()),
        Some(Cmavo::Fai) => Some(fai_slot()),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_argument_wraps_ri(sumti: &generated::SumtiSyntax) -> bool {
    generated_argument_koha_cmavo_with_subscript(sumti)
        .is_some_and(|(cmavo, _subscript)| cmavo == Cmavo::Ri)
}

#[requires(true)]
#[ensures(true)]
fn generated_argument_koha_cmavo_with_subscript(
    sumti: &generated::SumtiSyntax,
) -> Option<(Cmavo, Option<usize>)> {
    if sumti.base_sumti.grouped_tail.is_some() {
        return None;
    }
    generated_sumti_afterthought_koha_cmavo_with_subscript(&sumti.base_sumti.leading_sumti)
}

#[requires(true)]
#[ensures(true)]
fn generated_sumti_afterthought_koha_cmavo_with_subscript(
    sumti: &generated::SumtiAfterthoughtSyntax,
) -> Option<(Cmavo, Option<usize>)> {
    if !sumti.continuations.is_empty() {
        return None;
    }
    generated_sumti_bound_koha_cmavo_with_subscript(&sumti.leading_sumti)
}

#[requires(true)]
#[ensures(true)]
fn generated_sumti_bound_koha_cmavo_with_subscript(
    sumti: &generated::SumtiBoundSyntax,
) -> Option<(Cmavo, Option<usize>)> {
    if sumti.bound_tail.is_some() {
        return None;
    }
    generated_sumti_forethought_koha_cmavo_with_subscript(&sumti.leading_sumti)
}

#[requires(true)]
#[ensures(true)]
fn generated_sumti_forethought_koha_cmavo_with_subscript(
    sumti: &generated::SumtiForethoughtSyntax,
) -> Option<(Cmavo, Option<usize>)> {
    match sumti {
        generated::SumtiForethoughtSyntax::SimpleSumti(simple) => {
            generated_simple_sumti_koha_cmavo_with_subscript(simple)
        }
        generated::SumtiForethoughtSyntax::ForethoughtSumti(_) => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_simple_sumti_koha_cmavo_with_subscript(
    sumti: &generated::SimpleSumtiSyntax,
) -> Option<(Cmavo, Option<usize>)> {
    generated_sumti_atom_koha_cmavo_with_subscript(&sumti.base_sumti)
}

#[requires(true)]
#[ensures(true)]
fn generated_sumti_atom_koha_cmavo_with_subscript(
    sumti: &generated::SumtiAtomSyntax,
) -> Option<(Cmavo, Option<usize>)> {
    match sumti {
        generated::SumtiAtomSyntax::SumtiBase(base) => {
            generated_sumti_base_koha_cmavo_with_subscript(base)
        }
        generated::SumtiAtomSyntax::QuantifiedSumti(sumti) => {
            generated_sumti_base_koha_cmavo_with_subscript(&sumti.inner_sumti)
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_sumti_base_koha_cmavo_with_subscript(
    sumti: &generated::SumtiBaseSyntax,
) -> Option<(Cmavo, Option<usize>)> {
    match sumti {
        generated::SumtiBaseSyntax::ProSumti(pro_sumti) => Some((
            pro_sumti.0.value.cmavo()?,
            generated_koha_subscript_index(&pro_sumti.0.free_modifiers),
        )),
        generated::SumtiBaseSyntax::LaheSumti(sumti) => {
            generated_argument_koha_cmavo_with_subscript(&sumti.inner_sumti)
        }
        generated::SumtiBaseSyntax::ScalarNegatedSumti(sumti) => {
            generated_argument_koha_cmavo_with_subscript(&sumti.inner_sumti)
        }
        generated::SumtiBaseSyntax::ScalarNegatedSumtiWithBo(sumti) => {
            generated_argument_koha_cmavo_with_subscript(&sumti.inner_sumti)
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_koha_subscript_index(
    free_modifiers: &[Arc<generated::FreeModifierSyntax>],
) -> Option<usize> {
    free_modifiers
        .iter()
        .find_map(|free_modifier| match free_modifier.as_ref() {
            generated::FreeModifierSyntax::XiFreeModifier(subscript) => match subscript.as_ref() {
                generated::XiFreeModifierSyntax::XiNumberFreeModifier(subscript) => {
                    generated_number_words_to_usize(&subscript.expression.0.number)
                }
                generated::XiFreeModifierSyntax::XiParenthesizedFreeModifier(subscript) => {
                    generated_math_expression_to_usize(&subscript.expression.inner_expression)
                }
                // A camxes-exp `mex_2` subscript is not a plain number.
                generated::XiFreeModifierSyntax::XiLerfuStringFreeModifier(_)
                | generated::XiFreeModifierSyntax::ExpMex2XiFreeModifier(_) => None,
            },
            _ => None,
        })
}

#[requires(true)]
#[ensures(true)]
fn generated_math_expression_to_usize(expression: &generated::MeksoSyntax) -> Option<usize> {
    match expression {
        generated::MeksoSyntax::InfixMekso(expression) if expression.continuations.is_empty() => {
            generated_mekso_precedence_to_usize(&expression.first_expression)
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_mekso_precedence_to_usize(
    expression: &generated::MeksoPrecedenceSyntax,
) -> Option<usize> {
    if expression.tail.is_some() {
        return None;
    }
    generated_mekso_base_to_usize(&expression.left_expression)
}

#[requires(true)]
#[ensures(true)]
fn generated_mekso_base_to_usize(expression: &generated::MeksoBaseSyntax) -> Option<usize> {
    match expression {
        generated::MeksoBaseSyntax::MeksoOperand(operand) => {
            generated_mekso_operand_to_usize(operand)
        }
        generated::MeksoBaseSyntax::ForethoughtCallMekso(_) => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_mekso_operand_to_usize(operand: &generated::MeksoOperandSyntax) -> Option<usize> {
    if operand.grouped_continuation.is_some() {
        return None;
    }
    let connected = &operand.connected_expression.0;
    if !connected.links.is_empty() {
        return None;
    }
    match connected.first.as_ref() {
        generated::BoundOrSimpleMeksoOperandSyntax::SimpleMeksoOperand(operand) => {
            generated_simple_mekso_operand_to_usize(operand)
        }
        generated::BoundOrSimpleMeksoOperandSyntax::BoundMeksoOperand(_) => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_simple_mekso_operand_to_usize(
    operand: &generated::SimpleMeksoOperandSyntax,
) -> Option<usize> {
    match operand {
        generated::SimpleMeksoOperandSyntax::NumberMekso(number) => {
            generated_number_words_to_usize(&number.0.number)
        }
        generated::SimpleMeksoOperandSyntax::ParenthesizedMeksoOperand(operand) => {
            generated_math_expression_to_usize(&operand.inner_expression)
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_number_words_to_usize(words: &generated::NumberWordsSyntax) -> Option<usize> {
    let mut value = cmavo_digit(words.first_number.cmavo())?;
    for continuation in &words.continuations {
        let digit = match continuation.as_ref() {
            generated::NumberWordContinuationSyntax::NumberWordPaContinuation(continuation) => {
                cmavo_digit(continuation.0.cmavo())?
            }
            generated::NumberWordContinuationSyntax::NumberWordLerfuContinuation(_) => return None,
        };
        value = value.checked_mul(10)?.checked_add(digit)?;
    }
    Some(value)
}

#[requires(true)]
#[ensures(!ret.iter().any(|key| key.is_empty()))]
fn generated_argument_letter_keys(sumti: &generated::SumtiSyntax) -> Vec<String> {
    let mut keys = Vec::new();
    if let Some(base_letter) = generated_argument_letter_base(sumti) {
        keys.push(base_letter);
    }
    if let Some(initials) = generated_argument_name_initials(sumti)
        && !keys.iter().any(|key| key == &initials)
    {
        keys.push(initials);
    }
    keys
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| !key.is_empty()))]
fn generated_argument_name_initials(sumti: &generated::SumtiSyntax) -> Option<String> {
    let simple = generated_simple_sumti_from_sumti(sumti)?;
    let generated::SumtiAtomSyntax::SumtiBase(base) = simple.base_sumti.as_ref() else {
        return None;
    };
    let generated::SumtiBaseSyntax::NameSumti(name) = base.as_ref() else {
        return None;
    };
    generated_word_run_initial_key(&name.names.value)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| !key.is_empty()))]
fn generated_argument_letter_base(sumti: &generated::SumtiSyntax) -> Option<String> {
    let simple = generated_simple_sumti_from_sumti(sumti)?;
    match simple.base_sumti.as_ref() {
        generated::SumtiAtomSyntax::SumtiBase(base) => {
            generated_argument_letter_base_from_sumti_base(base)
        }
        generated::SumtiAtomSyntax::QuantifiedSumti(quantified) => {
            generated_argument_letter_base_from_sumti_base(&quantified.inner_sumti)
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| !key.is_empty()))]
fn generated_argument_letter_base_from_sumti_base(
    sumti: &generated::SumtiBaseSyntax,
) -> Option<String> {
    match sumti {
        generated::SumtiBaseSyntax::DescriptorWithGadriSumti(description) => {
            generated_description_tail_base_letter(&description.tail)
        }
        generated::SumtiBaseSyntax::ExpDescriptorWithLeadingSumtiSumti(description) => {
            generated_description_tail_body_base_letter(description.tail.tail.as_ref())
        }
        generated::SumtiBaseSyntax::DescriptorWithOuterQuantifierSumti(description) => {
            generated_description_tail_base_letter(&description.tail)
        }
        generated::SumtiBaseSyntax::DescriptorWithoutGadriSumti(description) => {
            generated_selbri_base_letter(&description.selbri)
        }
        generated::SumtiBaseSyntax::NameSumti(name) => {
            generated_token_base_letter(Some(name.names.value.first()))
        }
        generated::SumtiBaseSyntax::LaheSumti(sumti) => {
            generated_argument_letter_base(&sumti.inner_sumti)
        }
        generated::SumtiBaseSyntax::ScalarNegatedSumti(sumti) => {
            generated_argument_letter_base(&sumti.inner_sumti)
        }
        generated::SumtiBaseSyntax::ScalarNegatedSumtiWithBo(sumti) => {
            generated_argument_letter_base(&sumti.inner_sumti)
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| !key.is_empty()))]
fn generated_description_tail_base_letter(
    tail: &generated::DescriptionTailSyntax,
) -> Option<String> {
    if let Some(tail_sumti) = &tail.leading_tail_elements.tail_sumti
        && let Some(letter) = generated_argument_letter_base_from_sumti_base(tail_sumti.0.as_ref())
    {
        return Some(letter);
    }
    generated_description_tail_body_base_letter(tail.tail.as_ref())
}

/// The base letter a description tail's shared body contributes, whichever leading-element
/// route reached it.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| !key.is_empty()))]
fn generated_description_tail_body_base_letter(
    body: &generated::DescriptionTailBodySyntax,
) -> Option<String> {
    match body {
        generated::DescriptionTailBodySyntax::RelationDescriptionTail(tail) => {
            generated_selbri_base_letter(&tail.selbri)
        }
        generated::DescriptionTailBodySyntax::QuantifierRelationDescriptionTail(tail) => {
            generated_selbri_base_letter(&tail.selbri)
        }
        generated::DescriptionTailBodySyntax::QuantifierSumtiDescriptionTail(tail) => {
            generated_argument_letter_base(&tail.sumti)
        }
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| !key.is_empty()))]
fn generated_selbri_base_letter(selbri: &generated::SelbriSyntax) -> Option<String> {
    generated_relation_first_token(selbri)
        .and_then(|token| generated_token_base_letter(Some(token)))
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| !key.is_empty()))]
fn generated_letter_string_initial_key(letters: &generated::LetterStringSyntax) -> Option<String> {
    let tokens = generated_letter_string_tokens(letters);
    generated_token_run_initial_key(&tokens)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| !key.is_empty()))]
fn generated_word_run_initial_key(tokens: &[Token]) -> Option<String> {
    if tokens.len() <= 1 {
        return None;
    }
    generated_token_run_initial_key(tokens)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| !key.is_empty()))]
fn generated_token_run_initial_key(tokens: &[Token]) -> Option<String> {
    let initials = tokens
        .iter()
        .map(|token| generated_token_base_letter(Some(token)))
        .collect::<Option<Vec<_>>>()?
        .join("");
    (!initials.is_empty()).then_some(initials)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|key| !key.is_empty()))]
fn generated_token_base_letter(token: Option<&Token>) -> Option<String> {
    token.and_then(token_base_letter)
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn generated_letter_string_tokens(letters: &generated::LetterStringSyntax) -> Vec<Token> {
    let mut tokens = generated_letter_tokens(&letters.first_letter);
    for continuation in &letters.continuations {
        match continuation.as_ref() {
            generated::LetterStringContinuationSyntax::LetterStringPaContinuation(continuation) => {
                tokens.push(continuation.0.clone());
            }
            generated::LetterStringContinuationSyntax::LetterStringLerfuContinuation(
                continuation,
            ) => {
                tokens.extend(generated_letter_tokens(&continuation.0));
            }
        }
    }
    tokens
}

#[requires(true)]
#[ensures(!ret.is_empty())]
fn generated_letter_tokens(letter: &generated::LetterTokensSyntax) -> Vec<Token> {
    match letter {
        generated::LetterTokensSyntax::SimpleLerfuWord(word) => vec![word.0.clone()],
        generated::LetterTokensSyntax::LauLerfuWord(word) => {
            let mut tokens = vec![word.lau.clone()];
            tokens.extend(generated_letter_tokens(&word.letter));
            tokens
        }
        generated::LetterTokensSyntax::TeiLerfuWord(word) => {
            let mut tokens = vec![word.tei.clone()];
            tokens.extend(generated_letter_string_tokens(&word.letters));
            tokens.push(word.foi.clone());
            tokens
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_simple_sumti_from_sumti(
    sumti: &generated::SumtiSyntax,
) -> Option<&generated::SimpleSumtiSyntax> {
    if sumti.vuho_attachment.is_some() || sumti.base_sumti.grouped_tail.is_some() {
        return None;
    }
    let afterthought = sumti.base_sumti.leading_sumti.as_ref();
    if !afterthought.continuations.is_empty() || afterthought.leading_sumti.bound_tail.is_some() {
        return None;
    }
    let generated::SumtiForethoughtSyntax::SimpleSumti(simple) =
        afterthought.leading_sumti.leading_sumti.as_ref()
    else {
        return None;
    };
    Some(simple)
}

#[requires(true)]
#[ensures(true)]
fn generated_koha_assignable_cmavo_from_relative_sumti(
    sumti: &generated::NormalTermSyntax,
) -> Option<Cmavo> {
    let cmavo = match GeneratedAssociationPayloadRef::from_payload(sumti)? {
        GeneratedAssociationPayloadRef::Plain(sumti) => {
            generated_argument_koha_cmavo_with_subscript(&sumti.0)?.0
        }
        payload @ (GeneratedAssociationPayloadRef::Tagged(_)
        | GeneratedAssociationPayloadRef::PlaceTagged(_)) => {
            let generated::TaggedOrElidedSumtiSyntax::Sumti(sumti) =
                payload.tagged_sumti()?.as_ref()
            else {
                return None;
            };
            generated_argument_koha_cmavo_with_subscript(sumti)?.0
        }
        GeneratedAssociationPayloadRef::NaKu => return None,
    };
    is_assignable_koha(cmavo).then_some(cmavo)
}

#[requires(true)]
#[ensures(true)]
fn generated_argument_koha_cmavo_from_index(
    index: &GeneratedSyntaxIndex<'_>,
    sumti: SumtiNodeId,
) -> Option<Cmavo> {
    indexed_koha(index, sumti).filter(|cmavo| is_assignable_koha(*cmavo))
}

#[requires(true)]
#[ensures(true)]
fn indexed_koha(index: &GeneratedSyntaxIndex<'_>, sumti: SumtiNodeId) -> Option<Cmavo> {
    let (cmavo, _subscript) = match index.node(sumti.0)? {
        GeneratedSyntaxNodeRef::SumtiSyntax(sumti) => {
            generated_argument_koha_cmavo_with_subscript(sumti)
        }
        GeneratedSyntaxNodeRef::SimpleSumtiSyntax(sumti) => {
            generated_simple_sumti_koha_cmavo_with_subscript(sumti)
        }
        _ => None,
    }?;
    Some(cmavo)
}

#[requires(true)]
#[ensures(true)]
fn generated_relation_pro_bridi_cmavo(selbri: &generated::SelbriSyntax) -> Option<Cmavo> {
    let token = generated_relation_first_token(selbri)?;
    let cmavo = token.cmavo()?;
    matches!(cmavo, Cmavo::Buha | Cmavo::Buhe | Cmavo::Buhi).then_some(cmavo)
}

#[requires(true)]
#[ensures(true)]
fn generated_relation_first_token(selbri: &generated::SelbriSyntax) -> Option<&Token> {
    match selbri {
        generated::SelbriSyntax::TaggedSelbri(selbri) => {
            generated_untagged_relation_first_token(&selbri.inner_selbri)
        }
        generated::SelbriSyntax::UntaggedSelbri(selbri) => {
            generated_untagged_relation_first_token(selbri)
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_untagged_relation_first_token(
    selbri: &generated::UntaggedSelbriSyntax,
) -> Option<&Token> {
    match selbri {
        generated::UntaggedSelbriSyntax::CoSelbri(selbri) => {
            generated_tanru_selbri_first_token(&selbri.leading_selbri)
        }
        generated::UntaggedSelbriSyntax::NegatedSelbri(selbri) => {
            generated_relation_first_token(&selbri.inner_selbri)
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_connected_selbri_first_token(
    selbri: &generated::ConnectedSelbriSyntax,
) -> Option<&Token> {
    generated_bound_selbri_first_token(&selbri.leading_selbri)
}

#[requires(true)]
#[ensures(true)]
fn generated_tanru_selbri_first_token(selbri: &generated::TanruSelbriSyntax) -> Option<&Token> {
    generated_connected_selbri_first_token(&selbri.first_selbri)
}

#[requires(true)]
#[ensures(true)]
fn generated_bound_selbri_first_token(selbri: &generated::BoundSelbriSyntax) -> Option<&Token> {
    generated_plain_bo_selbri_first_token(&selbri.leading_selbri)
}

#[requires(true)]
#[ensures(true)]
fn generated_plain_bo_selbri_first_token(
    selbri: &generated::PlainBoSelbriSyntax,
) -> Option<&Token> {
    match selbri {
        generated::PlainBoSelbriSyntax::PlainBoTanruUnit(unit) => {
            generated_tanru_unit_first_token(&unit.leading_unit)
        }
        generated::PlainBoSelbriSyntax::ExpRelativeTanruUnit(unit) => {
            generated_tanru_unit_first_token(&unit.leading_unit)
        }
        generated::PlainBoSelbriSyntax::ForethoughtSelbriConnection(_) => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_tanru_unit_first_token(unit: &generated::TanruUnitSyntax) -> Option<&Token> {
    generated_tanru_unit_atom_first_token(&unit.base.base)
}

#[requires(true)]
#[ensures(true)]
fn generated_tanru_unit_atom_first_token(unit: &generated::TanruUnitAtomSyntax) -> Option<&Token> {
    generated_tanru_unit_atom_base_first_token(&unit.base)
}

#[requires(true)]
#[ensures(true)]
fn generated_tanru_unit_atom_for_cei_first_token(
    unit: &generated::TanruUnitAtomForCeiSyntax,
) -> Option<&Token> {
    generated_tanru_unit_atom_base_for_cei_first_token(&unit.base)
}

#[requires(true)]
#[ensures(true)]
fn generated_tanru_unit_atom_base_first_token(
    unit: &generated::TanruUnitAtomBaseSyntax,
) -> Option<&Token> {
    match unit {
        generated::TanruUnitAtomBaseSyntax::WordTanruUnit(unit) => Some(&unit.0.value),
        generated::TanruUnitAtomBaseSyntax::GohaWordTanruUnit(unit) => Some(&unit.0.value),
        generated::TanruUnitAtomBaseSyntax::ProBridiTanruUnit(unit) => Some(&unit.goha.value),
        generated::TanruUnitAtomBaseSyntax::ScalarNegatedTanruUnit(unit) => {
            generated_tanru_unit_atom_base_first_token(&unit.inner_unit.base)
        }
        generated::TanruUnitAtomBaseSyntax::GroupedTanruUnit(unit) => {
            generated_tanru_selbri_first_token(&unit.selbri)
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_tanru_unit_atom_base_for_cei_first_token(
    unit: &generated::TanruUnitAtomBaseForCeiSyntax,
) -> Option<&Token> {
    match unit {
        generated::TanruUnitAtomBaseForCeiSyntax::WordTanruUnit(unit) => Some(&unit.0.value),
        generated::TanruUnitAtomBaseForCeiSyntax::GohaWordTanruUnit(unit) => Some(&unit.0.value),
        generated::TanruUnitAtomBaseForCeiSyntax::ProBridiTanruUnit(unit) => Some(&unit.goha.value),
        generated::TanruUnitAtomBaseForCeiSyntax::ScalarNegatedTanruUnit(unit) => {
            generated_tanru_unit_atom_base_first_token(&unit.inner_unit.base)
        }
        generated::TanruUnitAtomBaseForCeiSyntax::GroupedTanruUnit(unit) => {
            generated_tanru_selbri_first_token(&unit.selbri)
        }
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_relation_unit_assignment_label(
    unit: &generated::LinkedTanruUnitForCeiSyntax,
) -> Option<CeiLabel> {
    generated_tanru_unit_atom_for_cei_first_token(&unit.base).and_then(|token| {
        CeiLabel::from_broda_word_like(token.core_word())
            .or_else(|| CeiLabel::from_buha_cmavo(token.cmavo()?))
    })
}

#[requires(true)]
#[ensures(true)]
fn convert_slot(slot: PlaceSlot, converted_place: NonZeroU8) -> PlaceSlot {
    match slot {
        PlaceSlot::Numbered(place) if place.get() == 1 => numbered_slot(converted_place),
        PlaceSlot::Numbered(place) if place == converted_place => {
            numbered_slot(NonZeroU8::new(1).expect("literal is non-zero"))
        }
        _ => slot,
    }
}

#[requires(true)]
#[ensures(true)]
fn koha_records_self_mention(cmavo: Cmavo) -> bool {
    matches!(
        cmavo,
        Cmavo::Da
            | Cmavo::De
            | Cmavo::Di
            | Cmavo::Do
            | Cmavo::Mi
            | Cmavo::Ta
            | Cmavo::Ti
            | Cmavo::Tu
    )
}

#[requires(true)]
#[ensures(ret == matches!(cmavo, Cmavo::Ri | Cmavo::Da | Cmavo::De | Cmavo::Di | Cmavo::Ta | Cmavo::Ti | Cmavo::Tu))]
fn koha_mention_available_to_ri(cmavo: Cmavo) -> bool {
    matches!(
        cmavo,
        Cmavo::Ri | Cmavo::Da | Cmavo::De | Cmavo::Di | Cmavo::Ta | Cmavo::Ti | Cmavo::Tu
    )
}

#[requires(true)]
#[ensures(ret.is_none_or(|digit| digit <= 9))]
fn cmavo_digit(cmavo: Option<Cmavo>) -> Option<usize> {
    match cmavo {
        Some(Cmavo::No) => Some(0),
        Some(Cmavo::Pa) => Some(1),
        Some(Cmavo::Re) => Some(2),
        Some(Cmavo::Ci) => Some(3),
        Some(Cmavo::Vo) => Some(4),
        Some(Cmavo::Mu) => Some(5),
        Some(Cmavo::Xa) => Some(6),
        Some(Cmavo::Ze) => Some(7),
        Some(Cmavo::Bi) => Some(8),
        Some(Cmavo::So) => Some(9),
        _ => None,
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|letter| !letter.is_empty()))]
fn token_base_letter(word: &Token) -> Option<String> {
    word_like_base_letter(word.as_ref().core_word())
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|letter| !letter.is_empty()))]
fn word_like_base_letter(word_like: &WordLike) -> Option<String> {
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => word_phoneme_base_letter(word),
        data!(WordLike::LerfuWord { base, .. }) => word_like_base_letter(base),
        _ => None,
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|letter| !letter.is_empty()))]
fn word_phoneme_base_letter(word: &Word) -> Option<String> {
    let text = word.canonical_phonemes();
    text.chars()
        .find(|character| character.is_alphabetic())
        .map(|character| character.to_string())
}

#[requires(true)]
#[ensures(true)]
fn cmavo_is_relative_phrase_marker(cmavo: Cmavo) -> bool {
    matches!(
        cmavo,
        Cmavo::Pe | Cmavo::Po | Cmavo::Pohe | Cmavo::Pohu | Cmavo::Ne | Cmavo::Nohu
    )
}

#[requires(true)]
#[ensures(true)]
fn is_assignable_koha(cmavo: Cmavo) -> bool {
    matches!(
        cmavo,
        Cmavo::Koha
            | Cmavo::Kohe
            | Cmavo::Kohi
            | Cmavo::Koho
            | Cmavo::Kohu
            | Cmavo::Foha
            | Cmavo::Fohe
            | Cmavo::Fohi
            | Cmavo::Foho
            | Cmavo::Fohu
    )
}

#[requires(true)]
#[ensures(true)]
fn voha_slot(cmavo: Cmavo) -> Option<PlaceSlot> {
    match cmavo {
        Cmavo::Voha => PlaceSlot::numbered(1),
        Cmavo::Vohe => PlaceSlot::numbered(2),
        Cmavo::Vohi => PlaceSlot::numbered(3),
        Cmavo::Voho => PlaceSlot::numbered(4),
        Cmavo::Vohu => PlaceSlot::numbered(5),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[allow(unused_imports)]
    use bityzba::{ensures, invariant, requires};
    use jbotci_morphology::segment_words_with_modifiers;
    use jbotci_syntax::{ParseOptions, parse_syntax_tree_generated_model_with_source_and_options};

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn closed_list_ranks_follow_cll_658() {
        let n = |i| NonZeroU8::new(i).unwrap();
        let row = |linked| {
            advance_place(
                PlacePosition::empty(NextPlace::SECOND),
                PlaceSlot::numbered(linked),
            )
            .unwrap()
            .position
            .filled
        };
        let map = |mask: &[u64; 4], rank| clear_place(mask, n(1), n(rank)).unwrap().get();
        let be_ta = row(2);
        // Outer fe, fi, ordinary terms, vo'e and fi in a second list
        // all count on this row. The head of zdani be mi still takes x1.
        assert_eq!([1, 2, 3, 4].map(|r| map(&be_ta, r)), [1, 3, 4, 5]);
        let se = |i| {
            convert_slot(numbered_slot(n(i)), n(2))
                .numbered_index()
                .unwrap()
        };
        // se ke klama be ta ke'e swaps the exposed places.
        assert_eq!([1, 2].map(|r| map(&be_ta, se(r))), [3, 1]);
        // lo se citka be mi links the converted x2. lo citka be fa mi
        // selects the same food. A modifier's links leave the head alone.
        assert_eq!(se(2), 1);
        assert_eq!(se(map(&be_ta, 1)), 2);
        assert_eq!(map(&row(1), 1), 2);
        assert_eq!(map(&[0; 4], 1), 1);
        assert_eq!(map(&be_ta, map(&row(3), 3)), 5);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ranks_are_strictly_increasing_across_mask_words() {
        let mut position = PlacePosition::empty(NextPlace::FIRST);
        for p in [1, 63, 64, 65, 127, 128, 191, 192, 254, 255] {
            position = advance_place(position, PlaceSlot::numbered(p))
                .unwrap()
                .position;
        }
        let places = (1..=u8::MAX).filter_map(NonZeroU8::new);
        let mut expected = places.clone().filter(|p| !position.contains(*p));
        for rank in places {
            assert_eq!(
                clear_place(&position.filled, NonZeroU8::MIN, rank),
                expected.next()
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn place_transitions_preserve_order_and_holes() {
        let start = PlacePosition::empty(NextPlace::FIRST);
        let first = PlaceSlot::numbered(1);
        let third = PlaceSlot::numbered(3);
        let step = |p, slot| advance_place(p, slot).unwrap().position;
        let backward = step(step(start, third), first);
        let forward = step(step(start, first), third);
        assert_eq!(backward.filled, forward.filled);
        assert_eq!(backward.next, NextPlace::SECOND);
        assert_eq!(
            forward.next,
            NextPlace::Numbered(NonZeroU8::new(4).unwrap())
        );
        assert_eq!(
            advance_place(step(backward, None), None).unwrap().slot,
            PlaceSlot::numbered(4).unwrap()
        );
        assert_eq!(step(backward, first), backward);
        for slot in [modal_slot(None), PlaceSlot::Fai] {
            assert_eq!(step(backward, Some(slot)), backward);
        }
        let question = step(backward, Some(PlaceSlot::PlaceQuestion));
        assert_eq!(question.filled, backward.filled);
        assert_eq!(
            question.next,
            NextPlace::Numbered(NonZeroU8::new(3).unwrap())
        );
        let end = step(start, PlaceSlot::numbered(u8::MAX));
        assert!(advance_place(end, None).is_none());
        assert_eq!(step(end, first).next, NextPlace::SECOND);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn numbered_place_boundary_probes_finish_within_the_deadline() {
        const CHILD_FLAG: &str = "JBOTCI_TEST_PLACE_BOUNDARY_CHILD";
        const PROBE_PASSED: i32 = 42;
        if std::env::var(CHILD_FLAG).as_deref() == Ok("1") {
            probe_place_cursor_boundary();
            probe_public_place_analysis_boundary();
            std::process::exit(PROBE_PASSED);
        }

        // A broken progression loop must not hang the workspace test process.
        // The child runs both probes in this process and then exits.
        // There is no grandchild, so the stop signals this one process.
        // The test proves the probes finish within 30 seconds.
        let mut probe = jbotci_test_helpers::stub_io::StopOnceChild::new(
            std::process::Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "references::tests::numbered_place_boundary_probes_finish_within_the_deadline",
                    "--nocapture",
                ])
                .env(CHILD_FLAG, "1")
                .stdin(std::process::Stdio::null())
                .spawn()
                .expect("start the place-boundary probe"),
        );
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(30);
        // A signal can interrupt try_wait.
        // The clock is read after that call returns.
        // That pass uses the same deadline as a running child.
        // Any other error fails this test.
        let status = loop {
            let poll = probe.poll();
            let now = std::time::Instant::now();
            match jbotci_interrupt::wait_step(poll, now, deadline).into_data() {
                jbotci_interrupt::WaitStepData::Finished(status) => break status,
                jbotci_interrupt::WaitStepData::Continue { pause } => std::thread::sleep(pause),
                jbotci_interrupt::WaitStepData::TimedOut => match probe.stop_and_wait() {
                    Some(error) => panic!(
                        "The place-boundary probe did not finish within 30 seconds. The stop failed: {error}"
                    ),
                    None => {
                        panic!("The place-boundary probe did not finish within 30 seconds.")
                    }
                },
                jbotci_interrupt::WaitStepData::TimedOutAfterExit => {
                    // The late poll already collected the child.
                    panic!("The place-boundary probe did not finish within 30 seconds.")
                }
                jbotci_interrupt::WaitStepData::Failed(poll_error) => {
                    // Drop waits without signaling a possibly reused PID.
                    panic!("the place-boundary probe status failed: {poll_error}")
                }
            }
        };
        // An empty test filter exits zero. Require proof that both probes ran.
        assert_eq!(
            status.code(),
            Some(PROBE_PASSED),
            "place-boundary probe failed: {status}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn probe_place_cursor_boundary() {
        let frame = SelbriPlaceFrameId(7);
        let maximum = NonZeroU8::MAX;
        let below = NonZeroU8::new(u8::MAX - 1).unwrap();
        let exhausted = ReferenceAnalysisError::NumberedPlaceExhausted { frame };
        let mut cursor = PlaceCursor::new_at(frame, NextPlace::Numbered(below));
        assert_eq!(cursor.advance(None), Ok(numbered_slot(below)));
        assert_eq!(cursor.advance(None), Ok(numbered_slot(maximum)));
        assert_eq!(cursor.advance(None), Err(exhausted.clone()));
        cursor.ensure_next_place_at_least(NextPlace::SECOND);
        assert_eq!(cursor.position.next, NextPlace::Exhausted);

        // An explicit FA can restart the cursor even after exhaustion.
        assert_eq!(
            cursor.advance(Some(numbered_slot(below))),
            Ok(numbered_slot(below))
        );
        assert_eq!(cursor.advance(None), Err(exhausted.clone()));
        assert_eq!(
            cursor.advance(Some(numbered_slot(NonZeroU8::MIN))),
            Ok(numbered_slot(NonZeroU8::MIN))
        );
        assert_eq!(
            cursor.advance(None),
            Ok(numbered_slot(NonZeroU8::new(2).unwrap()))
        );

        // Exercise the selection loop with an occupied maximum that is not normalized yet.
        let mut cursor = PlaceCursor::new_at(frame, NextPlace::Numbered(maximum));
        cursor.advance(Some(numbered_slot(maximum))).unwrap();
        cursor.position = cursor
            .position
            .with_data(data! { next: NextPlace::Numbered(maximum) });
        assert_eq!(cursor.advance(None), Err(exhausted));
    }

    #[requires(true)]
    #[ensures(true)]
    fn probe_public_place_analysis_boundary() {
        for count in [u8::MAX - 1, u8::MAX] {
            let source = format!("mi klama{}", " mi".repeat(usize::from(count) - 1));
            let syntax = parse_generated_syntax(&source);
            let analysis = GeneratedReferenceAnalysis::analyze(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .unwrap();
            assert_eq!(
                analysis
                    .place_analysis
                    .assignments()
                    .iter()
                    .filter_map(|assignment| assignment.slot.numbered_index())
                    .max(),
                Some(count)
            );
        }

        let source = format!("mi klama{}", " mi".repeat(usize::from(u8::MAX)));
        assert_public_place_exhaustion(&source);

        // Common leading terms carry their next position into connected branches.
        let source = format!(
            "{} cu klama gi'e cadzu do",
            "mi ".repeat(usize::from(u8::MAX))
        );
        assert_public_place_exhaustion(&source);

        // Explicit FA can repeat an occupied place after the cursor is exhausted.
        let source = format!("{} cu klama fa do", "mi ".repeat(usize::from(u8::MAX)));
        let syntax = parse_generated_syntax(&source);
        GeneratedReferenceAnalysis::analyze(
            &syntax,
            Default::default(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .unwrap();

        // BE starts at x2. Its 254 arguments fill x2 through x255.
        let linked = format!(
            "mi klama be mi{} be'o",
            " bei mi".repeat(usize::from(u8::MAX) - 2)
        );
        let syntax = parse_generated_syntax(&linked);
        GeneratedReferenceAnalysis::analyze(
            &syntax,
            Default::default(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .unwrap();
        assert_public_place_exhaustion(&format!("{linked} do"));
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn assert_public_place_exhaustion(source: &str) {
        let syntax = parse_generated_syntax(source);
        let error = analyze_generated_references(
            &syntax,
            Default::default(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .unwrap_err();
        let ReferenceAnalysisError::NumberedPlaceExhausted { frame } = &error else {
            panic!("expected a numbered-place capacity error, got {error}");
        };
        assert_ne!(*frame, SelbriPlaceFrameId(usize::MAX));
        assert!(error.to_string().contains("after place 255"));
    }

    #[requires(true)]
    #[ensures(true)]
    fn run_reference_test(test: impl FnOnce()) {
        test();
    }

    #[requires(true)]
    #[ensures(true)]
    fn parse_generated_syntax(input: &str) -> Box<GeneratedTextSyntax> {
        let words = segment_words_with_modifiers(input).expect("morphology succeeds");
        parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            input,
            &ParseOptions::default(),
        )
        .expect("generated syntax succeeds")
    }

    #[requires(true)]
    #[ensures(ret.offset == offset && ret.length == length)]
    fn span_key(offset: usize, length: usize) -> FixtureSpanKey {
        FixtureSpanKey { offset, length }
    }

    #[requires(!needle.is_empty())]
    #[ensures(ret.length == needle.len())]
    fn nth_span_key(input: &str, needle: &str, occurrence: usize) -> FixtureSpanKey {
        let offset = input
            .match_indices(needle)
            .nth(occurrence)
            .map(|(offset, _)| offset)
            .expect("test input contains requested occurrence");
        span_key(offset, needle.len())
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_resolved_node(target: &FixtureReferenceTarget, expected: FixtureSpanKey) {
        assert!(
            matches!(target, FixtureReferenceTarget::ResolvedNode { node } if *node == expected),
            "expected resolved target {expected:?}, got {target:?}"
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_unresolved(target: &FixtureReferenceTarget) {
        assert!(
            matches!(target, FixtureReferenceTarget::Unresolved { .. }),
            "expected unresolved target, got {target:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fixture_span_key_from_syntax_span_rejects_zero_width_spans() {
        let zero_width = new!(SyntaxSpanKey {
            source_id: None,
            byte_start: 4,
            byte_end: 4,
            char_start: 4,
            char_end: 4,
        });
        let normal = new!(SyntaxSpanKey {
            source_id: None,
            byte_start: 4,
            byte_end: 9,
            char_start: 4,
            char_end: 9,
        });

        assert_eq!(fixture_span_key_from_syntax_span(&zero_width), None);
        assert_eq!(
            fixture_span_key_from_syntax_span(&normal),
            Some(span_key(4, 5))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_syntax_index_records_root_and_ordered_spans() {
        run_reference_test(|| {
            let syntax = parse_generated_syntax("mi tavla do");
            let index =
                GeneratedSyntaxIndex::new(&syntax, &jbotci_interrupt::CancellationToken::never())
                    .expect("generated index succeeds");
            assert!(index.node_count() > 0);
            let root = index
                .metadata(index.root().0)
                .expect("root metadata is present");
            assert_eq!(
                root.first_source_span
                    .as_ref()
                    .map(|span| (span.byte_start, span.byte_end)),
                Some((0, 2))
            );
            assert_eq!(
                root.last_source_span
                    .as_ref()
                    .map(|span| (span.byte_start, span.byte_end)),
                Some((9, 11))
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_reference_projection_records_basic_places() {
        run_reference_test(|| {
            let syntax = parse_generated_syntax("mi klama do");
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("reference analysis succeeds");
            let projection = analysis.fixture_projection();

            assert!(!projection.frames.is_empty());
            assert!(projection.assignments.iter().any(|assignment| {
                assignment.sumti == span_key(0, 2)
                    && matches!(assignment.slot, FixturePlaceSlot::Numbered { place: 1 })
            }));
            assert!(projection.assignments.iter().any(|assignment| {
                assignment.sumti == span_key(9, 2)
                    && matches!(assignment.slot, FixturePlaceSlot::Numbered { place: 2 })
            }));
        });
    }

    #[requires(true)]
    #[ensures(true)]
    fn reflexives(input: &str, reserved: bool) -> Vec<String> {
        let syntax = parse_generated_syntax(input);
        let features = if reserved {
            jbotci_dialect::DialectFeatureSet::from_features(
                &jbotci_dialect::parse_dialect_definition("(be-keeps-place-numbers)")
                    .unwrap()
                    .features,
            )
        } else {
            Default::default()
        };
        let p = GeneratedReferenceAnalysis::analyze(&syntax, features, &CancellationToken::never())
            .unwrap()
            .fixture_projection();
        p.references
            .iter()
            .filter(|e| e.kind == ReferenceKind::VohaSeries)
            .map(|e| match &e.target {
                FixtureReferenceTarget::ResolvedNode { node } => {
                    input[node.offset..node.offset + node.length].to_owned()
                }
                FixtureReferenceTarget::Unresolved { reason } => reason.clone(),
                other => panic!("{input}: {other:?}"),
            })
            .collect()
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn soi_visits_follow_the_source_once() {
        for input in [
            "soi vo'a vo'e mi tavla do vau soi vo'e vo'a",
            "mi cu soi vo'a vo'e se'u tavla soi vo'e vo'a se'u do",
        ] {
            assert_eq!(
                reflexives(input, false),
                ["mi", "do", "do", "mi"],
                "{input}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn remarks_and_quotes_keep_their_own_names_and_mentions() {
        for (input, word, expected) in [
            (
                "lo gerku cu klama .i to lo mlatu cu klama toi ri tavla",
                "ri",
                "lo gerku",
            ),
            (
                "lo gerku cu klama .i sei lo mlatu cu klama se'u ri tavla",
                "ri",
                "lo gerku",
            ),
            (
                "ko'a goi le gerku cu klama .i to ko'a goi le mlatu cu klama toi ko'a tavla",
                "ko'a",
                "le gerku",
            ),
            (
                "ko'a goi le gerku cu klama .i to ko'a tavla toi mi cadzu",
                "ko'a",
                "le gerku",
            ),
            (
                "ko'a goi le gerku cu klama .i mi cusku lu ko'a tavla li'u",
                "ko'a",
                "",
            ),
            (
                "mi cusku lu lo gerku cu klama .i mi cusku lu ri tavla li'u li'u",
                "ri",
                "",
            ),
            (
                "mi cusku lu lo gerku cu klama li'u .i do cusku lu ri tavla li'u",
                "ri",
                "lo gerku",
            ),
        ] {
            let p = places_for(input);
            let source = input.rfind(word).unwrap();
            let target = p.references.iter().find_map(|edge| match &edge.target {
                FixtureReferenceTarget::ResolvedNode { node }
                    if edge.source.offset == source
                        && matches!(edge.kind, ReferenceKind::Koha | ReferenceKind::Ri) =>
                {
                    Some(&input[node.offset..node.offset + node.length])
                }
                _ => None,
            });
            assert_eq!(target.unwrap_or(""), expected, "{input}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reflexives_start_fresh_at_each_quote_depth() {
        for input in [
            "mi cusku lu do djica lo nu ti prami vo'a li'u",
            "lu do djica lo nu ti prami vo'a li'u",
        ] {
            assert_eq!(reflexives(input, false), ["do"], "{input}");
        }
        assert_eq!(
            reflexives("mi cusku lu do cusku lu ti prami vo'a li'u li'u", false),
            ["ti"]
        );
        assert_eq!(
            reflexives("mi cusku lu do tavla vo'a li'u vo'a", false),
            ["do", "mi"]
        );
        assert_eq!(
            reflexives("mi cusku lu do cusku lu vo'a li'u vo'a li'u vo'a", false),
            ["no outer bridi", "do", "mi"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reflexives_in_leading_soi_wait_for_their_own_sentence() {
        assert_eq!(
            reflexives("soi vo'e vo'i mi bajykla ti ta", false),
            ["ti", "ta"]
        );
        assert_eq!(
            reflexives("mi klama ti .i soi vo'e vo'i do bajykla ta tu", false),
            ["ta", "tu"]
        );
        assert_eq!(reflexives("mi bajykla ti soi vo'i se'u ta", false), ["ta"]);
        assert_eq!(
            reflexives("soi vo'e vo'i mi .i do bajykla ta tu", false),
            ["no outer bridi", "no outer bridi"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reflexives_belong_to_the_sentence() {
        for (input, target) in [
            (
                "la .alis. cu djica lo nu la .bob. cu prami vo'a",
                "la .alis",
            ),
            ("la .alis. djuno lo du'u la .bob. prami vo'a", "la .alis"),
            ("mi viska lo mlatu poi terpa vo'a", "mi"),
            ("mi viska lo mlatu poi se terpa vo'a", "mi"),
            ("mi viska lo se klama be vo'a", "mi"),
            ("le se klama be vo'a", "no outer bridi"),
            ("lo nu do prami vo'a", "no outer bridi"),
            ("mi klama ti .i do tavla vo'a", "do"),
        ] {
            assert_eq!(reflexives(input, false), [target], "{input}");
        }
        assert_eq!(
            reflexives("mi klama vo'a .ije do tavla vo'a", false),
            ["mi", "do"]
        );
        assert!(reflexives("ge mi klama ti gi do tavla vo'a", false).is_empty());
        for (v, target) in [
            ("vo'a", "mi"),
            ("vo'e", "do"),
            ("vo'i", "ti"),
            ("vo'o", "ta"),
            ("vo'u", "tu"),
        ] {
            let input = format!("mi klama do ti ta tu bau lo nu ko'a prami {v}");
            assert_eq!(reflexives(&input, false), [target], "{input}");
        }
        for input in [
            "mi klama sei vo'a prami se'u ti",
            "mi klama to do tavla vo'a toi",
        ] {
            assert!(
                reflexives(input, false)
                    .iter()
                    .all(|v| v == "parenthetical bridi"),
                "{input}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reflexives_compare_written_sites_across_arms() {
        for (input, expected) in [
            ("mi klama be ti be'o gi'e tavla ta vau vo'e", "ta"),
            ("mi klama ti pe'e ja zi'o ko'a vo'e", "ti"),
            ("mi ge klama ti gi tavla ta vau vo'a", "mi"),
            ("mi prami vo'a gi'e klama ta", "mi"),
            ("mi pe'e ja do cu tavla ti vo'e", "ti"),
        ] {
            assert_eq!(reflexives(input, false), [expected], "{input}");
        }
        for input in [
            "mi ce'e bau la .lojban. pe'e joi do ce'e bau la .gliban. casnu vo'a",
            "mi klama ti gi'e tavla ta vau vo'e",
            "mi klama ti gi'e tavla ti vau vo'e",
            "mi klama fi ta gi'e tavla ti vau vo'e",
            "mi pe'e ja do cu tavla ti vo'a",
            "mi pe'e ja zu'a do cu tavla ta vo'a",
        ] {
            assert!(reflexives(input, false).is_empty(), "{input}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reflexives_exclude_only_the_request_itself() {
        for input in [
            "mi klama vo'e",
            "mi klama fi vo'e",
            "mi klama be ti bei ta be'o vo'i",
            "mi troci co klama ti vo'e",
            "mi klama be ti bei vo'e be'o troci",
            "mi troci be ta be'o co klama ti vo'e",
            "mi klama be ti be'o vo'e",
            "mi klama be ti be'o troci vo'e",
            "mi klama be nu'i ge ti nu'u gi ta nu'u be'o vo'e",
        ] {
            assert_eq!(
                reflexives(input, false),
                ["place value unspecified"],
                "{input}"
            );
        }
        assert_eq!(
            reflexives("mi klama be vo'e ti", true),
            ["place value unspecified"]
        );
        assert_eq!(reflexives("mi klama zi'o vo'e", false), ["place deleted"]);
        assert_eq!(reflexives("mi klama zo'e vo'e", false), ["zo'e"]);
        assert_eq!(reflexives("mi klama fe ti fe vo'e", false), ["ti"]);
        assert_eq!(reflexives("vo'a", false), ["no outer bridi"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reflexives_use_exposed_ranks() {
        for (input, expected) in [
            ("mi klama ti vo'e", "ti"),
            ("ti se prami mi vo'a", "ti"),
            ("mi se ke klama be ta ke'e ti vo'e", "ti"),
            ("mi klama be vo'e ti", "ti"),
            ("mi klama be ta be'o je cadzu ti vo'e", "ti"),
            ("mi klama zu'a nu'i do nu'u ti vo'e", "ti"),
            ("mi klama be ta ti .i do go'i fi vo'e", "ti"),
        ] {
            assert_eq!(reflexives(input, false), [expected], "{input}");
        }
        for se in ["se", "te", "ve", "xe"] {
            assert_eq!(reflexives(&format!("mi {se} klama do vo'a"), false), ["mi"]);
            for (pair, expected) in [
                ("vo'a vo'e", ["ti", "mi"]),
                ("vo'e vo'i", ["mi", "do"]),
                ("vo'o vo'u", ["ta", "tu soi vo'o vo'u"]),
            ] {
                assert_eq!(
                    reflexives(&format!("ti {se} klama mi do ta tu soi {pair}"), false),
                    expected
                );
            }
        }
        for reserved in [false, true] {
            assert_eq!(
                reflexives("mi klama be ta ti vo'e", reserved),
                [if reserved { "ta" } else { "ti" }]
            );
            assert_eq!(
                reflexives("mi se ke klama be ta ke'e ti vo'e", reserved),
                [if reserved { "mi" } else { "ti" }]
            );
        }
        for pro in ["go'e", "go'i xi re"] {
            let input = format!("mi klama be ta ti .i do go'i .i tu {pro} ko'a");
            assert!(
                places_for(&input)
                    .assignments
                    .iter()
                    .any(|a| a.sumti == nth_span_key(&input, "ko'a", 0)
                        && a.projection.is_some_and(|r| r.place.get() == 3)),
                "{input}"
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn places_for(input: &str) -> ReferenceFixtureProjection {
        let syntax = parse_generated_syntax(input);
        analyze_generated_references(
            &syntax,
            Default::default(),
            &jbotci_interrupt::CancellationToken::never(),
        )
        .unwrap()
        .fixture_projection()
    }

    #[requires(!node.is_empty())]
    #[ensures(true)]
    fn assert_places(
        input: &str,
        projection: &ReferenceFixtureProjection,
        kind: PlaceFrameKind,
        node: &str,
        expected: &[(&str, u8)],
    ) {
        let span = nth_span_key(input, node, 0);
        let frame = projection
            .frames
            .iter()
            .find(|f| f.kind == kind && f.node == span)
            .unwrap_or_else(|| panic!("missing {kind:?} {node} in {input}"));
        let mut actual: Vec<_> = projection
            .assignments
            .iter()
            .filter(|a| a.frame == frame.index)
            .map(|a| {
                (
                    a.sumti.offset,
                    &input[a.sumti.offset..a.sumti.offset + a.sumti.length],
                    &a.slot,
                )
            })
            .collect();
        actual.sort_by_key(|entry| entry.0);
        assert_eq!(actual.len(), expected.len(), "{input} {node} {actual:?}");
        for ((_, text, slot), (word, place)) in actual.into_iter().zip(expected) {
            assert_eq!(text, *word, "{input} {node}");
            assert_eq!(
                *slot,
                FixturePlaceSlot::Numbered { place: *place },
                "{input} {node}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ka_keeps_outer_arguments_out_of_its_body() {
        use PlaceFrameKind::{Abstraction, TanruUnit};
        for (input, ka, outer, inner) in [
            (
                "ko'a ka mi djica ti",
                "ka mi djica ti",
                &[("ko'a", 1)][..],
                "ti",
            ),
            (
                "ti ka mi djica ce'u kei tu",
                "ka mi djica ce'u kei",
                &[("ti", 1), ("tu", 2)][..],
                "ce'u",
            ),
        ] {
            let p = places_for(input);
            assert_places(input, &p, Abstraction, ka, outer);
            assert_places(input, &p, TanruUnit, "djica", &[("mi", 1), (inner, 2)]);
        }
        for (description, ka, outer, inner) in [
            (
                "lo ka ce'u klama kei be do",
                "ka ce'u klama kei",
                &[("do", 2)][..],
                &[("ce'u", 1)][..],
            ),
            (
                "lo ka ce'u klama kei be fa do",
                "ka ce'u klama kei",
                &[("do", 1)][..],
                &[("ce'u", 1)][..],
            ),
            (
                "lo ka ce'u klama be do be'o kei",
                "ka ce'u klama be do be'o kei",
                &[][..],
                &[("ce'u", 1), ("do", 2)][..],
            ),
        ] {
            let input = &format!("mi djica {description}");
            let p = places_for(input);
            assert_places(
                input,
                &p,
                TanruUnit,
                "djica",
                &[("mi", 1), (description, 2)],
            );
            assert_places(input, &p, Abstraction, ka, outer);
            assert_places(input, &p, TanruUnit, "klama", inner);
            let edge = p
                .references
                .iter()
                .find(|e| e.kind == ReferenceKind::Cehu)
                .unwrap();
            assert_resolved_node(&edge.target, nth_span_key(input, ka, 0));
        }
    }

    // CLL §§5.7, 7.5–6, 9.3 and int19h/cll#658.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn saved_rows_close_their_lists_before_a_use() {
        use jbotci_dialect::{DialectFeatureSet, parse_dialect_definition};
        let named = parse_dialect_definition("(be-keeps-place-numbers)").unwrap();
        let reserved = DialectFeatureSet::from_features(&named.features);
        let analyze = |input: &str, features| {
            let syntax = parse_generated_syntax(input);
            GeneratedReferenceAnalysis::analyze(&syntax, features, &CancellationToken::never())
                .unwrap()
                .fixture_projection()
        };
        for features in [DialectFeatureSet::default(), reserved] {
            for input in [
                "fi'o tavla cei broda fe'u mi zo'u lo broda cei brode ku zo'u mi brode",
                "fi'o tavla cei bu'a fe'u mi zo'u lo bu'a cei bu'e ku zo'u mi bu'e",
                "mi tavla .i lo go'i cei broda ku cu broda be ti",
            ] {
                assert!(!analyze(input, features).assignments.is_empty(), "{input}");
            }
        }
        for (input, expected) in [
            (
                "lo dunda be ta be'o cei broda cu broda be mi",
                &[("mi", 3)][..],
            ),
            (
                "lo klama be ta be'o cei bu'a ku cu bu'a be ti be'o tu",
                &[("ti", 3), ("tu", 4)],
            ),
            (
                "lo klama be ta be'o cei broda ku cu broda be fi ti be'o tu",
                &[("ti", 3), ("tu", 4)],
            ),
            (
                "lo klama be ta be'o cei broda ku cu se broda be ti be'o tu",
                &[
                    ("lo klama be ta be'o cei broda ku", 3),
                    ("ti", 1),
                    ("tu", 4),
                ],
            ),
            (
                "lo klama be ta be'o cei broda ku cu melbi gi'e broda be ti be'o",
                &[("ti", 3)],
            ),
            (
                "mi klama be ta .i lo go'i be ti be'o cei broda ku cu broda be tu",
                &[("ti", 3), ("tu", 4)],
            ),
            (
                "lo klama be ta be'o cei broda ku cu broda be fe ti be'o tu",
                &[("ti", 2), ("tu", 3)],
            ),
            ("lo klama be ta be'o cei broda ku cu broda ti", &[("ti", 3)]),
            (
                "lo klama be ta be'o cei broda ku cu broda be ti be'o je tavla tu",
                &[("ti", 3), ("tu", 4)],
            ),
        ] {
            let p = analyze(input, reserved);
            for &(word, rank) in expected {
                let marks: Vec<_> = p
                    .assignments
                    .iter()
                    .filter(|a| a.sumti == nth_span_key(input, word, 0))
                    .filter_map(|a| a.projection.map(|r| r.place.get()))
                    .collect();
                assert_eq!(marks, [rank], "{input}: {word}");
            }
        }
        for input in [
            "mi citka lo plise .i lo go'i be fa do ku melbi",
            "mi citka lo plise .i lo citka be fa do ku melbi",
            "mi citka cei broda lo plise .i lo broda be fa do ku melbi",
            "mi citka cei bu'a lo plise .i lo bu'a be fa do ku melbi",
        ] {
            assert!(
                !analyze(input, reserved)
                    .references
                    .iter()
                    .any(|e| e.kind == ReferenceKind::PlaceSelection),
                "{input}"
            );
        }
    }

    // CLL §5.7 and https://github.com/int19h/cll/issues/658.
    // CLL §§5.7, 7.6, 9.3 and the two readings in int19h/cll#658.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn closed_lists_use_the_dialect_of_the_parse() {
        use jbotci_dialect::{DialectFeatureSet, parse_dialect_definition};
        let named = parse_dialect_definition("(be-keeps-place-numbers)").unwrap();
        assert_eq!(
            named,
            parse_dialect_definition("(+BE-KEEPS-PLACE-NUMBERS)").unwrap()
        );
        for (column, features) in [
            DialectFeatureSet::default(),
            DialectFeatureSet::from_features(&named.features),
        ]
        .into_iter()
        .enumerate()
        {
            for (input, word, expected) in [
                ("mi klama be ta be'o fe ti", "ti", ["klama3", "klama2"]),
                ("mi klama be ta be'o fi ti", "ti", ["klama4", "klama3"]),
                ("mi se ke klama be ta ke'e ti", "mi", ["klama3", "klama1"]),
                ("mi se ke klama be ta ke'e ti", "ti", ["klama1", "klama3"]),
                ("mi klama be ta ti", "ti", ["klama3", "klama3"]),
                ("mi klama be ta ti vo'e", "ti", ["klama3", "klama3"]),
                (
                    "mi ke klama be ta ke'e be fi ti",
                    "ti",
                    ["klama4", "klama3"],
                ),
                (
                    "mi klama be ta bei ti be'o fi tu",
                    "tu",
                    ["klama5", "klama3"],
                ),
                ("lo zdani be mi", "mi", ["zdani2", "zdani2"]),
                ("ti xamgu be do be'o zdani", "do", ["xamgu2", "xamgu2"]),
                ("lo se citka be mi", "mi", ["citka1", "citka1"]),
                ("lo citka be fa mi", "mi", ["citka1", "citka1"]),
                (
                    "mi klama be ta be'o je tavla fe ti",
                    "ti",
                    ["klama3 tavla2", "klama2 tavla2"],
                ),
                (
                    "mi klama be ta be'o je tavla .i do go'i ti",
                    "ti",
                    ["klama3 tavla2", "klama3 tavla2"],
                ),
                ("mi klama be ta .i do go'i ti", "ti", ["klama3", "klama3"]),
                (
                    "mi klama be ta .i do go'i fe ti",
                    "ti",
                    ["klama3", "klama2"],
                ),
                (
                    "mi klama be ta be'o cei broda .i do broda fe ti",
                    "ti",
                    ["klama3", "klama2"],
                ),
                (
                    "mi klama be ta be'o cei bu'a .i do bu'a fe ti",
                    "ti",
                    ["klama3", "klama2"],
                ),
                (
                    "mi jai ke klama be ta ke'e fe ti",
                    "ti",
                    ["klama3", "klama2"],
                ),
                (
                    "mi klama be ta .i do go'i be ti .i mi go'i tu",
                    "tu",
                    ["klama4", "klama4"],
                ),
            ] {
                let syntax = parse_generated_syntax(input);
                let p = GeneratedReferenceAnalysis::analyze(
                    &syntax,
                    features,
                    &CancellationToken::never(),
                )
                .unwrap()
                .fixture_projection();
                let mut marks = Vec::new();
                for a in p
                    .assignments
                    .iter()
                    .filter(|a| a.sumti == nth_span_key(input, word, 0))
                {
                    let mut add = |id: usize, n: u8| {
                        let f = p.frames.iter().find(|f| f.index == id).unwrap();
                        let span = &f.node;
                        marks.push(format!(
                            "{}{n}",
                            &input[span.offset..span.offset + span.length]
                        ));
                    };
                    if let Some(route) = a.projection {
                        add(route.origin.0, route.place.get());
                    } else if let Some(routes) = &a.routes {
                        for route in routes {
                            add(route.origin.0, route.place.get());
                        }
                    } else if p
                        .frames
                        .iter()
                        .any(|f| f.index == a.frame && f.kind == PlaceFrameKind::TanruUnit)
                        && let FixturePlaceSlot::Numbered { place } = a.slot
                    {
                        add(a.frame, place);
                    }
                }
                marks.sort();
                assert_eq!(marks.join(" "), expected[column], "{input} {word} {column}");
            }
            let input = "mi klama be ta ti .i lo se go'i ku melbi";
            let syntax = parse_generated_syntax(input);
            let p =
                GeneratedReferenceAnalysis::analyze(&syntax, features, &CancellationToken::never())
                    .unwrap()
                    .fixture_projection();
            let edge = p
                .references
                .iter()
                .find(|e| e.kind == ReferenceKind::PlaceSelection)
                .unwrap();
            assert_eq!(
                edge.target,
                FixtureReferenceTarget::ResolvedNode {
                    node: nth_span_key(input, ["ti", "ta"][column], 0)
                }
            );
            let syntax = parse_generated_syntax("mi klama be ta be'o fe ti .i lo se go'i ku melbi");
            let p =
                GeneratedReferenceAnalysis::analyze(&syntax, features, &CancellationToken::never())
                    .unwrap()
                    .fixture_projection();
            assert_eq!(
                p.references
                    .iter()
                    .any(|e| e.kind == ReferenceKind::PlaceSelection),
                column == 0
            );
            for (input, expected) in [
                ("lo citka be fa mi", [2, 1]),
                ("lo se citka be mi", [2, 2]),
                ("lo zdani be mi", [1, 1]),
            ] {
                let syntax = parse_generated_syntax(input);
                let analysis = GeneratedReferenceAnalysis::analyze(
                    &syntax,
                    features,
                    &CancellationToken::never(),
                )
                .unwrap();
                let frame = analysis
                    .place_analysis
                    .frames()
                    .iter()
                    .rev()
                    .find(|f| f.selbri.is_some())
                    .unwrap()
                    .id;
                assert_eq!(
                    analysis.implicit_head_number(frame).unwrap(),
                    NonZeroU8::new(expected[column]),
                    "{input}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn linked_places_close_before_the_next_term() {
        use PlaceFrameKind::{Bridi, LinkedUnit, TanruUnit};
        for (input, word, expected) in [
            (
                "mi klama be ta be'o fe ti",
                "klama",
                &[("mi", 1), ("ta", 2), ("ti", 3)][..],
            ),
            (
                "mi klama be ta be'o fi ti",
                "klama",
                &[("mi", 1), ("ta", 2), ("ti", 4)],
            ),
            (
                "mi se ke klama be ta ke'e ti",
                "klama",
                &[("mi", 3), ("ta", 2), ("ti", 1)],
            ),
            (
                "mi klama be ta ti vo'e",
                "klama",
                &[("mi", 1), ("ta", 2), ("ti", 3), ("vo'e", 4)],
            ),
            (
                "mi ke klama be ta ke'e be fi ti",
                "klama",
                &[("mi", 1), ("ta", 2), ("ti", 4)],
            ),
            ("lo citka be fa mi", "citka", &[("mi", 1)]),
            ("lo zdani be mi", "zdani", &[("mi", 2)]),
            ("ti xamgu be do be'o zdani", "xamgu", &[("do", 2)]),
            ("ti xamgu be do be'o zdani", "zdani", &[("ti", 1)]),
            ("lo se citka be mi", "citka", &[("mi", 1)]),
            (
                "mi klama be fi ta ti",
                "klama",
                &[("mi", 1), ("ta", 3), ("ti", 2)],
            ),
            (
                "mi klama be fi ta be'o ti",
                "klama",
                &[("mi", 1), ("ta", 3), ("ti", 2)],
            ),
            (
                "mi na'e ke sutra bo cadzu be fi lo birka je masno klama lo zarci",
                "cadzu",
                &[("mi", 1), ("lo birka je masno klama", 3), ("lo zarci", 2)],
            ),
            (
                "mi klama be fi ta bei do be'o ti",
                "klama",
                &[("mi", 1), ("ta", 3), ("do", 4), ("ti", 2)],
            ),
            (
                "mi klama be fi ta bei fe do be'o ti",
                "klama",
                &[("mi", 1), ("ta", 3), ("do", 2), ("ti", 4)],
            ),
            (
                "mi klama be ta bei fe do be'o ti",
                "klama",
                &[("mi", 1), ("ta", 2), ("do", 2), ("ti", 3)],
            ),
            (
                "mi klama be fo ta be'o fe ti",
                "klama",
                &[("mi", 1), ("ta", 4), ("ti", 2)],
            ),
            (
                "fe ti fa mi cu klama be ta",
                "klama",
                &[("ti", 3), ("mi", 1), ("ta", 2)],
            ),
            ("mi nenri be fa do", "nenri", &[("mi", 2), ("do", 1)]),
        ] {
            assert_places(input, &places_for(input), TanruUnit, word, expected);
        }
        let input = "mi nenri be fa do";
        assert_places(input, &places_for(input), Bridi, input, &[("mi", 1)]);
        let input = "mi ke klama be ta ke'e be fi ti";
        assert_places(
            input,
            &places_for(input),
            LinkedUnit,
            "klama be ta",
            &[("mi", 1), ("ti", 3)],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn linked_json_keeps_exposed_and_dictionary_places() {
        let input = "mi klama be ta be'o fe ti";
        let syntax = parse_generated_syntax(input);
        let analysis = GeneratedReferenceAnalysis::analyze(
            &syntax,
            Default::default(),
            &CancellationToken::never(),
        )
        .unwrap();
        let p: ReferenceFixtureProjection =
            serde_json::from_str(&analysis.fixture_projection_json().unwrap()).unwrap();
        let ti = nth_span_key(input, "ti", 0);
        for (kind, place) in [
            (PlaceFrameKind::TanruUnit, 3),
            (PlaceFrameKind::LinkedUnit, 2),
            (PlaceFrameKind::Bridi, 2),
        ] {
            let frame = p.frames.iter().find(|f| f.kind == kind).unwrap().index;
            let mut assignments = p
                .assignments
                .iter()
                .filter(|a| a.frame == frame && a.sumti == ti);
            assert_eq!(
                assignments.next().unwrap().slot,
                FixturePlaceSlot::Numbered { place }
            );
            assert!(assignments.next().is_none());
            let mut places = p
                .selbri_places
                .iter()
                .filter(|a| a.frame == frame && a.sumti == ti);
            assert_eq!(places.next().unwrap().place, place);
            assert!(places.next().is_none());
        }
    }

    #[requires(!input.is_empty() && !word.is_empty())]
    #[ensures(true)]
    fn assert_implicit_head(input: &str, word: &str, expected: Option<u8>) {
        let syntax = parse_generated_syntax(input);
        let analysis = GeneratedReferenceAnalysis::analyze(
            &syntax,
            Default::default(),
            &CancellationToken::never(),
        )
        .unwrap();
        let frames = analysis.place_analysis.frames();
        let frame = frames.iter().rev().find(|f| f.selbri.is_some()).unwrap().id;
        assert!(frames.iter().any(|f| f.kind == PlaceFrameKind::TanruUnit
            && fixture_span_key_for_generated_node(&analysis.syntax_index, f.node)
                == Some(nth_span_key(input, word, 0))));
        assert_eq!(
            analysis.implicit_head_number(frame).unwrap(),
            expected.map(|n| NonZeroU8::new(n).unwrap()),
            "{input}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn abstraction_heads_respect_the_abstractor() {
        for input in [
            "lo nu mi klama kei be fa do",
            "lo ka ce'u klama kei be fa ti",
            "lo ke ka ce'u klama kei ke'e be fa ti",
            "lo se nu mi klama",
            "lo du'u mi klama kei be fa ti bei do",
        ] {
            assert_implicit_head(input, "klama", None);
        }
        assert_implicit_head("lo ni mi clani kei be fa ti", "clani", Some(2));
        for nu in ["nu", "ka", "mu'e", "za'i"] {
            assert_implicit_head(&format!("lo se {nu} mi klama"), "klama", None);
        }
        for nu in ["ni", "jei", "li'i", "si'o", "du'u", "su'u", "pu'u", "zu'o"] {
            assert_implicit_head(&format!("lo se {nu} mi klama"), "klama", Some(2));
            assert_implicit_head(&format!("lo te {nu} mi klama"), "klama", None);
        }
        assert_implicit_head("lo te nu je ka mi klama", "klama", Some(3));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn implicit_heads_follow_conversion_and_closed_lists() {
        assert_implicit_head("lo citka be fa mi", "citka", Some(2));
        assert_implicit_head("lo zdani be mi", "zdani", Some(1));
        assert_implicit_head("lo se citka be mi", "citka", Some(2));
        for (input, linked, head) in [
            ("lo se ke klama be ta ke'e", 2, 3),
            ("lo te ke klama be ta ke'e", 2, 4),
            ("lo se ke klama be fi ta ke'e", 3, 2),
        ] {
            assert_implicit_head(input, "klama", Some(head));
            assert_places(
                input,
                &places_for(input),
                PlaceFrameKind::TanruUnit,
                "klama",
                &[("ta", linked)],
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_links_close_in_syntax_order() {
        use PlaceFrameKind::{Bridi, TanruUnit};
        for (input, expected) in [
            (
                "mi klama be zi'o ti",
                &[("mi", 1), ("zi'o", 2), ("ti", 3)][..],
            ),
            (
                "mi klama be ce'u be'o fe do",
                &[("mi", 1), ("ce'u", 2), ("do", 3)],
            ),
            ("mi se klama be ta ti", &[("mi", 2), ("ta", 1), ("ti", 3)]),
            (
                "mi se ke klama be fi ta ke'e ti",
                &[("mi", 2), ("ta", 3), ("ti", 1)],
            ),
            (
                "mi se ke klama be ta be'o ke'e do",
                &[("mi", 3), ("ta", 2), ("do", 1)],
            ),
            (
                "mi te ke klama be ta bei ti be'o ke'e do",
                &[("mi", 5), ("ta", 2), ("ti", 3), ("do", 4)],
            ),
            (
                "te ke klama be ta bei ti be'o ke'e do",
                &[("ta", 2), ("ti", 3), ("do", 4)],
            ),
            (
                "mi se te ke klama be ta bei ti be'o ke'e do",
                &[("mi", 4), ("ta", 2), ("ti", 3), ("do", 5)],
            ),
            (
                "mi do cu ke klama be ta be'o ke'e be fi ti be'o ko'a",
                &[("mi", 1), ("do", 3), ("ta", 2), ("ti", 4), ("ko'a", 5)],
            ),
            (
                "mi cu ke ke klama be ta be'o ke'e be ti be'o ke'e be tu be'o ko'a",
                &[("mi", 1), ("ta", 2), ("ti", 3), ("tu", 4), ("ko'a", 5)],
            ),
            (
                "mi cu be tu be'o ke klama be ta be'o ke'e be ti be'o ko'a",
                &[("mi", 1), ("tu", 4), ("ta", 2), ("ti", 3), ("ko'a", 5)],
            ),
        ] {
            assert_places(input, &places_for(input), TanruUnit, "klama", expected);
        }
        let input = "te ke klama be ta bei ti be'o ke'e do";
        assert_places(input, &places_for(input), Bridi, input, &[("do", 2)]);
        let input = "mi se klama be ta ti";
        assert_places(
            input,
            &places_for(input),
            PlaceFrameKind::Converted,
            "se klama",
            &[("mi", 1), ("ta", 2), ("ti", 3)],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn implicit_heads_use_only_declared_dictionary_places() {
        for (word, n) in [
            ("klama", 5),
            ("cadzu", 3),
            ("tavla", 4),
            ("prami", 2),
            ("fasnu", 1),
        ] {
            let entry = jbotci_dictionary_data::english()
                .lookup_word(&LookupKey::from_stored(word))
                .unwrap();
            assert_eq!(declared_arity(entry.definition), Some(n), "{word}");
        }
        assert_eq!(declared_arity(""), None);
        assert_eq!(declared_arity("$x_1$ and $x_3$"), None);
        assert_eq!(declared_arity("$x_1$ and $x_1$"), Some(1));
        for (input, word, linked, head) in [
            (
                "lo ke klama be ta ke'e be fi ti",
                "klama",
                &[("ta", 2), ("ti", 4)][..],
                Some(1),
            ),
            (
                "lo klama be fa mi bei ta",
                "klama",
                &[("mi", 1), ("ta", 2)],
                Some(3),
            ),
            (
                "lo te klama be ta bei mi",
                "klama",
                &[("ta", 2), ("mi", 1)],
                Some(3),
            ),
            ("re klama be ta", "klama", &[("ta", 2)], Some(1)),
            ("coi klama be ta", "klama", &[("ta", 2)], Some(1)),
            ("lo fasnu be fa ta", "fasnu", &[("ta", 1)], None),
            ("lo se ke prami be ta ke'e", "prami", &[("ta", 2)], None),
        ] {
            assert_implicit_head(input, word, head);
            assert_places(
                input,
                &places_for(input),
                PlaceFrameKind::TanruUnit,
                word,
                linked,
            );
        }
        let input = "mi fasnu be fa ta";
        assert_places(
            input,
            &places_for(input),
            PlaceFrameKind::TanruUnit,
            "fasnu",
            &[("mi", 2), ("ta", 1)],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn only_numbered_links_remove_places() {
        for tag in ["fi'a", "fai", "bau"] {
            let input = &format!("mi klama be {tag} ta be'o ti");
            let p = places_for(input);
            let frame = p
                .frames
                .iter()
                .find(|f| f.kind == PlaceFrameKind::TanruUnit)
                .unwrap()
                .index;
            let slot = |word| {
                &p.assignments
                    .iter()
                    .find(|a| a.frame == frame && a.sumti == nth_span_key(input, word, 0))
                    .unwrap()
                    .slot
            };
            assert!(matches!(
                (tag, slot("ta")),
                ("fi'a", FixturePlaceSlot::PlaceQuestion)
                    | ("fai", FixturePlaceSlot::Fai)
                    | ("bau", FixturePlaceSlot::Modal { .. })
            ));
            assert_eq!(*slot("ti"), FixturePlaceSlot::Numbered { place: 2 });
        }
        let input = "mi klama be fa ku be'o ti";
        assert_places(
            input,
            &places_for(input),
            PlaceFrameKind::TanruUnit,
            "klama",
            &[("mi", 2), ("ku", 1), ("ti", 3)],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn jai_moves_the_exposed_first_place_to_fai() {
        // CLL 9.83 applies to the row left by the link.
        for (input, outer, inner) in [
            (
                "mi jai bau ke cusku be fa ta be'o ke'e do",
                &[("mi", 1), ("do", 2)][..],
                &[("ta", 1), ("do", 3)][..],
            ),
            (
                "mi jai bau ke cusku be fa ta be'o ke'e do fai ti",
                &[("mi", 1), ("do", 2)][..],
                &[("ta", 1), ("do", 3), ("ti", 2)][..],
            ),
        ] {
            let p = places_for(input);
            assert_places(input, &p, PlaceFrameKind::TanruUnit, "cusku", inner);
            let frame = p
                .frames
                .iter()
                .find(|f| f.kind == PlaceFrameKind::JaiConverted)
                .unwrap()
                .index;
            let slots = p
                .assignments
                .iter()
                .filter(|a| a.frame == frame)
                .collect::<Vec<_>>();
            assert_eq!(slots.len(), inner.len());
            for &(word, place) in outer {
                assert!(slots.iter().any(|a| a.sumti == nth_span_key(input, word, 0)
                    && a.slot == FixturePlaceSlot::Numbered { place }));
            }
            if slots.len() == 3 {
                assert!(
                    slots.iter().any(|a| a.sumti == nth_span_key(input, "ti", 0)
                        && a.slot == FixturePlaceSlot::Fai)
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn co_counts_trailing_terms_on_the_reduced_modifier() {
        // CLL §5.8, examples 5.78–79.
        use PlaceFrameKind::TanruUnit;
        for (input, head, expected) in [
            (
                "mi troci co klama be ta be'o fi ti",
                "troci",
                [("ta", 2), ("ti", 4)],
            ),
            (
                "mi troci co klama be fa do be'o ti",
                "troci",
                [("do", 1), ("ti", 3)],
            ),
            (
                "mi broda co klama be fi ta be'o do",
                "broda",
                [("ta", 3), ("do", 2)],
            ),
            (
                "mi troci co klama be ta ti",
                "troci",
                [("ta", 2), ("ti", 3)],
            ),
            (
                "mi troci co klama be fo ta be'o fe ti",
                "troci",
                [("ta", 4), ("ti", 2)],
            ),
        ] {
            let p = places_for(input);
            assert_places(input, &p, TanruUnit, head, &[("mi", 1)]);
            assert_places(input, &p, TanruUnit, "klama", &expected);
        }
        let input = "mi prami do gi'e klama be ta co sutra";
        let p = places_for(input);
        assert_places(input, &p, TanruUnit, "prami", &[("mi", 1), ("do", 2)]);
        assert_places(input, &p, TanruUnit, "klama", &[("mi", 1), ("ta", 2)]);
        assert_places(input, &p, TanruUnit, "sutra", &[]);
        // CLL §7.7 deletes the place of zi'o. Closing the list removes it once.
        let input = "mi se pinxe be zi'o ti";
        assert_places(
            input,
            &places_for(input),
            TanruUnit,
            "pinxe",
            &[("mi", 2), ("zi'o", 1), ("ti", 3)],
        );
        let input = "ti klama be fa mi be'o zdani";
        let p = places_for(input);
        assert_places(input, &p, TanruUnit, "zdani", &[("ti", 1)]);
        assert_places(input, &p, TanruUnit, "klama", &[("mi", 1)]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn forethought_exits_and_linked_heads_keep_their_ranks() {
        assert_joined(
            "fi mi fa do cu ge klama ta gi tavla tu vau ko'a",
            "mi:klama3 mi:tavla3 do:klama1 do:tavla1 ta:klama2 tu:tavla2 ko'a:klama4 ko'a:tavla4",
        );
        assert_joined(
            "mi ge klama fi ta gi tavla tu vau do",
            "mi:klama1 mi:tavla1 ta:klama3 tu:tavla2 do:klama4 do:tavla3",
        );
        for input in [
            "mi do cu klama be ta be'o ti gi'e tavla tu",
            "mi do cu klama be ta be'o ti .ije mi do cu tavla tu",
        ] {
            let p = places_for(input);
            assert_places(
                input,
                &p,
                PlaceFrameKind::TanruUnit,
                "klama",
                &[("mi", 1), ("do", 3), ("ta", 2), ("ti", 4)],
            );
            assert_places(
                input,
                &p,
                PlaceFrameKind::TanruUnit,
                "tavla",
                &[("mi", 1), ("do", 2), ("tu", 3)],
            );
            for a in &p.assignments {
                if p.frames[a.frame].kind == PlaceFrameKind::Bridi
                    && &input[a.sumti.offset..a.sumti.offset + a.sumti.length] == "do"
                {
                    assert_eq!(a.slot, FixturePlaceSlot::Numbered { place: 2 });
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn linked_alternatives_keep_each_mask_through_bei_and_reuse() {
        for (input, expected) in [
            (
                "mi klama be nu'i ge ti nu'u gi tu do nu'u bei ko'a be'o ko'e",
                &[
                    ("mi", 1),
                    ("ti", 2),
                    ("tu", 2),
                    ("do", 3),
                    ("ko'a", 3),
                    ("ko'a", 4),
                    ("ko'e", 4),
                    ("ko'e", 5),
                ][..],
            ),
            (
                "mi klama be nu'i ge fi ti nu'u gi fe ta nu'u be'o do",
                &[("mi", 1), ("ti", 3), ("ta", 2), ("do", 2), ("do", 3)],
            ),
            (
                "mi do cu klama be nu'i ge ti nu'u gi tu ta nu'u be'o ko'a",
                &[
                    ("mi", 1),
                    ("do", 3),
                    ("do", 4),
                    ("ti", 2),
                    ("tu", 2),
                    ("ta", 3),
                    ("ko'a", 4),
                    ("ko'a", 5),
                ],
            ),
        ] {
            let p = places_for(input);
            assert_places(input, &p, PlaceFrameKind::TanruUnit, "klama", expected);
            assert!(
                p.assignments
                    .iter()
                    .filter(|a| a.source == AssignmentSource::LinkedSumti)
                    .all(|a| a.term.is_none())
            );
            if input.ends_with(" do") {
                assert_places(
                    input,
                    &p,
                    PlaceFrameKind::Bridi,
                    input,
                    &[("mi", 1), ("do", 2)],
                );
            }
        }
        assert_implicit_head(
            "lo klama be nu'i ge fa ti nu'u gi fe ta nu'u be'o",
            "klama",
            None,
        );
        assert_implicit_head(
            "lo klama be nu'i ge fi ti nu'u gi fe ta nu'u be'o",
            "klama",
            Some(1),
        );
        let input = "mi klama be nu'i ge zu'a ti nu'u gi ta nu'u be'o do .i tu go'i ko'a";
        let p = places_for(input);
        let mut ranks = p
            .assignments
            .iter()
            .filter(|a| a.sumti == nth_span_key(input, "ko'a", 0))
            .filter_map(|a| a.routes.as_ref())
            .flatten()
            .map(|r| r.place.get())
            .collect::<Vec<_>>();
        ranks.sort();
        assert_eq!(ranks, [2, 3]);
        let input = "mi prami be nu'i ge fi ti nu'u gi fe ta nu'u be'o je tavla do";
        let p = places_for(input);
        let valid = p
            .assignments
            .iter()
            .filter(|a| {
                a.frame_node == nth_span_key(input, "prami", 0)
                    && a.sumti == nth_span_key(input, "do", 0)
            })
            .collect::<Vec<_>>();
        assert_eq!(valid.len(), 1);
        assert_eq!(valid[0].slot, FixturePlaceSlot::Numbered { place: 2 });
        let input = "mi klama be nu'i ge ti nu'u gi tu do nu'u be'o ta ko'a";
        let p = places_for(input);
        assert_places(
            input,
            &p,
            PlaceFrameKind::TanruUnit,
            "klama",
            &[
                ("mi", 1),
                ("ti", 2),
                ("tu", 2),
                ("do", 3),
                ("ta", 3),
                ("ta", 4),
                ("ko'a", 4),
                ("ko'a", 5),
            ],
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn tags_govern_only_the_next_termset_in_the_same_list() {
        for (input, expected) in [
            ("mi klama zu'a nu'i do la'u li mu nu'u ti", "1 zu'a la'u 2"),
            ("mi klama zu'a nu'i do nu'u ce'e ti ta", "1 zu'a 2 3"),
            ("mi klama zu'a ku nu'i do nu'u ce'e ti ta", "1 zu'a 2 3 4"),
            (
                "mi klama zu'a nu'i ge do gi ti nu'u ce'e ta tu",
                "1 zu'a zu'a 2 3",
            ),
            ("mi klama zu'a nu'i do nu'u pe'e je ti ta", "1 zu'a 2 2 3"),
            (
                "mi klama zu'a nu'i do nu'u ce'e lo zarci ku pe'e je ri'u nu'i ti nu'u ce'e lo briju ku",
                "1 zu'a 2 ri'u 2",
            ),
            ("mi klama zu'a ce'e nu'i do nu'u ti", "1 zu'a 2 3"),
            ("mi klama be zu'a bei nu'i do nu'u be'o ti", "1 zu'a 2 3"),
            ("mi klama nu'i zu'a nu'u nu'i do nu'u ti", "1 zu'a 2 3"),
            ("mi zu'a nu'i do nu'u ce'e ti cu klama ta", "1 zu'a 2 3"),
            ("mi klama zu'a nu'i la'u li mu nu'u ti", "1 la'u 2"),
            ("mi klama zu'a nu'i do nu'u ti vo'e", "1 zu'a 2 3"),
            ("mi zu'a nu'i do nu'u cu klama ti gi'e tavla ta", "1 zu'a 2"),
            (
                "mi klama zu'a nu'i ge do ti nu'u gi ta tu nu'u ko'a",
                "1 zu'a zu'a zu'a zu'a 2",
            ),
            ("mi klama zu'a nu'i do fi ta nu'u ti", "1 zu'a 3 4"),
            ("mi klama zu'a nu'i do ti nu'u ta", "1 zu'a zu'a 2"),
            ("mi klama zu'a ku nu'i do ti nu'u ta", "1 zu'a 2 3 4"),
            ("pu ku mi klama nu'i do ti nu'u", "pu 1 2 3"),
            ("pu cu klama nu'i do ti nu'u", "pu 2 3"),
            (
                "mi klama be nu'i zu'a nu'i do nu'u ti nu'u bei ta be'o tu",
                "1 zu'a 2 3 4",
            ),
        ] {
            let syntax = parse_generated_syntax(input);
            let analysis = GeneratedReferenceAnalysis::analyze(
                &syntax,
                Default::default(),
                &CancellationToken::never(),
            )
            .unwrap();
            let places = &analysis.place_analysis;
            for word in ["klama", "tavla"].into_iter().filter(|w| input.contains(w)) {
                let frame = places
                    .frames()
                    .iter()
                    .find(|f| {
                        f.kind == PlaceFrameKind::TanruUnit
                            && fixture_span_key_for_generated_node(&analysis.syntax_index, f.node)
                                == Some(nth_span_key(input, word, 0))
                    })
                    .unwrap();
                let mut slots = places
                    .assignments_for_frame(frame.id)
                    .iter()
                    .map(|id| {
                        let a = &places.assignments[id.0];
                        let offset =
                            fixture_span_key_for_generated_node(&analysis.syntax_index, a.sumti.0)
                                .or_else(|| match a.slot {
                                    PlaceSlot::Modal(Some(tag)) => {
                                        fixture_span_key_for_generated_node(
                                            &analysis.syntax_index,
                                            tag,
                                        )
                                    }
                                    _ => None,
                                })
                                .unwrap()
                                .offset;
                        let label =
                            match generated_fixture_place_slot(&analysis.syntax_index, a.slot) {
                                FixturePlaceSlot::Numbered { place } => place.to_string(),
                                FixturePlaceSlot::Modal { tag: Some(t) } => {
                                    input[t.offset..t.offset + t.length].to_owned()
                                }
                                _ => panic!("{input}"),
                            };
                        (offset, label)
                    })
                    .collect::<Vec<_>>();
                slots.sort_by_key(|s| s.0);
                assert_eq!(
                    slots.into_iter().map(|s| s.1).collect::<Vec<_>>().join(" "),
                    expected,
                    "{input} {word}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn forethought_termsets_keep_their_own_widths() {
        use PlaceFrameKind::TanruUnit;
        for (input, expected) in [
            (
                "mi klama nu'i ge lo zarci lo briju nu'u gi lo zdani lo ckule",
                &[
                    ("mi", 1),
                    ("lo zarci", 2),
                    ("lo briju", 3),
                    ("lo zdani", 2),
                    ("lo ckule", 3),
                ][..],
            ),
            (
                "mi klama nu'i ge ti ta nu'u gi tu do nu'u ko'a",
                &[
                    ("mi", 1),
                    ("ti", 2),
                    ("ta", 3),
                    ("tu", 2),
                    ("do", 3),
                    ("ko'a", 4),
                ],
            ),
            (
                "mi klama nu'i mu'igi ti ta gi tu do nu'u ko'a",
                &[
                    ("mi", 1),
                    ("ti", 2),
                    ("ta", 3),
                    ("tu", 2),
                    ("do", 3),
                    ("ko'a", 4),
                ],
            ),
            (
                "ge mi do gi ti ta cu klama tu",
                &[("mi", 1), ("do", 2), ("ti", 1), ("ta", 2), ("tu", 3)],
            ),
            (
                "mi klama nu'i ge ti nu'u gi ta tu nu'u ko'a gi'e tavla do vau ko'e",
                &[
                    ("mi", 1),
                    ("ti", 2),
                    ("ta", 2),
                    ("tu", 3),
                    ("ko'a", 3),
                    ("ko'a", 4),
                    ("ko'e", 4),
                    ("ko'e", 5),
                ],
            ),
        ] {
            let p = places_for(input);
            assert_places(input, &p, TanruUnit, "klama", expected);
            if input.contains("tavla") {
                assert_places(
                    input,
                    &p,
                    TanruUnit,
                    "tavla",
                    &[("mi", 1), ("do", 2), ("ko'e", 3)],
                );
            }
        }
        for (input, word, expected) in [
            (
                "mi ce'e bau la .lojban. pe'e joi do ce'e bau la .gliban. casnu",
                "casnu",
                &[1, 0, 1, 0][..],
            ),
            (
                "nu'i joigi mi bau la .lojban. gi do bau la .gliban. nu'u casnu",
                "casnu",
                &[1, 0, 1, 0],
            ),
            (
                "mi klama nu'i ge zu'a ti ta nu'u gi tu do nu'u ko'a",
                "klama",
                &[1, 0, 2, 2, 3, 3, 4],
            ),
            (
                "mi pe'e ja zu'a do cu tavla ta vo'a",
                "tavla",
                &[1, 0, 2, 3],
            ),
        ] {
            let p = places_for(input);
            let mut slots = p
                .assignments
                .iter()
                .filter(|a| {
                    a.frame_node == nth_span_key(input, word, 0)
                        && p.frames[a.frame].kind == TanruUnit
                })
                .map(|a| {
                    (
                        a.sumti.offset,
                        match a.slot {
                            FixturePlaceSlot::Numbered { place } => place,
                            FixturePlaceSlot::Modal { .. } => 0,
                            _ => panic!(),
                        },
                    )
                })
                .collect::<Vec<_>>();
            slots.sort();
            assert_eq!(
                slots.iter().map(|s| s.1).collect::<Vec<_>>(),
                expected,
                "{input}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn pehe_keeps_each_exit_until_positions_agree() {
        for (input, word, expected) in [
            (
                "mi klama lo zarci ce'e lo briju pe'e je lo zdani ce'e lo ckule",
                "klama",
                &[
                    ("mi", 1),
                    ("lo zarci", 2),
                    ("lo briju", 3),
                    ("lo zdani", 2),
                    ("lo ckule", 3),
                ][..],
            ),
            (
                "mi pe'e ja do ce'e lo zarci cu klama lo briju",
                "klama",
                &[
                    ("mi", 1),
                    ("do", 1),
                    ("lo zarci", 2),
                    ("lo briju", 2),
                    ("lo briju", 3),
                ],
            ),
            (
                "mi klama fi ti ce'e fe ta pe'e je fo do ce'e fe tu ko'a ko'e",
                "klama",
                &[
                    ("mi", 1),
                    ("ti", 3),
                    ("ta", 2),
                    ("do", 4),
                    ("tu", 2),
                    ("ko'a", 3),
                    ("ko'a", 4),
                    ("ko'e", 5),
                ],
            ),
            (
                "mi pe'e ja do cu tavla ti vo'a",
                "tavla",
                &[("mi", 1), ("do", 1), ("ti", 2), ("vo'a", 3)],
            ),
            (
                "mi pe'e ja do cu tavla ti vo'e",
                "tavla",
                &[("mi", 1), ("do", 1), ("ti", 2), ("vo'e", 3)],
            ),
            (
                "mi pe'e ja ti pe'e ja do cu tavla ta",
                "tavla",
                &[("mi", 1), ("ti", 1), ("do", 1), ("ta", 2)],
            ),
        ] {
            assert_places(
                input,
                &places_for(input),
                PlaceFrameKind::TanruUnit,
                word,
                expected,
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_heads_preserve_occupied_places() {
        for input in [
            "fi mi fa do cu klama ta ti gi'e tavla ta ti",
            "fi mi fa do cu klama ta ti .ije fi mi fa do cu tavla ta ti",
            "fi mi fa do cu klama ta ti gi'e bo tavla tu ti",
            "fi mi fa do cu klama ta ti gi'e ke tavla tu ti ke'e",
            "fi mi fa do cu klama ta ti vau bi'i tavla tu ti",
        ] {
            let p = places_for(input);
            for word in ["klama", "tavla"] {
                assert_places(
                    input,
                    &p,
                    PlaceFrameKind::TanruUnit,
                    word,
                    &[
                        ("mi", 3),
                        ("do", 1),
                        (
                            if word == "tavla" && input.contains("tu") {
                                "tu"
                            } else {
                                "ta"
                            },
                            2,
                        ),
                        ("ti", 4),
                    ],
                );
            }
        }
        assert_joined(
            "fi mi fa do cu klama ta ti gi'e tavla tu vau ko'a",
            "mi:klama3 mi:tavla3 do:klama1 do:tavla1 ta:klama2 ti:klama4 tu:tavla2 ko'a:klama5 ko'a:tavla4",
        );
        assert_joined(
            "fi mi .e ba bo fa do .a fe ti cu klama ta gi'e tavla tu",
            "mi:klama3 mi:tavla3 do:klama1 do:tavla1 ti:klama2 ti:tavla2 ta:klama4 tu:tavla4",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_tails_continue_on_the_co_modifier() {
        for input in [
            "mi troci co klama be ta gi'e cadzu vau ti",
            "mi ge troci co klama be ta gi cadzu vau ti",
            "mi troci co klama be ta gi'e bo cadzu vau ti",
            "mi troci co klama be ta gi'e ke cadzu ke'e ti",
            "mi cadzu gi'e troci co klama be ta vau ti",
        ] {
            let p = places_for(input);
            assert_places(input, &p, PlaceFrameKind::TanruUnit, "troci", &[("mi", 1)]);
            assert_places(
                input,
                &p,
                PlaceFrameKind::TanruUnit,
                "klama",
                &[("ta", 2), ("ti", 3)],
            );
            assert_places(
                input,
                &p,
                PlaceFrameKind::TanruUnit,
                "cadzu",
                &[("mi", 1), ("ti", 2)],
            );
        }
        assert_joined(
            "mi troci co klama be ta ti gi'e cadzu vau do",
            "mi:troci1 mi:cadzu1 ta:klama2 ti:klama3 do:klama4 do:cadzu2",
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn joined_places_share_each_rank() {
        for (input, expected) in [
            (
                "mi klama je prami ta",
                "mi:klama1 mi:prami1 ta:klama2 ta:prami2",
            ),
            (
                "mi klama je tavla je cadzu do",
                "mi:klama1 mi:tavla1 mi:cadzu1 do:klama2 do:tavla2 do:cadzu2",
            ),
            (
                "mi klama be ta be'o je cadzu ti",
                "mi:klama1 mi:cadzu1 ta:klama2 ti:klama3 ti:cadzu2",
            ),
            (
                "mi klama be ta be'o je cadzu be do be'o ti",
                "mi:klama1 mi:cadzu1 ta:klama2 do:cadzu2 ti:klama3 ti:cadzu3",
            ),
            (
                "mi se klama je prami ta",
                "mi:klama2 mi:prami1 ta:klama1 ta:prami2",
            ),
            (
                "mi klama be ta be'o je prami be do",
                "mi:klama1 mi:prami1 ta:klama2 do:prami2",
            ),
            (
                "mi klama be ta gi'e cadzu vau ti",
                "mi:klama1 mi:cadzu1 ta:klama2 ti:klama3 ti:cadzu2",
            ),
            (
                "mi klama be ta gi'e cadzu ti",
                "mi:klama1 mi:cadzu1 ta:klama2 ti:cadzu2",
            ),
        ] {
            assert_joined(input, expected);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn joined_places_apply_outer_conversions_and_local_links_in_order() {
        for (input, expected) in [
            (
                "mi do cu klama be fi ta be'o je bo cadzu ti",
                "mi:klama1 mi:cadzu1 do:klama2 do:cadzu2 ta:klama3 ti:klama4 ti:cadzu3",
            ),
            (
                "mi do cu gu'e klama be ta be'o gi cadzu ti",
                "mi:klama1 mi:cadzu1 do:klama3 do:cadzu2 ta:klama2 ti:klama4 ti:cadzu3",
            ),
            (
                "mi cu ke klama be ta be'o je tavla ke'e be ko'a be'o ko'e",
                "mi:klama1 mi:tavla1 ta:klama2 ko'a:klama3 ko'a:tavla2 ko'e:klama4 ko'e:tavla3",
            ),
            (
                "mi broda co klama be ta be'o je tavla ti",
                "mi:broda1 ta:klama2 ti:klama3 ti:tavla2",
            ),
            (
                "mi do cu klama be ta be'o je tavla ti",
                "mi:klama1 mi:tavla1 do:klama3 do:tavla2 ta:klama2 ti:klama4 ti:tavla3",
            ),
            (
                "mi cu klama be fi ta be'o je tavla be tu be'o ko'a",
                "mi:klama1 mi:tavla1 ta:klama3 tu:tavla2 ko'a:klama2 ko'a:tavla3",
            ),
            (
                "mi cu ke klama be fi ta be'o je tavla be tu be'o ke'e be ko'a be'o ko'e",
                "mi:klama1 mi:tavla1 ta:klama3 tu:tavla2 ko'a:klama2 ko'a:tavla3 ko'e:klama4 ko'e:tavla4",
            ),
            (
                "mi broda co klama be fi ta be'o je tavla be tu be'o ko'a",
                "mi:broda1 ta:klama3 tu:tavla2 ko'a:klama2 ko'a:tavla3",
            ),
            (
                "mi do cu klama be ta be'o je bo cadzu ti",
                "mi:klama1 mi:cadzu1 do:klama3 do:cadzu2 ta:klama2 ti:klama4 ti:cadzu3",
            ),
            (
                "mi klama be ta be'o je bo cadzu do",
                "mi:klama1 mi:cadzu1 ta:klama2 do:klama3 do:cadzu2",
            ),
            (
                "mi gu'e klama be ta be'o gi cadzu do",
                "mi:klama1 mi:cadzu1 ta:klama2 do:klama3 do:cadzu2",
            ),
            (
                "mi se ke klama je tavla ke'e ta",
                "mi:klama2 mi:tavla2 ta:klama1 ta:tavla1",
            ),
            (
                "mi klama je tavla je bo cadzu do",
                "mi:klama1 mi:tavla1 mi:cadzu1 do:klama2 do:tavla2 do:cadzu2",
            ),
        ] {
            assert_joined(input, expected);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn raised_sites_remain_available_to_descriptions() {
        let input = "mi jai se krinu ti .i do go'i ta .i lo se go'i ku .e lo go'i ku melbi";
        let p = places_for(input);
        for (description, target) in [("lo se go'i ku", "ta"), ("lo go'i ku", "do")] {
            let edge = p
                .references
                .iter()
                .find(|e| {
                    e.kind == ReferenceKind::PlaceSelection
                        && e.source == nth_span_key(input, description, 0)
                })
                .unwrap();
            assert_resolved_node(&edge.target, nth_span_key(input, target, 0));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn selections_leave_each_description_separately() {
        let input = "mi klama do .i lo go'i ku .e lo se go'i ku melbi";
        let p = places_for(input);
        for (description, target) in [("lo go'i ku", "mi"), ("lo se go'i ku", "do")] {
            assert!(
                p.references
                    .iter()
                    .any(|e| e.kind == ReferenceKind::PlaceSelection
                        && e.source == nth_span_key(input, description, 0)
                        && e.target
                            == FixtureReferenceTarget::ResolvedNode {
                                node: nth_span_key(input, target, 0)
                            }),
                "{description}"
            );
        }
        assert!(p.assignments.iter().any(|a| a.sumti
            == nth_span_key(input, "lo go'i ku .e lo se go'i ku", 0)
            && a.frame_node == nth_span_key(input, "melbi", 0)
            && a.slot == FixturePlaceSlot::Numbered { place: 1 }));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn selection_uses_only_unconditional_exposed_sites() {
        for input in [
            "mi klama be nu'i ge fi ti nu'u gi fe ta nu'u be'o .i lo se go'i ku melbi",
            "mi klama be nu'i ge ti nu'u gi ta tu nu'u bei ko'a be'o .i lo se go'i ku melbi",
            "mi klama nu'i ge ti nu'u gi ta tu nu'u .i lo te go'i ku melbi",
            "mi klama be ta ti .i do pe'e ja tu ce'e ko'a cu go'i .i lo se go'i ku melbi",
            "mi klama ti .i lo se go'i je melbi ku xamgu",
            "mi klama nu'i ge ti nu'u gi ta tu nu'u ko'a .i lo ve go'i ku melbi",
        ] {
            assert!(
                !places_for(input)
                    .references
                    .iter()
                    .any(|e| e.kind == ReferenceKind::PlaceSelection
                        && matches!(e.target, FixtureReferenceTarget::ResolvedNode { .. })),
                "{input}"
            );
        }
        for (input, word) in [
            (
                "mi klama be nu'i ge fi ti nu'u gi fe ta nu'u be'o do .i lo se go'i ku melbi",
                "do",
            ),
            ("mi klama joi tavla ti .i lo se go'i ku melbi", "ti"),
        ] {
            let p = places_for(input);
            let edge = p
                .references
                .iter()
                .find(|e| e.kind == ReferenceKind::PlaceSelection)
                .unwrap();
            assert_resolved_node(&edge.target, nth_span_key(input, word, 0));
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn repeated_uses_share_routes_but_keep_local_replacements() {
        for suffix in [" .i do go'i", " .i do pu go'i gi'e ba go'i"] {
            let input = format!(
                "mi klama be ta ti{} .i lo se go'i ku melbi",
                suffix.repeat(22)
            );
            let p = places_for(&input);
            let edge = p
                .references
                .iter()
                .find(|e| e.kind == ReferenceKind::PlaceSelection)
                .unwrap();
            assert_resolved_node(&edge.target, nth_span_key(&input, "ti", 0));
            assert!(
                p.assignments
                    .iter()
                    .filter_map(|a| a.projection)
                    .all(|p| p.place.get() == 1)
            );
        }
        let p =
            places_for("mi klama be ta ti .i do pu go'i tu gi'e ba go'i .i lo se go'i ku melbi");
        assert!(
            !p.references
                .iter()
                .any(|e| e.kind == ReferenceKind::PlaceSelection)
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn selection_requires_the_same_site_on_all_tails() {
        for input in [
            "mi klama ti gi'e tavla ta .i lo se go'i ku melbi",
            "mi klama ti gi'e tavla ti .i lo se go'i ku melbi",
            "mi klama ti gi'e tavla .i lo se go'i ku melbi",
            "mi klama ti gi'e tavla fe ku .i lo se go'i ku melbi",
            "mi klama ti gi'e tavla fe .i lo se go'i ku melbi",
            "mi klama ti gi'e tavla zi'o .i lo se go'i ku melbi",
            "mi klama je tavla ti .i lo se go'i ku melbi",
        ] {
            let p = places_for(input);
            let selected = p
                .references
                .iter()
                .find(|e| e.kind == ReferenceKind::PlaceSelection);
            if input == "mi klama je tavla ti .i lo se go'i ku melbi" {
                assert_resolved_node(&selected.unwrap().target, nth_span_key(input, "ti", 0));
            } else {
                assert!(selected.is_none(), "{input}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn selection_follows_inheritance_and_local_replacement() {
        for (input, expected) in [
            (
                "mi klama do .i ti tavla ta .i lo se go'i xi re ku melbi",
                "do",
            ),
            ("ti se klama mi .i lo se go'i ku melbi", "mi"),
            ("mi klama be ta ti .i lo se go'i ku melbi", "ti"),
            (
                "mi klama be ta be'o cei broda ti .i lo se broda ku melbi",
                "ti",
            ),
            (
                "mi klama be ta be'o cei broda ti .i do broda .i lo se broda ku melbi",
                "ti",
            ),
            (
                "mi klama be ta be'o cei broda ti .i do broda tu .i lo se go'i ku melbi",
                "tu",
            ),
            (
                "mi klama be ta be'o cei broda ti .i do broda tu .i lo se broda ku melbi",
                "ti",
            ),
            ("mi klama do .i ti go'i .i lo se go'i ku melbi", "do"),
            ("mi klama be ta ti .i do go'i .i lo se go'i ku melbi", "ti"),
        ] {
            let p = places_for(input);
            let selections = p
                .references
                .iter()
                .filter(|e| e.kind == ReferenceKind::PlaceSelection)
                .collect::<Vec<_>>();
            assert_eq!(selections.len(), 1, "{input}");
            let edge = selections[0];
            assert_eq!(
                edge.target,
                FixtureReferenceTarget::ResolvedNode {
                    node: nth_span_key(input, expected, 0)
                },
                "{input}"
            );
            assert!(p.assignments.iter().any(|a| a.sumti == edge.source
                && a.frame_node == nth_span_key(input, "melbi", 0)
                && a.slot == FixturePlaceSlot::Numbered { place: 1 }));
            assert!(p.references.iter().any(|e| matches!(
                e.kind,
                ReferenceKind::GohaSeries | ReferenceKind::BrodaSeries
            )));
        }
        assert!(
            !places_for("lo se go'i ku melbi")
                .references
                .iter()
                .any(|e| e.kind == ReferenceKind::PlaceSelection)
        );
        for (input, reason) in [
            (
                "mi nelci lo klama be ta be'o cei broda ku .i lo se broda ku melbi",
                "place value unspecified",
            ),
            (
                "mi klama fe ku .i lo se go'i ku melbi",
                "place value unspecified",
            ),
            ("mi klama .i lo se go'i ku melbi", "place value unspecified"),
            ("mi klama zi'o .i lo se go'i ku melbi", "place deleted"),
        ] {
            assert!(places_for(input).references.iter().any(|e| e.kind==ReferenceKind::PlaceSelection && matches!(&e.target,FixtureReferenceTarget::Unresolved{reason:r} if r==reason)),"{input}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn description_names_and_numbered_uses_retain_their_origin() {
        let input = "mi nelci lo klama be ta be'o cei broda ku .i do broda tu";
        let p = places_for(input);
        for (word, place) in [("do", 1), ("tu", 3)] {
            assert!(
                p.assignments
                    .iter()
                    .any(|a| a.sumti == nth_span_key(input, word, 0)
                        && a.projection.is_some_and(|r| r.place.get() == place
                            && p.frames[r.origin.0].node == nth_span_key(input, "klama", 0))),
                "{word}"
            );
        }
        for xi in ["no", "by", "vei re ve'o", "pa xi re", "pa boi xi re"] {
            let input = format!("mi klama do .i lo se go'i xi {xi} ku melbi");
            assert!(
                !places_for(&input).references.iter().any(|e| matches!(
                    e.kind,
                    ReferenceKind::PlaceSelection | ReferenceKind::GohaSeries
                )),
                "{input}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn all_selbri_connectives_share_arguments() {
        for input in [
            "mi klama joi tavla je cadzu ti",
            "mi ke klama joi tavla ke'e je cadzu ti",
            "mi klama je tavla joi cadzu ti",
        ] {
            assert_joined(
                input,
                "mi:klama1 mi:tavla1 mi:cadzu1 ti:klama2 ti:tavla2 ti:cadzu2",
            );
        }
        for input in [
            "mi klama joi cadzu ti",
            "mi klama joi bo cadzu ti",
            "mi klama bi'i cadzu ti",
        ] {
            assert_joined(input, "mi:klama1 mi:cadzu1 ti:klama2 ti:cadzu2");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reuse_follows_saved_joins_and_checks_final_slots() {
        for input in [
            "mi prami be do .i ti klama je go'i ta",
            "mi prami be do .i ti go'i je klama ta",
            "mi prami cei broda do .i mi klama je broda ti ta",
        ] {
            let p = places_for(input);
            assert!(
                p.assignments
                    .iter()
                    .any(|a| a.sumti == nth_span_key(input, "ta", 0)
                        && a.routes.as_deref() == Some(&[])),
                "{input}"
            );
        }
        let input = "mi klama be ta be'o je tavla ti .i do go'i tu";
        let p = places_for(input);
        let routes = p
            .assignments
            .iter()
            .find(|a| a.sumti == nth_span_key(input, "tu", 0) && a.routes.is_some())
            .unwrap()
            .routes
            .as_ref()
            .unwrap();
        assert_eq!(
            routes.iter().map(|r| r.place.get()).collect::<Vec<_>>(),
            [3, 2]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn prenex_selection_waits_for_the_enclosing_predicate() {
        let input = "mi klama be ta ti .i fi'o tavla cei broda fe'u mi zo'u lo se broda ku zo'u do go'i .i ko'a go'i ko'e";
        let p = places_for(input);
        assert!(
            p.assignments
                .iter()
                .any(|a| a.sumti == nth_span_key(input, "ko'e", 0)
                    && a.projection.is_some_and(|route| route.place.get() == 3))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn leading_descriptions_finish_before_the_first_cei_use() {
        for (input, expected) in [
            (
                "lo se dunda be mi be'o cei broda ku cu broda do .i ti broda ko'a",
                vec![2, 3, 2, 3],
            ),
            (
                "lo se dunda be mi be'o cei broda ku cu melbi gi'e broda do",
                vec![2, 3],
            ),
            ("lo klama be ta be'o cei broda ku cu broda ti", vec![1, 3]),
            ("lo klama be ta be'o cei bu'a ku cu bu'a ti", vec![1, 3]),
            ("mi klama cei broda gi'e broda do", vec![]),
        ] {
            let p = places_for(input);
            let mut actual = p
                .assignments
                .iter()
                .filter_map(|a| Some((a.sumti.offset, a.projection?.place.get())))
                .collect::<Vec<_>>();
            actual.sort();
            assert_eq!(
                actual.into_iter().map(|a| a.1).collect::<Vec<_>>(),
                expected,
                "{input}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reuse_keeps_use_ranks_and_dictionary_origins() {
        assert!(
            places_for("go'i .i do go'i")
                .assignments
                .iter()
                .all(|a| a.projection.is_none())
        );
        for (input, first) in [
            ("mi klama be ta ti .i do go'i tu", 1),
            ("mi klama be ta be'o cei broda ti .i do broda tu", 1),
            ("mi se klama be ta be'o cei broda ti .i do broda tu", 2),
        ] {
            let p = places_for(input);
            let sites = p
                .assignments
                .iter()
                .filter_map(|a| {
                    let origin = a.projection?;
                    assert_eq!(
                        p.frames[origin.origin.0].node,
                        nth_span_key(input, "klama", 0)
                    );
                    let FixturePlaceSlot::Numbered { place } = a.slot else {
                        panic!()
                    };
                    Some((
                        &input[a.sumti.offset..a.sumti.offset + a.sumti.length],
                        place,
                        origin.place.get(),
                    ))
                })
                .collect::<Vec<_>>();
            assert_eq!(sites, [("do", 1, first), ("tu", 2, 3)], "{input}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn joined_places_stop_at_missing_dictionary_places() {
        use PlaceFrameKind::ConnectiveBranching;
        assert_joined(
            "mi klama je prami ta ti",
            "mi:klama1 mi:prami1 ta:klama2 ta:prami2 ti:klama3",
        );
        assert_joined(
            "mi prami je klama ta ti",
            "mi:prami1 mi:klama1 ta:prami2 ta:klama2 ti:klama3",
        );
        assert_joined(
            "mi klama je tavla je fasnu ta",
            "mi:klama1 mi:tavla1 mi:fasnu1 ta:klama2 ta:tavla2",
        );
        let input = "fo mi cu klama be ta be'o je tavla do";
        assert_joined(input, "mi:klama5 mi:tavla4 ta:klama2");
        assert_places(
            input,
            &places_for(input),
            ConnectiveBranching,
            "klama be ta be'o je tavla",
            &[("mi", 4), ("do", 5)],
        );
        let input = "mi klama be ta be'o joi cadzu ti";
        assert_joined(input, "mi:klama1 mi:cadzu1 ta:klama2 ti:klama3 ti:cadzu2");
        assert_places(
            input,
            &places_for(input),
            ConnectiveBranching,
            "klama be ta be'o joi cadzu",
            &[("mi", 1), ("ti", 2)],
        );
    }

    #[requires(!input.is_empty())]
    #[ensures(true)]
    fn assert_joined(input: &str, expected: &str) {
        let syntax = parse_generated_syntax(input);
        let analysis = GeneratedReferenceAnalysis::analyze(
            &syntax,
            Default::default(),
            &CancellationToken::never(),
        )
        .unwrap();
        let json = analysis.fixture_projection_json().unwrap();
        let p: ReferenceFixtureProjection = serde_json::from_str(&json).unwrap();
        assert_eq!(p, analysis.fixture_projection());
        let text = |span: &FixtureSpanKey| &input[span.offset..span.offset + span.length];
        let mut sites = Vec::new();
        for a in &p.assignments {
            let frame = &p.frames[a.frame];
            if frame.kind != PlaceFrameKind::TanruUnit {
                continue;
            }
            let FixturePlaceSlot::Numbered { place } = a.slot else {
                panic!("{input}")
            };
            sites.push((
                a.sumti.offset,
                frame.node.offset,
                format!("{}:{}{place}", text(&a.sumti), text(&frame.node)),
            ));
        }
        sites.sort();
        assert_eq!(
            sites
                .into_iter()
                .map(|(_, _, s)| s)
                .collect::<Vec<_>>()
                .join(" "),
            expected,
            "{input}"
        );
    }

    /// NUhI children and following BEI links share the existing linked-argument cursor.
    /// Explicit FA changes that cursor; modal arguments do not consume a numbered place.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn full_link_termsets_preserve_cursor_order_and_do_not_fabricate_term_ids() {
        for explicit_fo in [false, true] {
            let tag = if explicit_fo { "fo " } else { "" };
            let input = format!(
                "mi broda be nu'i {tag}ko'a ce'e bau ko'e ce'e ko'i nu'u bei ko'o be'o ko'u"
            );
            let syntax = parse_generated_syntax(&input);
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .unwrap();
            let projection = analysis.fixture_projection();
            let frame = projection
                .frames
                .iter()
                .find(|frame| frame.kind == PlaceFrameKind::TanruUnit && frame.node.offset == 3)
                .unwrap()
                .index;
            let first_place = if explicit_fo { 4 } else { 2 };
            // The fixture projection sorts by slot; assignment construction order is the
            // sequence that proves traversal order and cursor progression here.
            let linked: Vec<_> = analysis
                .place_analysis
                .assignments()
                .iter()
                .filter_map(|assignment| generated_fixture_assignment(&analysis, assignment))
                .filter(|assignment| {
                    assignment.frame == frame && assignment.source == AssignmentSource::LinkedSumti
                })
                .collect();
            assert_eq!(linked.len(), 4, "{input}");
            for (index, word) in ["ko'a", "ko'e", "ko'i", "ko'o"].iter().enumerate() {
                assert_eq!(
                    linked[index].sumti,
                    nth_span_key(&input, word, 0),
                    "{input}"
                );
                assert_eq!(
                    linked[index].term, None,
                    "a linked normal term is not a TermSyntax wrapper"
                );
            }
            assert_eq!(
                linked[0].slot,
                FixturePlaceSlot::Numbered { place: first_place }
            );
            assert!(matches!(linked[1].slot, FixturePlaceSlot::Modal { .. }));
            assert_eq!(
                linked[2].slot,
                FixturePlaceSlot::Numbered {
                    place: first_place + 1
                }
            );
            assert_eq!(
                linked[3].slot,
                FixturePlaceSlot::Numbered {
                    place: first_place + 2
                }
            );
            assert!(
                projection
                    .assignments
                    .iter()
                    .any(|assignment| assignment.frame == frame
                        && assignment.sumti == nth_span_key(&input, "ko'u", 0)
                        && assignment.slot
                            == FixturePlaceSlot::Numbered {
                                place: if explicit_fo { 2 } else { 5 }
                            }),
                "following term must take the second exposed place: {input}"
            );
        }
    }

    /// A sumti's nested BE and a FIhO tag's nested BE are semantic boundaries, not extra
    /// outer NUhI arguments. The generated walker still visits both independent inner frames.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn full_links_keep_nested_sumti_and_fiho_frames_out_of_the_outer_cursor() {
        for modal in [false, true] {
            let input = if modal {
                "mi broda be nu'i fi'o brode be ko'e be'o fe'u ko'a ce'e ko'i nu'u bei ko'o be'o ko'u"
            } else {
                "mi broda be nu'i lo brode be ko'e be'o ku ce'e ko'a nu'u bei ko'i be'o ko'o"
            };
            let syntax = parse_generated_syntax(input);
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .unwrap();
            let projection = analysis.fixture_projection();
            let outer = projection
                .frames
                .iter()
                .find(|frame| frame.kind == PlaceFrameKind::TanruUnit && frame.node.offset == 3)
                .unwrap()
                .index;
            let nested_offset = nth_span_key(input, "brode", 0).offset;
            let inner = projection
                .frames
                .iter()
                .find(|frame| {
                    frame.kind == PlaceFrameKind::TanruUnit && frame.node.offset == nested_offset
                })
                .unwrap()
                .index;
            assert_ne!(outer, inner);
            let inner_sumti = nth_span_key(input, "ko'e", 0);
            assert!(
                projection
                    .assignments
                    .iter()
                    .any(|assignment| assignment.frame == inner
                        && assignment.source == AssignmentSource::LinkedSumti
                        && assignment.sumti == inner_sumti
                        && assignment.slot == FixturePlaceSlot::Numbered { place: 2 })
            );
            assert!(
                !projection
                    .assignments
                    .iter()
                    .any(|assignment| assignment.frame == outer && assignment.sumti == inner_sumti)
            );
            let outer_links: Vec<_> = analysis
                .place_analysis
                .assignments()
                .iter()
                .filter_map(|assignment| generated_fixture_assignment(&analysis, assignment))
                .filter(|assignment| {
                    assignment.frame == outer && assignment.source == AssignmentSource::LinkedSumti
                })
                .collect();
            assert_eq!(outer_links.len(), 3, "{input}");
            assert!(
                outer_links
                    .iter()
                    .all(|assignment| assignment.term.is_none())
            );
            if modal {
                assert_eq!(outer_links[0].sumti, nth_span_key(input, "ko'a", 0));
                assert!(matches!(
                    outer_links[0].slot,
                    FixturePlaceSlot::Modal { .. }
                ));
                assert_eq!(outer_links[1].slot, FixturePlaceSlot::Numbered { place: 2 });
                assert_eq!(outer_links[2].slot, FixturePlaceSlot::Numbered { place: 3 });
            } else {
                assert_eq!(
                    outer_links[0].sumti,
                    nth_span_key(input, "lo brode be ko'e be'o ku", 0)
                );
                assert_eq!(outer_links[0].slot, FixturePlaceSlot::Numbered { place: 2 });
                assert_eq!(outer_links[1].sumti, nth_span_key(input, "ko'a", 0));
                assert_eq!(outer_links[1].slot, FixturePlaceSlot::Numbered { place: 3 });
                assert_eq!(outer_links[2].slot, FixturePlaceSlot::Numbered { place: 4 });
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_prenex_da_scope_stops_at_bare_i_boundary() {
        run_reference_test(|| {
            let syntax = parse_generated_syntax("su'oda zo'u mi prami da .i naku do prami da");
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("reference analysis succeeds");
            let projection = analysis.fixture_projection();
            let da_edges = projection
                .references
                .iter()
                .filter(|edge| edge.kind == ReferenceKind::DaSeries)
                .collect::<Vec<_>>();

            assert_eq!(da_edges.len(), 1);
            assert_eq!(da_edges[0].source, span_key(21, 2));
            assert!(matches!(
                &da_edges[0].target,
                FixtureReferenceTarget::ResolvedNode { node } if *node == span_key(4, 2)
            ));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_se_conversion_chains_compose_all_conversions() {
        run_reference_test(|| {
            let input = "mi se te klama do";
            let syntax = parse_generated_syntax(input);
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("reference analysis succeeds");
            let projection = analysis.fixture_projection();
            let klama = nth_span_key(input, "klama", 0);
            let mi = nth_span_key(input, "mi", 0);
            let do_sumti = nth_span_key(input, "do", 0);

            assert!(projection.assignments.iter().any(|assignment| {
                assignment.frame_node == klama
                    && assignment.sumti == mi
                    && matches!(assignment.slot, FixturePlaceSlot::Numbered { place: 2 })
            }));
            assert!(projection.assignments.iter().any(|assignment| {
                assignment.frame_node == klama
                    && assignment.sumti == do_sumti
                    && matches!(assignment.slot, FixturePlaceSlot::Numbered { place: 3 })
            }));
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_goi_can_assign_relative_clause_head_koha() {
        run_reference_test(|| {
            let input = "ko'a goi le broda cu klama .i ko'a cadzu";
            let syntax = parse_generated_syntax(input);
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("reference analysis succeeds");
            let projection = analysis.fixture_projection();
            let later_koha = nth_span_key(input, "ko'a", 1);
            let description = nth_span_key(input, "le broda", 0);
            let koha_edge = projection
                .references
                .iter()
                .find(|edge| edge.kind == ReferenceKind::Koha && edge.source == later_koha)
                .expect("later ko'a resolves through GOI assignment");

            assert_resolved_node(&koha_edge.target, description);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_cei_inside_grouped_tanru_unit_is_collected() {
        run_reference_test(|| {
            let input = "mi ke klama cei broda ke'e .i mi broda";
            let syntax = parse_generated_syntax(input);
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("reference analysis succeeds");
            let projection = analysis.fixture_projection();
            let later_broda = nth_span_key(input, "broda", 1);
            let broda_edge = projection
                .references
                .iter()
                .find(|edge| edge.kind == ReferenceKind::BrodaSeries && edge.source == later_broda)
                .expect("later broda resolves through grouped CEI assignment");

            assert!(
                matches!(
                    broda_edge.target,
                    FixtureReferenceTarget::ResolvedNode { .. }
                ),
                "later broda should resolve through grouped CEI assignment"
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_cei_inside_quote_does_not_bind_outer_broda_series() {
        run_reference_test(|| {
            let input = "lu mi broda cei brode li'u zo'u mi brode";
            let syntax = parse_generated_syntax(input);
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("reference analysis succeeds");
            let projection = analysis.fixture_projection();
            let outer_brode = nth_span_key(input, "brode", 1);

            assert!(
                !projection.references.iter().any(|edge| {
                    edge.kind == ReferenceKind::BrodaSeries && edge.source == outer_brode
                }),
                "CEI inside a quoted sumti must not bind the outer brode"
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_cei_inside_prenex_grouped_tanru_unit_is_collected() {
        run_reference_test(|| {
            let input = "lo ke broda cei brode ke'e ku zo'u mi brode";
            let syntax = parse_generated_syntax(input);
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("reference analysis succeeds");
            let projection = analysis.fixture_projection();
            let later_brode = nth_span_key(input, "brode", 1);
            let brode_edge = projection
                .references
                .iter()
                .find(|edge| edge.kind == ReferenceKind::BrodaSeries && edge.source == later_brode)
                .expect("later brode resolves through grouped prenex CEI assignment");

            assert!(
                matches!(
                    brode_edge.target,
                    FixtureReferenceTarget::ResolvedNode { .. }
                ),
                "later brode should resolve through grouped prenex CEI assignment"
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_quote_history_does_not_leak_to_outer_dihu() {
        run_reference_test(|| {
            let input = "mi klama .i mi cusku lu do cadzu li'u .i di'u jitfa";
            let syntax = parse_generated_syntax(input);
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("reference analysis succeeds");
            let projection = analysis.fixture_projection();
            let dihu = nth_span_key(input, "di'u", 0);
            let quote_statement = nth_span_key(input, "do cadzu", 0);
            let edge = projection
                .references
                .iter()
                .find(|edge| edge.kind == ReferenceKind::Utterance && edge.source == dihu)
                .expect("outer di'u has an utterance edge");

            assert!(
                !matches!(&edge.target, FixtureReferenceTarget::ResolvedNode { node } if *node == quote_statement),
                "outer di'u must not resolve to the quoted statement"
            );
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_quote_pending_dihe_does_not_resolve_to_outer_following_statement() {
        run_reference_test(|| {
            let input = "mi cusku lu di'e jitfa li'u .i do cadzu";
            let syntax = parse_generated_syntax(input);
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("reference analysis succeeds");
            let projection = analysis.fixture_projection();
            let dihe = nth_span_key(input, "di'e", 0);
            let edge = projection
                .references
                .iter()
                .find(|edge| edge.kind == ReferenceKind::Utterance && edge.source == dihe)
                .expect("quoted di'e has an utterance edge");

            assert_unresolved(&edge.target);
        });
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn generated_fixture_projection_is_sorted_and_canonical_json() {
        run_reference_test(|| {
            let syntax = parse_generated_syntax("mi se klama do .i ri cadzu");
            let analysis = analyze_generated_references(
                &syntax,
                Default::default(),
                &jbotci_interrupt::CancellationToken::never(),
            )
            .expect("reference analysis succeeds");
            let projection = analysis.fixture_projection();
            let json = analysis
                .fixture_projection_json()
                .expect("fixture projection serializes");

            assert!(
                projection
                    .frames
                    .windows(2)
                    .all(|items| items[0] <= items[1])
            );
            assert!(
                projection
                    .assignments
                    .windows(2)
                    .all(|items| items[0] <= items[1])
            );
            assert!(
                projection
                    .selbri_places
                    .windows(2)
                    .all(|items| items[0] <= items[1])
            );
            assert!(
                projection
                    .references
                    .windows(2)
                    .all(|items| items[0] <= items[1])
            );
            assert!(!json.contains('\n'));
            assert!(json.contains("assignments"));
        });
    }
}
