//! Borrowed semantic reference overlay for syntax trees.

use std::collections::{HashMap, HashSet};
use std::num::NonZeroU8;
use std::sync::Arc;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_interrupt::CancellationToken;
use jbotci_morphology::{Cmavo, Word, WordLike, WordLikeData};
use jbotci_source::{SourceId, SourceSpan};
use jbotci_syntax::generated_model::{
    self as generated, AtomRef as GeneratedSyntaxAtomRef, NodeRef as GeneratedSyntaxNodeRef,
    TextSyntax as GeneratedTextSyntax, TreeNode as GeneratedSyntaxTreeNode,
    TreeWalkable as GeneratedSyntaxTreeWalkable, TreeWalker as GeneratedSyntaxTreeWalker,
};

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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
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
    #[serde(rename = "vo'a-series refers to a place of the current bridi")]
    VohaCurrentBridiPlace,
    #[serde(rename = "later da/de/di mentions refer to the active variable binding")]
    DaActiveVariableBinding,
    #[serde(rename = "KOhA resolves through an explicit GOI binding")]
    KohaGoiBinding,
    #[serde(rename = "go'i repeats the previous bridi")]
    GohiPreviousBridi,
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
}

impl<'tree> GeneratedReferenceAnalysis<'tree> {
    #[requires(true)]
    #[ensures(true)]
    pub fn analyze(
        syntax: &'tree GeneratedTextSyntax,
        cancellation: &CancellationToken,
    ) -> Result<Self, ReferenceAnalysisError> {
        analyze_generated_references(syntax, cancellation)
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

/// Index the tree and walk places and discourse references until `cancellation` is set.
///
/// A set flag returns [`ReferenceAnalysisError::Interrupted`] and drops the
/// partial index, place frames, and edges. Those values live only in this call.
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|analysis| analysis.syntax_index.node_count() > 0) || ret.is_err())]
pub fn analyze_generated_references<'tree>(
    syntax: &'tree GeneratedTextSyntax,
    cancellation: &CancellationToken,
) -> Result<GeneratedReferenceAnalysis<'tree>, ReferenceAnalysisError> {
    // A flag that is already set must not start the index walk.
    if cancellation.is_cancelled_entry() {
        return Err(ReferenceAnalysisError::Interrupted);
    }
    let syntax_index = GeneratedSyntaxIndex::new(syntax, cancellation)?;
    let place_analysis = PlaceAnalysis::analyze_generated(&syntax_index, syntax, cancellation)?;
    let discourse_references = DiscourseReferences::analyze_generated(
        &syntax_index,
        &place_analysis,
        syntax,
        cancellation,
    )?;
    Ok(GeneratedReferenceAnalysis {
        syntax_index,
        place_analysis,
        discourse_references,
    })
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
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
    fn analyze_generated<'tree>(
        index: &GeneratedSyntaxIndex<'tree>,
        syntax: &'tree GeneratedTextSyntax,
        cancellation: &CancellationToken,
    ) -> Result<Self, ReferenceAnalysisError> {
        if cancellation.is_cancelled_entry() {
            return Err(ReferenceAnalysisError::Interrupted);
        }
        let mut builder = GeneratedPlaceAnalysisBuilder::new(index, cancellation);
        {
            let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
                "semantics.place",
            ));
            GeneratedSyntaxTreeWalkable::walk_with(syntax, &mut builder);
        }
        builder.finish()
    }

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

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[invariant(true)]
pub struct DiscourseReferences {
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
    fn analyze_generated<'tree>(
        index: &GeneratedSyntaxIndex<'tree>,
        places: &PlaceAnalysis,
        syntax: &'tree GeneratedTextSyntax,
        cancellation: &CancellationToken,
    ) -> Result<Self, ReferenceAnalysisError> {
        if cancellation.is_cancelled_entry() {
            return Err(ReferenceAnalysisError::Interrupted);
        }
        let mut builder = GeneratedDiscourseReferenceBuilder::new(index, places, cancellation);
        {
            let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
                "semantics.discourse",
            ));
            GeneratedSyntaxTreeWalkable::walk_with(syntax, &mut builder);
        }
        builder.finish()
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn edges(&self) -> &[ReferenceEdge] {
        &self.edges
    }
}

#[derive(Debug)]
#[invariant(true)]
struct GeneratedPlaceAnalysisBuilder<'index, 'tree> {
    index: &'index GeneratedSyntaxIndex<'tree>,
    frames: Vec<SelbriPlaceFrame>,
    frame_ids_by_node: HashMap<RawSyntaxNodeId, Vec<SelbriPlaceFrameId>>,
    assignments: Vec<SumtiPlaceAssignment>,
    assignment_ids_by_sumti: HashMap<SumtiNodeId, Vec<SumtiPlaceAssignmentId>>,
    assignment_ids_by_term: HashMap<TermNodeId, Vec<SumtiPlaceAssignmentId>>,
    assignment_ids_by_frame: HashMap<SelbriPlaceFrameId, Vec<SumtiPlaceAssignmentId>>,
    assignment_ids_by_frame_slot:
        HashMap<(SelbriPlaceFrameId, PlaceSlot), Vec<SumtiPlaceAssignmentId>>,
    link_exits_by_frame: HashMap<SelbriPlaceFrameId, Vec<LinkExit>>,
    selbri_branch_ranges: HashMap<SelbriPlaceFrameId, std::ops::Range<usize>>,
    // The generated walker returns (). Keep its first error for finish().
    error: Option<ReferenceAnalysisError>,
    cancellation: CancellationToken,
}

impl<'index, 'tree> GeneratedPlaceAnalysisBuilder<'index, 'tree> {
    #[requires(true)]
    #[ensures(ret.frames.is_empty())]
    fn new(index: &'index GeneratedSyntaxIndex<'tree>, cancellation: &CancellationToken) -> Self {
        Self {
            index,
            frames: Vec::new(),
            frame_ids_by_node: HashMap::new(),
            assignments: Vec::new(),
            assignment_ids_by_sumti: HashMap::new(),
            assignment_ids_by_term: HashMap::new(),
            assignment_ids_by_frame: HashMap::new(),
            assignment_ids_by_frame_slot: HashMap::new(),
            link_exits_by_frame: HashMap::new(),
            selbri_branch_ranges: HashMap::new(),
            error: None,
            cancellation: cancellation.clone(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(self) -> Result<PlaceAnalysis, ReferenceAnalysisError> {
        if let Some(error) = self.error {
            return Err(error);
        }
        Ok(PlaceAnalysis {
            frames: self.frames,
            frame_ids_by_node: self.frame_ids_by_node,
            assignments: self.assignments,
            assignment_ids_by_sumti: self.assignment_ids_by_sumti,
            assignment_ids_by_term: self.assignment_ids_by_term,
            assignment_ids_by_frame: self.assignment_ids_by_frame,
            assignment_ids_by_frame_slot: self.assignment_ids_by_frame_slot,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_predicate(&mut self, bridi: &'tree generated::BridiSyntax) -> SelbriPlaceFrameId {
        let mut branch = self.analyze_predicate_deferred(bridi);
        self.apply_branch_heads(&mut branch);
        self.apply_branch_lists(&mut branch);
        match branch {
            TailBranch::Group(group) => group.frame,
            TailBranch::Leaf(_) => unreachable!("a predicate is always a group frame"),
        }
    }

    /// Build a predicate's frames and collect its lists without numbering them. The
    /// enclosing head must run before this predicate's own head and terms, so a subbridi
    /// branch returns its work to the connection that owns it.
    #[requires(true)]
    #[ensures(true)]
    fn analyze_predicate_deferred(&mut self, bridi: &'tree generated::BridiSyntax) -> TailBranch {
        let leading_terms = generated_bridi_leading_terms(bridi);
        let tail_syntax = generated_bridi_tail(bridi);
        let mut tail = self.analyze_sentence_bridi_tail(tail_syntax);
        let predicate_raw = self.raw_for_node(bridi);
        let shared_branch_terms = tail.connected;
        let branch_frames = tail.branch_frames();
        let predicate_frame = self.add_frame(
            predicate_raw,
            PlaceFrameKind::Bridi,
            None,
            None,
            propagation_connective_branches(branch_frames),
        );
        let leading_source = if shared_branch_terms {
            AssignmentSource::SharedHeadTerm
        } else {
            AssignmentSource::SequentialTerm
        };
        let head = self.seal_term_slices(&[leading_terms], leading_source);
        let tail_source = if shared_branch_terms {
            AssignmentSource::SharedTailTerm
        } else {
            AssignmentSource::SequentialTerm
        };
        let sealed = self.seal_pending(&mut tail.pending, tail_source);
        if let generated::BridiSyntax::ExpTrailedBridi(sentence) = bridi {
            for trailer in &sentence.trailers {
                self.walk_node(trailer);
            }
        }
        TailBranch::Group(TailGroup {
            frame: predicate_frame,
            branches: tail.branches,
            head: Some(head),
            shared: tail.shared,
            sealed: Some(sealed),
        })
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
        self.seal_branch_pending(&mut analysis);
        analysis.connected = true;
        for joint in interval_bridi_tail_joints(tail) {
            if let Some(tense_modal) = joint.tense_modal {
                self.walk_node(tense_modal);
            }
            let mut next = self.analyze_bridi_tail(joint.bridi_tail);
            self.seal_branch_pending(&mut next);
            let offset = analysis.branches.len();
            analysis.branches.extend(next.branches);
            analysis
                .shared
                .extend(offset_shared_lists(next.shared, offset));
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.branch_frames()),
        );
        self.wrap_branches(frame, analysis)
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
            self.seal_branch_pending(&mut analysis);
            analysis.connected = true;
            if let Some(tense_modal) = ke_continuation.tense_modal.as_deref() {
                self.walk_node(tense_modal);
            }
            let mut continuation = self.analyze_bridi_tail(&ke_continuation.bridi_tail);
            self.seal_branch_pending(&mut continuation);
            let joint = self.seal_term_slices(
                &[&ke_continuation.tail_terms],
                AssignmentSource::SharedTailTerm,
            );
            let mut shared = std::mem::take(&mut analysis.shared);
            shared.extend(offset_shared_lists(
                std::mem::take(&mut continuation.shared),
                analysis.branches.len(),
            ));
            analysis.branches.extend(continuation.branches);
            let destinations = 0..analysis.branches.len();
            shared.push(new!(SharedTermList {
                list: joint,
                destinations,
            }));
            analysis.shared = shared;
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.branch_frames()),
        );
        self.wrap_branches(frame, analysis)
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_bridi_tail_with_possible_tail_terms(
        &mut self,
        tail: &'tree generated::BridiTailWithPossibleTailTermsSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_afterthought_bridi_tail(&tail.first);
        if let Some(ke_continuation) = tail.ke_continuation.as_deref() {
            self.seal_branch_pending(&mut analysis);
            analysis.connected = true;
            if let Some(tense_modal) = ke_continuation.tense_modal.as_deref() {
                self.walk_node(tense_modal);
            }
            let mut continuation = self.analyze_bridi_tail(&ke_continuation.bridi_tail);
            self.seal_branch_pending(&mut continuation);
            let joint = self.seal_term_slices(
                &[&ke_continuation.tail_terms],
                AssignmentSource::SharedTailTerm,
            );
            let mut shared = std::mem::take(&mut analysis.shared);
            shared.extend(offset_shared_lists(
                std::mem::take(&mut continuation.shared),
                analysis.branches.len(),
            ));
            analysis.branches.extend(continuation.branches);
            let destinations = 0..analysis.branches.len();
            shared.push(new!(SharedTermList {
                list: joint,
                destinations,
            }));
            analysis.shared = shared;
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.branch_frames()),
        );
        self.wrap_branches(frame, analysis)
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_afterthought_bridi_tail_without_tail_terms(
        &mut self,
        tail: &'tree generated::AfterthoughtBridiTailWithoutTailTermsSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_bo_grouped_bridi_tail_without_tail_terms(&tail.0.first);
        if !tail.0.links.is_empty() {
            self.seal_branch_pending(&mut analysis);
            analysis.connected = true;
        }
        for continuation in &tail.0.links {
            let mut next =
                self.analyze_bo_grouped_bridi_tail_without_tail_terms(&continuation.bridi_tail);
            self.seal_branch_pending(&mut next);
            let offset = analysis.branches.len();
            analysis.branches.extend(next.branches);
            analysis
                .shared
                .extend(offset_shared_lists(next.shared, offset));
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.branch_frames()),
        );
        self.wrap_branches(frame, analysis)
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_afterthought_bridi_tail(
        &mut self,
        tail: &'tree generated::AfterthoughtBridiTailSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_bo_grouped_bridi_tail(&tail.0.first);
        if !tail.0.links.is_empty() {
            self.seal_branch_pending(&mut analysis);
            analysis.connected = true;
        }
        for continuation in &tail.0.links {
            let mut next = self.analyze_bo_grouped_bridi_tail(&continuation.bridi_tail);
            self.seal_branch_pending(&mut next);
            let joint = self.seal_term_slices(
                &[&continuation.tail_terms],
                AssignmentSource::SharedTailTerm,
            );
            let offset = analysis.branches.len();
            analysis.branches.extend(next.branches);
            analysis
                .shared
                .extend(offset_shared_lists(next.shared, offset));
            let destinations = 0..analysis.branches.len();
            analysis.shared.push(new!(SharedTermList {
                list: joint,
                destinations: destinations,
            }));
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.branch_frames()),
        );
        self.wrap_branches(frame, analysis)
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_bo_grouped_bridi_tail_without_tail_terms(
        &mut self,
        tail: &'tree generated::BoGroupedBridiTailWithoutTailTermsSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_simple_bridi_tail_without_tail_terms(&tail.first);
        if let Some(continuation) = tail.bo_continuation.as_deref() {
            self.seal_branch_pending(&mut analysis);
            analysis.connected = true;
            let continuation =
                GeneratedBridiTailBoJointWithoutTailTermsRef::from_joint(continuation);
            if let Some(tense_modal) = continuation.tense_modal {
                self.walk_node(tense_modal);
            }
            let mut next =
                self.analyze_bo_grouped_bridi_tail_without_tail_terms(continuation.bridi_tail);
            self.seal_branch_pending(&mut next);
            let offset = analysis.branches.len();
            analysis.branches.extend(next.branches);
            analysis
                .shared
                .extend(offset_shared_lists(next.shared, offset));
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.branch_frames()),
        );
        self.wrap_branches(frame, analysis)
    }

    #[requires(true)]
    #[ensures(true)]
    fn analyze_bo_grouped_bridi_tail(
        &mut self,
        tail: &'tree generated::BoGroupedBridiTailSyntax,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let mut analysis = self.analyze_simple_bridi_tail(&tail.first);
        if let Some(continuation) = tail.bo_continuation.as_deref() {
            self.seal_branch_pending(&mut analysis);
            analysis.connected = true;
            let continuation = GeneratedBridiTailBoJointRef::from_joint(continuation);
            if let Some(tense_modal) = continuation.tense_modal {
                self.walk_node(tense_modal);
            }
            let mut next = self.analyze_bo_grouped_bridi_tail(continuation.bridi_tail);
            self.seal_branch_pending(&mut next);
            let joint =
                self.seal_term_slices(&[continuation.tail_terms], AssignmentSource::SharedTailTerm);
            let offset = analysis.branches.len();
            analysis.branches.extend(next.branches);
            analysis
                .shared
                .extend(offset_shared_lists(next.shared, offset));
            let destinations = 0..analysis.branches.len();
            analysis.shared.push(new!(SharedTermList {
                list: joint,
                destinations: destinations,
            }));
        }
        let frame = self.add_frame(
            self.raw_for_node(tail),
            PlaceFrameKind::BridiTail,
            None,
            None,
            propagation_connective_branches(analysis.branch_frames()),
        );
        self.wrap_branches(frame, analysis)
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
                    return GeneratedBridiTailAnalysis::empty();
                };
                let relation_frame = self.analyze_relation(&selbri_tail.tail.selbri);
                let frame = self.add_frame(
                    self.raw_for_node(selbri_tail.tail),
                    PlaceFrameKind::BridiTail,
                    None,
                    None,
                    propagation_forward(relation_frame),
                );
                let terms = prefix_term_list(selbri_tail.prefixes);
                self.selbri_leaf_analysis(frame, relation_frame, terms)
            }
            generated::SimpleBridiTailWithoutTailTermsSyntax::ForethoughtSimpleBridiTailWithoutTailTerms(tail) => {
                self.analyze_forethought_bridi_connection_without_tail_terms(&tail.0)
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
                    return GeneratedBridiTailAnalysis::empty();
                };
                let relation_frame = self.analyze_relation(&selbri_tail.tail.selbri);
                // The prefix groups' terms fill places ahead of the tail's own, in source order.
                let mut slices: Vec<&[Arc<generated::TermSyntax>]> = selbri_tail
                    .prefixes
                    .iter()
                    .map(|prefix| prefix.terms.as_slice())
                    .collect();
                slices.push(&selbri_tail.tail.terms);
                let mut terms = TermList::from_slices(slices);
                if let Some(seltau_frame) = self.co_seltau_term_frame(relation_frame) {
                    // CO's seltau is an independent frame: its terms start at x2 there and
                    // never reach the leading selbri, so they number now, not with the head.
                    let list = self.seal_term_list(&terms, AssignmentSource::CoSeltauTerm);
                    let mut position = self.co_seltau_position(seltau_frame);
                    for argument in &list.arguments {
                        self.emit_argument_at(
                            seltau_frame,
                            &mut position,
                            argument,
                            argument.source,
                        );
                    }
                    terms = TermList::from_slices(Vec::new());
                }
                let frame = self.add_frame(
                    self.raw_for_node(selbri_tail.tail),
                    PlaceFrameKind::BridiTail,
                    None,
                    None,
                    propagation_forward(relation_frame),
                );
                self.selbri_leaf_analysis(frame, relation_frame, terms)
            }
            generated::SimpleBridiTailSyntax::ForethoughtSimpleBridiTail(tail) => {
                self.analyze_forethought_bridi_connection(&tail.0)
            }
        }
    }

    /// A selbri bridi tail. A connected selbri (`je`, `bo`, `ge...gi` between predicates)
    /// is a set of alternatives just like a connected bridi tail: each keeps its own BE
    /// reservations and its own position, and only the wrappers above record a union.
    #[requires(true)]
    #[ensures(ret.branches.len() == 1)]
    fn selbri_leaf_analysis(
        &mut self,
        frame: SelbriPlaceFrameId,
        relation_frame: SelbriPlaceFrameId,
        terms: TermList<'tree>,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        let alternatives = self
            .selbri_alternatives_for_frame(relation_frame)
            .into_iter()
            .map(|exits| {
                let mut blocked = [0u64; 4];
                for exit in &exits {
                    for word in 0..blocked.len() {
                        blocked[word] |= exit.blocked[word];
                    }
                }
                LeafAlternative {
                    position: new!(PlacePosition {
                        next: NextPlace::FIRST,
                        filled: blocked,
                    }),
                    exits,
                }
            })
            .collect();
        GeneratedBridiTailAnalysis {
            branches: vec![TailBranch::Leaf(TailLeaf {
                frame,
                alternatives,
            })],
            pending: if terms.is_empty() { None } else { Some(terms) },
            shared: Vec::new(),
            connected: false,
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
                let first = self.analyze_subbridi_deferred(&connection.first);
                let second = self.analyze_subbridi_deferred(&connection.first_branch.branch);
                let shared = self
                    .seal_term_slices(&[&connection.tail_terms], AssignmentSource::SharedTailTerm);
                let branches = vec![first, second];
                let destinations = 0..branches.len();
                GeneratedBridiTailAnalysis {
                    branches,
                    pending: None,
                    shared: vec![new!(SharedTermList {
                        list: shared,
                        destinations,
                    })],
                    connected: false,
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
                let first = self.analyze_subbridi_deferred(&connection.first);
                let second = self.analyze_subbridi_deferred(&connection.first_branch.branch);
                GeneratedBridiTailAnalysis {
                    branches: vec![first, second],
                    pending: None,
                    shared: Vec::new(),
                    connected: false,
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
    fn analyze_subbridi_deferred(
        &mut self,
        subbridi: &'tree generated::SubbridiSyntax,
    ) -> TailBranch {
        match subbridi {
            generated::SubbridiSyntax::BridiSubbridi(subbridi) => {
                self.analyze_predicate_deferred(&subbridi.0)
            }
            generated::SubbridiSyntax::PrenexSubbridi(subbridi) => {
                for term in &subbridi.prenex_terms {
                    self.walk_node(term);
                }
                self.analyze_subbridi_deferred(&subbridi.inner_subbridi)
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
                ) => self.analyze_bound_selbri(&continuation.trailing_selbri),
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
        if let Some(linkargs) = &unit.linkargs {
            let exits = self.assign_link_arguments(inner, linkargs);
            if !exits.is_empty() {
                self.link_exits_by_frame.insert(inner, exits);
            }
        }
        self.add_frame(
            self.raw_for_node(unit),
            PlaceFrameKind::LinkedUnit,
            None,
            Some(TanruUnitNodeId(self.raw_for_node(unit))),
            propagation_forward(inner),
        )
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
                let exits = self.assign_link_arguments(inner, &unit.linkargs);
                if !exits.is_empty() {
                    self.link_exits_by_frame.insert(inner, exits);
                }
                self.add_frame(
                    self.raw_for_node(unit),
                    PlaceFrameKind::LinkedUnit,
                    None,
                    Some(TanruUnitNodeId(self.raw_for_node(unit))),
                    propagation_forward(inner),
                )
            }
            generated::TanruUnitAtomBaseSyntax::AbstractionTanruUnit(unit) => {
                // Every abstraction, ka included, is one place for the abstraction itself.
                // Its body is a separate bridi with its own places: CLL 11.4 after 11.32
                // and 11.13 give KA one place for the property, and its parameter belongs
                // inside (11.24-32). No outer argument reaches the body, and no implicit
                // ce'u node is synthesized. Excess outer places stay raw assignments here.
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
    fn collect_term_slices(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        terms: &TermList<'tree>,
        source: AssignmentSource,
    ) {
        for term in terms.iter() {
            self.collect_term(arguments, term, source);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_term(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        term: &'tree generated::TermSyntax,
        source: AssignmentSource,
    ) {
        if let Some(simple) = GeneratedSimpleTermRef::from_term(term) {
            self.collect_simple_term(arguments, term, simple, source);
            return;
        }
        match term {
            generated::TermSyntax::PeheTermsetConnection(connection) => {
                self.collect_cehe_term(arguments, term, &connection.leading_term);
                for continuation in &connection.continuations {
                    self.collect_cehe_term(arguments, term, &continuation.trailing_term);
                }
            }
            generated::TermSyntax::TermsetGroup(group) => {
                self.collect_termset_group(arguments, term, group);
            }
            generated::TermSyntax::ConnectedTerm(connected) => {
                self.collect_connected_term(arguments, term, connected, source);
            }
            generated::TermSyntax::StagBoundTermConnection(connection) => {
                self.collect_stag_bound_term_connection(arguments, term, connection);
            }
            _ => unreachable!("term leaf conversion rejected a non-connection variant"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_cehe_term(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        outer_term: &'tree generated::TermSyntax,
        term: &'tree generated::CeheTermSyntax,
    ) {
        if let Some(simple) = GeneratedSimpleTermRef::from_cehe(term) {
            self.collect_simple_term(
                arguments,
                outer_term,
                simple,
                AssignmentSource::TermsetBranch,
            );
            return;
        }
        match term {
            generated::CeheTermSyntax::TermsetGroup(group) => {
                self.collect_termset_group(arguments, outer_term, group);
            }
            generated::CeheTermSyntax::ConnectedTerm(connected) => {
                self.collect_connected_term(
                    arguments,
                    outer_term,
                    connected,
                    AssignmentSource::TermsetBranch,
                );
            }
            generated::CeheTermSyntax::StagBoundTermConnection(connection) => {
                self.collect_stag_bound_term_connection(arguments, outer_term, connection);
            }
            _ => unreachable!("CEhE-level leaf conversion rejected a non-connection variant"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_loose_term(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        outer_term: &'tree generated::TermSyntax,
        term: &'tree generated::LooseTermSyntax,
    ) {
        if let Some(simple) = GeneratedSimpleTermRef::from_loose(term) {
            self.collect_simple_term(
                arguments,
                outer_term,
                simple,
                AssignmentSource::TermsetBranch,
            );
            return;
        }
        match term {
            generated::LooseTermSyntax::ConnectedTerm(connected) => {
                self.collect_connected_term(
                    arguments,
                    outer_term,
                    connected,
                    AssignmentSource::TermsetBranch,
                );
            }
            generated::LooseTermSyntax::StagBoundTermConnection(connection) => {
                self.collect_stag_bound_term_connection(arguments, outer_term, connection);
            }
            _ => unreachable!("loose-level leaf conversion rejected a non-connection variant"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_nonabs_term(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        outer_term: &'tree generated::TermSyntax,
        term: &'tree generated::NonabsTermSyntax,
    ) {
        if let Some(simple) = GeneratedSimpleTermRef::from_nonabs(term) {
            self.collect_simple_term(
                arguments,
                outer_term,
                simple,
                AssignmentSource::TermsetBranch,
            );
            return;
        }
        match term {
            generated::NonabsTermSyntax::ConnectedTerm(connected) => {
                self.collect_connected_term(
                    arguments,
                    outer_term,
                    connected,
                    AssignmentSource::TermsetBranch,
                );
            }
            generated::NonabsTermSyntax::StagBoundTermConnection(connection) => {
                self.collect_stag_bound_term_connection(arguments, outer_term, connection);
            }
            _ => unreachable!("nonabs-level leaf conversion rejected a non-connection variant"),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_termset_group(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        outer_term: &'tree generated::TermSyntax,
        group: &'tree generated::TermsetGroupSyntax,
    ) {
        self.collect_loose_term(arguments, outer_term, &group.leading_term);
        for continuation in &group.continuations {
            self.collect_nonabs_term(arguments, outer_term, &continuation.trailing_term);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_connected_term(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        outer_term: &'tree generated::TermSyntax,
        connected: &'tree generated::ConnectedTermSyntax,
        source: AssignmentSource,
    ) {
        self.collect_bound_term(arguments, outer_term, &connected.leading_term, source);
        for continuation in &connected.continuations {
            self.collect_bound_term(arguments, outer_term, &continuation.trailing_term, source);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_bound_term(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        outer_term: &'tree generated::TermSyntax,
        term: &'tree generated::BoundTermSyntax,
        source: AssignmentSource,
    ) {
        if let Some(simple) = GeneratedSimpleTermRef::from_bound(term) {
            self.collect_simple_term(arguments, outer_term, simple, source);
            return;
        }
        let generated::BoundTermSyntax::StagBoundTermConnection(connection) = term else {
            unreachable!("bound-term leaf conversion rejected a non-connection variant")
        };
        self.collect_stag_bound_term_connection(arguments, outer_term, connection);
    }

    /// A BO-bound term connection groups its operands, so every operand is collected in
    /// sequence exactly as the CEhE termset branches are.
    #[requires(true)]
    #[ensures(true)]
    fn collect_stag_bound_term_connection(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        outer_term: &'tree generated::TermSyntax,
        connection: &'tree generated::StagBoundTermConnectionSyntax,
    ) {
        self.collect_simple_term(
            arguments,
            outer_term,
            GeneratedSimpleTermRef::from_simple(&connection.leading_term),
            AssignmentSource::TermsetBranch,
        );
        for continuation in &connection.continuations {
            self.collect_simple_term(
                arguments,
                outer_term,
                GeneratedSimpleTermRef::from_simple(bound_term_continuation_operand(continuation)),
                AssignmentSource::TermsetBranch,
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_simple_term(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        outer_term: &'tree generated::TermSyntax,
        term: GeneratedSimpleTermRef<'tree>,
        source: AssignmentSource,
    ) {
        match term {
            GeneratedSimpleTermRef::SumtiTerm(term) => {
                self.collect_argument(arguments, outer_term, &term.0, None, source);
            }
            GeneratedSimpleTermRef::PlaceTaggedSumtiTerm(term) => {
                let slot = generated_fa_place_slot(&term.fa);
                self.collect_tagged_or_elided_argument(
                    arguments,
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
                self.collect_tagged_or_elided_argument(
                    arguments,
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
                self.collect_tagged_or_elided_argument(
                    arguments,
                    outer_term,
                    &term.sumti,
                    slot,
                    AssignmentSource::ModalTerm,
                );
            }
            GeneratedSimpleTermRef::NuhiTermset(term) => {
                for term in &term.termset {
                    self.collect_term(arguments, term, AssignmentSource::TermsetBranch);
                }
            }
            GeneratedSimpleTermRef::TaggedSumtiBeforeTagTerm(term) => self.walk_node(term),
            GeneratedSimpleTermRef::FihoiProposalAdverbialTerm(term) => self.walk_node(term),
            GeneratedSimpleTermRef::ExpSoiAdverbialTerm(term) => self.walk_node(term),
            GeneratedSimpleTermRef::NaKuTerm(term) => self.walk_node(term),
            GeneratedSimpleTermRef::BareNaTerm(term) => self.walk_node(term),
            GeneratedSimpleTermRef::GekTermset(term) => self.walk_node(term),
            GeneratedSimpleTermRef::ForethoughtTermset(term) => self.walk_node(term),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_tagged_or_elided_argument(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        term: &'tree generated::TermSyntax,
        sumti: &'tree generated::TaggedOrElidedSumtiSyntax,
        explicit_slot: Option<PlaceSlot>,
        source: AssignmentSource,
    ) {
        match sumti {
            generated::TaggedOrElidedSumtiSyntax::Sumti(sumti) => {
                self.collect_argument(arguments, term, sumti, explicit_slot, source);
            }
            generated::TaggedOrElidedSumtiSyntax::TaggedElidedSumti(sumti) => {
                self.collect_elided_argument(arguments, term, sumti, explicit_slot, source);
            }
        }
    }

    /// Walk the payload once and record the argument. Numbering happens later, against
    /// each destination branch's own position.
    #[requires(true)]
    #[ensures(true)]
    fn collect_argument(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        term: &'tree generated::TermSyntax,
        sumti: &'tree generated::SumtiSyntax,
        explicit_slot: Option<PlaceSlot>,
        source: AssignmentSource,
    ) {
        self.walk_node(sumti);
        arguments.push(new!(DeferredArgument {
            sumti: SumtiNodeId(self.raw_for_node(sumti)),
            term: Some(TermNodeId(self.raw_for_node(term))),
            explicit_slot: explicit_slot,
            source: source,
            blocks: generated_sumti_spine_cmavo(sumti) != Some(Cmavo::Cehu),
        }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_elided_argument(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        term: &'tree generated::TermSyntax,
        sumti: &'tree generated::TaggedElidedSumtiSyntax,
        explicit_slot: Option<PlaceSlot>,
        source: AssignmentSource,
    ) {
        arguments.push(new!(DeferredArgument {
            sumti: SumtiNodeId(self.raw_for_elided_sumti(sumti)),
            term: Some(TermNodeId(self.raw_for_node(term))),
            explicit_slot: explicit_slot,
            source: source,
            blocks: true,
        }));
    }

    /// Visit a list's payloads once, where the pass used to assign it, and seal it for
    /// numbering after the enclosing heads.
    #[requires(true)]
    #[ensures(true)]
    fn seal_term_slices(
        &mut self,
        slices: &[&'tree [Arc<generated::TermSyntax>]],
        source: AssignmentSource,
    ) -> SealedList {
        let terms = TermList::from_slices(slices.to_vec());
        self.seal_term_list(&terms, source)
    }

    #[requires(true)]
    #[ensures(true)]
    fn seal_term_list(&mut self, terms: &TermList<'tree>, source: AssignmentSource) -> SealedList {
        let mut arguments = Vec::new();
        self.collect_term_slices(&mut arguments, terms, source);
        SealedList { arguments }
    }

    #[requires(true)]
    #[ensures(pending.is_none())]
    fn seal_pending(
        &mut self,
        pending: &mut Option<TermList<'tree>>,
        source: AssignmentSource,
    ) -> SealedList {
        let mut arguments = Vec::new();
        if let Some(terms) = pending.take() {
            self.collect_term_slices(&mut arguments, &terms, source);
        }
        SealedList { arguments }
    }

    /// A connection consumes the lists its operands bubbled up: they number at the
    /// operand's own frame, after that operand's nested lists.
    #[requires(true)]
    #[ensures(analysis.pending.is_none())]
    fn seal_branch_pending(&mut self, analysis: &mut GeneratedBridiTailAnalysis<'tree>) {
        if analysis.pending.is_none() {
            return;
        }
        let list = self.seal_pending(&mut analysis.pending, AssignmentSource::SequentialTerm);
        let destinations = 0..analysis.branches.len();
        analysis.shared.push(new!(SharedTermList {
            list: list,
            destinations: destinations,
        }));
    }

    /// Wrap a tail's alternatives in the connection frame built over them.
    #[requires(true)]
    #[ensures(ret.branches.len() == 1)]
    fn wrap_branches(
        &mut self,
        frame: SelbriPlaceFrameId,
        analysis: GeneratedBridiTailAnalysis<'tree>,
    ) -> GeneratedBridiTailAnalysis<'tree> {
        GeneratedBridiTailAnalysis {
            branches: vec![TailBranch::Group(TailGroup {
                frame,
                branches: analysis.branches,
                head: None,
                shared: analysis.shared,
                sealed: None,
            })],
            pending: analysis.pending,
            shared: Vec::new(),
            connected: analysis.connected,
        }
    }

    /// BE starts at x2 and every BEI continues the previous link's exit. An outer BE
    /// over a group that already has links continues those inner exits too, so the
    /// inner reservations are not lost (CLL 5.64, 5.66-71). The chain's blocking places
    /// and its last fill travel together to the branch that owns it.
    #[requires(true)]
    #[ensures(true)]
    fn assign_link_arguments(
        &mut self,
        frame: SelbriPlaceFrameId,
        linkargs: &'tree generated::LinkargsSyntax,
    ) -> Vec<LinkExit> {
        // Walk the payloads once, then number them against each inner exit.
        let mut arguments = Vec::new();
        let mut assigned_any = false;
        if let Some(link) = GeneratedLinkedSumtiRef::from_linked_term(&linkargs.first_link) {
            assigned_any |= self.collect_linked_sumti(&mut arguments, link);
        }
        for link in &linkargs.bei_links {
            if let Some(link) = GeneratedLinkedSumtiRef::from_linked_term(&link.link) {
                assigned_any |= self.collect_linked_sumti(&mut arguments, link);
            }
        }
        if !assigned_any {
            return Vec::new();
        }
        let inner = self.link_exits_for_frame(frame);
        let seeds: Vec<Option<LinkExit>> = if inner.is_empty() {
            vec![None]
        } else {
            inner.into_iter().map(Some).collect()
        };
        let mut exits = Vec::new();
        for seed in seeds {
            let mut exit = seed.unwrap_or(new!(LinkExit {
                blocked: [0; 4],
                last: None,
            }));
            let mut position = PlacePosition::empty().with_next(exit.resume());
            for word in 0..position.filled.len() {
                position = position.with_filled_word(word, exit.blocked[word]);
            }
            for argument in &arguments {
                let Some(slot) =
                    self.emit_argument_at(frame, &mut position, argument, argument.source)
                else {
                    break;
                };
                exit = exit.record(slot, argument.blocks);
            }
            exits.push(exit);
        }
        exits
    }

    /// Collect one link's arguments, walking its payload once. Returns whether the link
    /// contributes an argument at all.
    #[requires(true)]
    #[ensures(true)]
    fn collect_linked_sumti(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        link: GeneratedLinkedSumtiRef<'tree>,
    ) -> bool {
        match link {
            GeneratedLinkedSumtiRef::Plain(link) => {
                self.collect_link_argument(arguments, &link.0, None);
                true
            }
            GeneratedLinkedSumtiRef::PlaceTagged(link) => {
                self.collect_link_tagged_or_elided(
                    arguments,
                    &link.sumti,
                    generated_fa_place_slot(&link.fa),
                );
                true
            }
            GeneratedLinkedSumtiRef::TenseTagged(link) => {
                self.walk_node(&link.tense_modal);
                self.collect_link_tagged_or_elided(
                    arguments,
                    &link.sumti,
                    Some(modal_slot(Some(
                        self.raw_for_node(link.tense_modal.as_ref()),
                    ))),
                );
                true
            }
            GeneratedLinkedSumtiRef::FullTerm(term) => {
                let mut collector = LinkedNormalTermCollector {
                    builder: self,
                    arguments: Vec::new(),
                };
                generated::TreeWalkable::walk_with(term, &mut collector);
                let assigned = !collector.arguments.is_empty();
                arguments.extend(collector.arguments);
                assigned
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_link_tagged_or_elided(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        sumti: &'tree generated::TaggedOrElidedSumtiSyntax,
        explicit_slot: Option<PlaceSlot>,
    ) {
        match sumti {
            generated::TaggedOrElidedSumtiSyntax::Sumti(sumti) => {
                self.collect_link_argument(arguments, sumti, explicit_slot);
            }
            generated::TaggedOrElidedSumtiSyntax::TaggedElidedSumti(sumti) => {
                arguments.push(new!(DeferredArgument {
                    sumti: SumtiNodeId(self.raw_for_elided_sumti(sumti)),
                    term: None,
                    explicit_slot: explicit_slot,
                    source: AssignmentSource::LinkedSumti,
                    blocks: true,
                }));
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_link_argument(
        &mut self,
        arguments: &mut Vec<DeferredArgument>,
        sumti: &'tree generated::SumtiSyntax,
        explicit_slot: Option<PlaceSlot>,
    ) {
        self.walk_node(sumti);
        arguments.push(new!(DeferredArgument {
            sumti: SumtiNodeId(self.raw_for_node(sumti)),
            term: None,
            explicit_slot: explicit_slot,
            source: AssignmentSource::LinkedSumti,
            blocks: generated_sumti_spine_cmavo(sumti) != Some(Cmavo::Cehu),
        }));
    }

    /// Advance one argument against a single position, without recording anything. The
    /// caller supplies the frame that an exhaustion is reported against.
    #[requires(true)]
    #[ensures(ret.is_some() || self.error.is_some())]
    fn advance_argument(
        &mut self,
        frame: SelbriPlaceFrameId,
        position: &mut PlacePosition,
        argument: &DeferredArgument,
    ) -> Option<PlaceSlot> {
        if self.error.is_some() {
            return None;
        }
        let Some((slot, next)) = advance_place(*position, argument.explicit_slot) else {
            self.error = Some(ReferenceAnalysisError::NumberedPlaceExhausted { frame });
            return None;
        };
        *position = next;
        Some(slot)
    }

    /// Number and emit one argument against a single frame's position. The link chain and
    /// CO's independent seltau use this directly; branch lists use the recursive emission.
    #[requires(true)]
    #[ensures(ret.is_some() || self.error.is_some())]
    fn emit_argument_at(
        &mut self,
        frame: SelbriPlaceFrameId,
        position: &mut PlacePosition,
        argument: &DeferredArgument,
        source: AssignmentSource,
    ) -> Option<PlaceSlot> {
        let slot = self.advance_argument(frame, position, argument)?;
        self.add_assignment(frame, slot, argument.sumti, argument.term, source, None);
        Some(slot)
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
        let id = SelbriPlaceFrameId(self.frames.len());
        self.frames.push(new!(SelbriPlaceFrame {
            id: id,
            node: node,
            kind: kind,
            selbri: selbri,
            tanru_unit: tanru_unit,
            propagation: propagation,
        }));
        self.frame_ids_by_node.entry(node).or_default().push(id);
        id
    }

    /// Record an assignment and propagate it down the frame mapping. `paths`, when given,
    /// are the selbri alternatives that produced this slot; a connective frame below the
    /// origin then receives it only if one of those alternatives lies below it.
    #[requires(true)]
    #[ensures(true)]
    fn add_assignment(
        &mut self,
        frame: SelbriPlaceFrameId,
        slot: PlaceSlot,
        sumti: SumtiNodeId,
        term: Option<TermNodeId>,
        source: AssignmentSource,
        paths: Option<&[usize]>,
    ) {
        let mut visited = HashSet::new();
        self.add_assignment_recursive(frame, slot, sumti, term, source, paths, &mut visited);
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
        paths: Option<&[usize]>,
        visited: &mut HashSet<(SelbriPlaceFrameId, PlaceSlot)>,
    ) {
        if !visited.insert((frame, slot)) {
            return;
        }
        self.push_assignment(frame, slot, sumti, term, source);
        self.propagate_assignment(frame, slot, sumti, term, source, paths, visited);
    }

    /// Record one assignment and its lookup entries without propagating. A group frame
    /// uses this for the union of its branches' slots: each branch already received the
    /// slot its own position produced, so propagating the union would send a slot down a
    /// path that never produced it.
    #[requires(true)]
    #[ensures(true)]
    fn push_assignment(
        &mut self,
        frame: SelbriPlaceFrameId,
        slot: PlaceSlot,
        sumti: SumtiNodeId,
        term: Option<TermNodeId>,
        source: AssignmentSource,
    ) {
        let id = SumtiPlaceAssignmentId(self.assignments.len());
        self.assignments.push(new!(SumtiPlaceAssignment {
            id: id,
            frame: frame,
            slot: slot,
            sumti: sumti,
            term: term,
            source: source,
        }));
        self.assignment_ids_by_sumti
            .entry(sumti)
            .or_default()
            .push(id);
        if let Some(term) = term {
            self.assignment_ids_by_term
                .entry(term)
                .or_default()
                .push(id);
        }
        self.assignment_ids_by_frame
            .entry(frame)
            .or_default()
            .push(id);
        self.assignment_ids_by_frame_slot
            .entry((frame, slot))
            .or_default()
            .push(id);
    }

    #[requires(true)]
    #[ensures(true)]
    fn propagate_assignment(
        &mut self,
        frame: SelbriPlaceFrameId,
        slot: PlaceSlot,
        sumti: SumtiNodeId,
        term: Option<TermNodeId>,
        source: AssignmentSource,
        paths: Option<&[usize]>,
        visited: &mut HashSet<(SelbriPlaceFrameId, PlaceSlot)>,
    ) {
        let Some(frame_data) = self.frames.get(frame.0).cloned() else {
            return;
        };
        match frame_data.into_data().propagation {
            PlaceFramePropagation::None => {}
            PlaceFramePropagation::Forward { inner } => self.add_assignment_recursive(
                inner,
                slot,
                sumti,
                term,
                propagated_assignment_source(source),
                paths,
                visited,
            ),
            PlaceFramePropagation::Conversion {
                inner,
                converted_place,
            } => self.add_assignment_recursive(
                inner,
                convert_slot(slot, converted_place),
                sumti,
                term,
                propagated_assignment_source(source),
                paths,
                visited,
            ),
            PlaceFramePropagation::Jai { inner } => match slot {
                PlaceSlot::Fai => self.add_assignment_recursive(
                    inner,
                    numbered_slot(NonZeroU8::new(1).expect("literal is non-zero")),
                    sumti,
                    term,
                    propagated_assignment_source(source),
                    paths,
                    visited,
                ),
                PlaceSlot::Numbered(place) if place.get() > 1 => self.add_assignment_recursive(
                    inner,
                    numbered_slot(place),
                    sumti,
                    term,
                    propagated_assignment_source(source),
                    paths,
                    visited,
                ),
                PlaceSlot::Numbered(_) | PlaceSlot::Modal(_) | PlaceSlot::PlaceQuestion => {}
            },
            PlaceFramePropagation::ConnectiveBranches { branches } => {
                for branch in branches {
                    // A connected selbri is a set of alternatives: a slot travels only
                    // into the branches whose own position produced it.
                    if let Some(paths) = paths
                        && let Some(range) = self.selbri_branch_ranges.get(&branch)
                        && !paths.iter().any(|path| range.contains(path))
                    {
                        continue;
                    }
                    self.add_assignment_recursive(
                        branch,
                        slot,
                        sumti,
                        term,
                        propagated_assignment_source(source),
                        paths,
                        visited,
                    );
                }
            }
            PlaceFramePropagation::Compound { head, .. } => self.add_assignment_recursive(
                head,
                slot,
                sumti,
                term,
                propagated_assignment_source(source),
                paths,
                visited,
            ),
            PlaceFramePropagation::Co { leading, .. } => self.add_assignment_recursive(
                leading,
                slot,
                sumti,
                term,
                propagated_assignment_source(source),
                paths,
                visited,
            ),
        }
    }

    /// Run every head, outermost first: a subbridi's own leading terms number after the
    /// terms its enclosing predicate shares with it.
    #[requires(true)]
    #[ensures(true)]
    fn apply_branch_heads(&mut self, branch: &mut TailBranch) {
        if self.error.is_some() {
            return;
        }
        let head = match branch {
            TailBranch::Group(group) => group.head.take(),
            TailBranch::Leaf(_) => return,
        };
        if let Some(list) = head {
            for argument in &list.arguments {
                self.emit_argument(branch, argument, true);
            }
        }
        if let TailBranch::Group(group) = branch {
            for child in &mut group.branches {
                self.apply_branch_heads(child);
            }
        }
    }

    /// Run the saved lists in group order: a branch's own lists before the joint that
    /// shares terms with it. Each selbri alternative enters its own terms at x2 or later,
    /// resuming from its own link exit and skipping the places the head filled
    /// (CLL 2.17-20, 5.64).
    #[requires(true)]
    #[ensures(true)]
    fn apply_branch_lists(&mut self, branch: &mut TailBranch) {
        if self.error.is_some() {
            return;
        }
        if let TailBranch::Group(group) = branch {
            for child in &mut group.branches {
                self.apply_branch_lists(child);
            }
        }
        if let TailBranch::Leaf(leaf) = branch {
            for alternative in &mut leaf.alternatives {
                alternative.position = alternative.position.next_at_least(NextPlace::SECOND);
                if let Some(exit) = alternative.exits.last() {
                    alternative.position = alternative.position.resume_at(exit.resume());
                }
            }
        }
        let sealed = match branch {
            TailBranch::Group(group) => group.sealed.take(),
            TailBranch::Leaf(_) => None,
        };
        if let Some(list) = sealed {
            for argument in &list.arguments {
                self.emit_argument(branch, argument, true);
            }
        }
        let shared = match branch {
            TailBranch::Group(group) => std::mem::take(&mut group.shared),
            TailBranch::Leaf(_) => return,
        };
        if let TailBranch::Group(group) = branch {
            for shared_list in &shared {
                let destinations = &mut group.branches[shared_list.destinations.clone()];
                for argument in &shared_list.list.arguments {
                    for child in destinations.iter_mut() {
                        self.emit_argument(child, argument, true);
                    }
                }
            }
        }
    }

    /// Emit one argument across a branch subtree and return the distinct slots it took,
    /// in source order. A leaf numbers each selbri alternative against its own position
    /// and sends a slot only down the alternatives that produced it; a group records the
    /// union on its own frame without propagating.
    #[requires(true)]
    #[ensures(true)]
    fn emit_argument(
        &mut self,
        branch: &mut TailBranch,
        argument: &DeferredArgument,
        origin: bool,
    ) -> Vec<PlaceSlot> {
        if self.error.is_some() {
            return Vec::new();
        }
        let source = if origin {
            argument.source
        } else {
            propagated_assignment_source(argument.source)
        };
        match branch {
            TailBranch::Leaf(leaf) => {
                let mut slots: Vec<PlaceSlot> = Vec::new();
                let mut producers: Vec<Vec<usize>> = Vec::new();
                for (index, alternative) in leaf.alternatives.iter_mut().enumerate() {
                    let Some(slot) =
                        self.advance_argument(leaf.frame, &mut alternative.position, argument)
                    else {
                        continue;
                    };
                    match slots.iter().position(|existing| *existing == slot) {
                        Some(at) => producers[at].push(index),
                        None => {
                            slots.push(slot);
                            producers.push(vec![index]);
                        }
                    }
                }
                for (slot, paths) in slots.iter().zip(&producers) {
                    self.add_assignment(
                        leaf.frame,
                        *slot,
                        argument.sumti,
                        argument.term,
                        source,
                        Some(paths),
                    );
                }
                slots
            }
            TailBranch::Group(group) => {
                let mut slots: Vec<PlaceSlot> = Vec::new();
                for child in &mut group.branches {
                    for slot in self.emit_argument(child, argument, false) {
                        if !slots.contains(&slot) {
                            slots.push(slot);
                        }
                    }
                }
                for slot in &slots {
                    self.push_assignment(group.frame, *slot, argument.sumti, argument.term, source);
                }
                slots
            }
        }
    }

    /// The BE reservations below a selbri frame, flattened over its alternatives and
    /// mapped into this frame's own coordinates. Used where a single reservation row is
    /// enough: seeding an outer BE chain and numbering CO's independent seltau.
    #[requires(true)]
    #[ensures(true)]
    fn link_exits_for_frame(&mut self, frame: SelbriPlaceFrameId) -> Vec<LinkExit> {
        self.selbri_alternatives_for_frame(frame)
            .into_iter()
            .flatten()
            .collect()
    }

    /// One entry per selbri alternative below `frame`, in source order, each carrying
    /// only its own BE reservations. A conversion or a `jai` wrapper maps the
    /// reservations that cross it; connected selbri branches stay separate, so nothing
    /// here unions one branch's blockers into another's or takes their maximum.
    ///
    /// Also records, for every connective frame below `frame`, the contiguous run of
    /// alternatives it covers, so an assignment can travel only the branches that
    /// produced its slot.
    #[requires(true)]
    #[ensures(true)]
    fn selbri_alternatives_for_frame(&mut self, frame: SelbriPlaceFrameId) -> Vec<Vec<LinkExit>> {
        let mut alternatives = Vec::new();
        self.collect_selbri_alternatives(frame, &mut alternatives);
        alternatives
    }

    #[requires(true)]
    #[ensures(true)]
    fn collect_selbri_alternatives(
        &mut self,
        frame: SelbriPlaceFrameId,
        alternatives: &mut Vec<Vec<LinkExit>>,
    ) {
        let start = alternatives.len();
        let own = self
            .link_exits_by_frame
            .get(&frame)
            .cloned()
            .unwrap_or_default();
        let Some(frame_data) = self.frames.get(frame.0).cloned() else {
            alternatives.push(own);
            return;
        };
        match frame_data.into_data().propagation {
            PlaceFramePropagation::None => alternatives.push(own),
            PlaceFramePropagation::Forward { inner }
            | PlaceFramePropagation::Compound { head: inner, .. }
            | PlaceFramePropagation::Co { leading: inner, .. } => {
                self.collect_selbri_alternatives(inner, alternatives);
                for exits in &mut alternatives[start..] {
                    exits.extend(own.iter().copied());
                }
            }
            PlaceFramePropagation::Conversion {
                inner,
                converted_place,
            } => {
                self.collect_selbri_alternatives(inner, alternatives);
                for exits in &mut alternatives[start..] {
                    let mapped: Vec<LinkExit> = exits
                        .iter()
                        .map(|exit| exit.map_conversion(converted_place))
                        .collect();
                    *exits = mapped;
                    exits.extend(own.iter().copied());
                }
            }
            PlaceFramePropagation::Jai { inner } => {
                self.collect_selbri_alternatives(inner, alternatives);
                for exits in &mut alternatives[start..] {
                    let mapped: Vec<LinkExit> = exits.iter().map(|exit| exit.map_jai()).collect();
                    *exits = mapped;
                    exits.extend(own.iter().copied());
                }
            }
            PlaceFramePropagation::ConnectiveBranches { branches } => {
                for branch in branches {
                    let child_start = alternatives.len();
                    self.collect_selbri_alternatives(branch, alternatives);
                    self.selbri_branch_ranges
                        .insert(branch, child_start..alternatives.len());
                }
                for exits in &mut alternatives[start..] {
                    exits.extend(own.iter().copied());
                }
                self.selbri_branch_ranges
                    .insert(frame, start..alternatives.len());
            }
        }
    }

    /// The position CO's seltau numbers its own terms against: x2 or later, resuming
    /// from the seltau's own BE exits. The seltau is independent of the enclosing head,
    /// and nothing outside its own frame tree seeds it.
    #[requires(true)]
    #[ensures(ret.next >= NextPlace::SECOND)]
    fn co_seltau_position(&mut self, frame: SelbriPlaceFrameId) -> PlacePosition {
        let exits = self.link_exits_for_frame(frame);
        let mut position = PlacePosition::empty().with_next(NextPlace::SECOND);
        for exit in &exits {
            for word in 0..position.filled.len() {
                position = position.with_filled_word(word, exit.blocked[word]);
            }
        }
        if let Some(exit) = exits.last() {
            position = position.resume_at(exit.resume());
        }
        position
    }

    #[requires(true)]
    #[ensures(true)]
    fn co_seltau_term_frame(&self, frame: SelbriPlaceFrameId) -> Option<SelbriPlaceFrameId> {
        let frame_data = self.frames.get(frame.0)?;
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
    fn walk_text_quote(&mut self, _node: &'tree generated::TextQuoteSyntax) {
        // Direct quote-as-paragraph nodes were not reached by the old
        // place-analysis recursion. Quoted sumti still descend through the
        // explicit `walk_quote` override below.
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

/// Collect a Full link's normal-term payload with the shared linked-argument traversal.
/// The generated walker supplies connection/termset order. Leaf overrides stop at semantic
/// boundaries: terms inside an argument sumti, a tag's FIhO bridi, or an adverbial have their
/// own frames, not the frame of the enclosing BE. There is no manufactured TermSyntax/TermNodeId.
#[invariant(true)]
struct LinkedNormalTermCollector<'pass, 'index, 'tree> {
    builder: &'pass mut GeneratedPlaceAnalysisBuilder<'index, 'tree>,
    arguments: Vec<DeferredArgument>,
}

impl<'tree> generated::TreeWalker<'tree> for LinkedNormalTermCollector<'_, '_, 'tree> {
    #[requires(true)]
    #[ensures(true)]
    fn walk_sumti_term(&mut self, node: &'tree generated::SumtiTermSyntax) {
        self.builder
            .collect_link_argument(&mut self.arguments, &node.0, None);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_place_tagged_sumti_term(&mut self, node: &'tree generated::PlaceTaggedSumtiTermSyntax) {
        self.builder.collect_link_tagged_or_elided(
            &mut self.arguments,
            &node.sumti,
            generated_fa_place_slot(&node.fa),
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_nonabs_tagged_sumti_term(
        &mut self,
        node: &'tree generated::NonabsTaggedSumtiTermSyntax,
    ) {
        self.builder.walk_node(&node.tense_modal);
        let slot = modal_slot(Some(self.builder.raw_for_node(node.tense_modal.as_ref())));
        self.builder
            .collect_link_tagged_or_elided(&mut self.arguments, &node.sumti, Some(slot));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_tagged_sumti_term(&mut self, node: &'tree generated::TaggedSumtiTermSyntax) {
        self.builder.walk_node(&node.tense_modal);
        let slot = modal_slot(Some(self.builder.raw_for_node(node.tense_modal.as_ref())));
        self.builder
            .collect_link_tagged_or_elided(&mut self.arguments, &node.sumti, Some(slot));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_elided_nahe_fiho_tag_term(
        &mut self,
        node: &'tree generated::ElidedNaheFihoTagTermSyntax,
    ) {
        self.builder.walk_node(&node.tense_modal);
        let slot = modal_slot(Some(self.builder.raw_for_node(node.tense_modal.as_ref())));
        self.builder
            .collect_link_tagged_or_elided(&mut self.arguments, &node.sumti, Some(slot));
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_tagged_sumti_before_tag_term(
        &mut self,
        node: &'tree generated::TaggedSumtiBeforeTagTermSyntax,
    ) {
        self.builder.walk_node(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_fihoi_proposal_adverbial_term(
        &mut self,
        node: &'tree generated::FihoiProposalAdverbialTermSyntax,
    ) {
        self.builder.walk_node(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_exp_soi_adverbial_term(&mut self, node: &'tree generated::ExpSoiAdverbialTermSyntax) {
        self.builder.walk_node(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_na_ku_term(&mut self, node: &'tree generated::NaKuTermSyntax) {
        self.builder.walk_node(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_bare_na_term(&mut self, node: &'tree generated::BareNaTermSyntax) {
        self.builder.walk_node(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_gek_termset(&mut self, node: &'tree generated::GekTermsetSyntax) {
        self.builder.walk_node(node);
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_forethought_termset(&mut self, node: &'tree generated::ForethoughtTermsetSyntax) {
        self.builder.walk_node(node);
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
        // A modifier's internal terms belong to that modifier, not to the BE chain.
        self.builder.walk_node(node);
    }
}

/// The place structure of a bridi tail: its alternatives in source order, the lists a
/// joint shares with a range of them, and the term lists that bubbled up from a single
/// alternative without a connection to consume them. Nothing here is numbered yet; the
/// enclosing head runs first.
#[derive(Debug)]
#[invariant(true)]
struct GeneratedBridiTailAnalysis<'tree> {
    branches: Vec<TailBranch>,
    shared: Vec<SharedTermList>,
    pending: Option<TermList<'tree>>,
    /// Whether a GIhA, BO, KE or interval joint consumed branch cursors. A bare
    /// forethought connection does not, and its head stays a sequential term.
    connected: bool,
}

/// A sealed list and the contiguous run of branches it applies to. Storing the list once
/// with a range keeps a joint's tail terms from being copied per branch.
#[invariant(destinations.start <= destinations.end)]
#[derive(Debug)]
struct SharedTermList {
    list: SealedList,
    destinations: std::ops::Range<usize>,
}

#[requires(true)]
#[ensures(true)]
#[expensive_ensures(ret.iter().all(|shared| shared.destinations.start >= offset))]
fn offset_shared_lists(shared: Vec<SharedTermList>, offset: usize) -> Vec<SharedTermList> {
    shared
        .into_iter()
        .map(|shared| {
            let data = shared.into_data();
            new!(SharedTermList {
                list: data.list,
                destinations: data.destinations.start + offset..data.destinations.end + offset,
            })
        })
        .collect()
}

impl<'tree> GeneratedBridiTailAnalysis<'tree> {
    #[requires(true)]
    #[ensures(ret.branches.is_empty() && ret.pending.is_none() && ret.shared.is_empty())]
    fn empty() -> Self {
        Self {
            branches: Vec::new(),
            shared: Vec::new(),
            pending: None,
            connected: false,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn branch_frames(&self) -> Vec<SelbriPlaceFrameId> {
        self.branches.iter().map(TailBranch::frame).collect()
    }
}

impl TailBranch {
    #[requires(true)]
    #[ensures(true)]
    fn frame(&self) -> SelbriPlaceFrameId {
        match self {
            TailBranch::Leaf(leaf) => leaf.frame,
            TailBranch::Group(group) => group.frame,
        }
    }
}

/// One alternative of a bridi tail. A leaf is a selbri with its own place position; a
/// group is a connection frame whose nested alternatives share lists.
#[invariant(::Leaf(_) => true)]
#[invariant(::Group(_) => true)]
#[derive(Debug)]
enum TailBranch {
    Leaf(TailLeaf),
    Group(TailGroup),
}

/// A selbri bridi tail: the frame that receives its assignments and one position per
/// selbri alternative. A selbri with no connection has exactly one alternative.
#[derive(Debug)]
#[invariant(true)]
struct TailLeaf {
    frame: SelbriPlaceFrameId,
    alternatives: Vec<LeafAlternative>,
}

/// One selbri alternative's running position and its own BE reservations, already mapped
/// into the leaf's coordinates.
#[derive(Debug)]
#[invariant(true)]
struct LeafAlternative {
    position: PlacePosition,
    exits: Vec<LinkExit>,
}

/// A connection frame, or a subbridi predicate's own frame. `head` is a predicate's
/// leading terms, `shared` a joint's tail terms applied to every branch, and `sealed`
/// the lists that a connection consumed at this frame.
#[derive(Debug)]
#[invariant(true)]
struct TailGroup {
    frame: SelbriPlaceFrameId,
    branches: Vec<TailBranch>,
    head: Option<SealedList>,
    shared: Vec<SharedTermList>,
    sealed: Option<SealedList>,
}

/// A borrowed run of term slices in source order. The slices are the grammar's own
/// lists, so a prefix run and a tail run concatenate without copying a term.
#[invariant(true)]
#[expensive_invariant(slices.iter().all(|slice| !slice.is_empty()))]
#[derive(Debug, Clone)]
struct TermList<'tree> {
    slices: Vec<&'tree [Arc<generated::TermSyntax>]>,
}

impl<'tree> TermList<'tree> {
    #[requires(true)]
    #[ensures(true)]
    #[expensive_ensures(ret.slices.iter().all(|slice| !slice.is_empty()))]
    fn from_slices(slices: Vec<&'tree [Arc<generated::TermSyntax>]>) -> Self {
        new!(TermList {
            slices: slices
                .into_iter()
                .filter(|slice| !slice.is_empty())
                .collect(),
        })
    }

    #[requires(true)]
    #[ensures(ret == self.slices.is_empty())]
    fn is_empty(&self) -> bool {
        self.slices.is_empty()
    }

    #[requires(true)]
    #[ensures(true)]
    fn iter(&self) -> impl Iterator<Item = &'tree generated::TermSyntax> + use<'tree, '_> {
        self.slices
            .iter()
            .flat_map(|slice| slice.iter().map(Arc::as_ref))
    }
}

/// The prefix groups' own term slices, in source order.
#[requires(true)]
#[ensures(true)]
fn prefix_term_list(prefixes: &[Arc<generated::ExpTailTermsPrefixSyntax>]) -> TermList<'_> {
    TermList::from_slices(
        prefixes
            .iter()
            .map(|prefix| prefix.terms.as_slice())
            .collect(),
    )
}

/// One argument reached by a term traversal, with everything numbering needs. The
/// payload is walked once when the argument is collected, not once per destination.
#[invariant(term.is_none() == matches!(source, AssignmentSource::LinkedSumti))]
#[derive(Debug, Clone)]
struct DeferredArgument {
    sumti: SumtiNodeId,
    term: Option<TermNodeId>,
    explicit_slot: Option<PlaceSlot>,
    source: AssignmentSource,
    blocks: bool,
}

/// A term list whose payloads have been visited once, waiting for branch positions.
#[derive(Debug, Clone)]
#[invariant(true)]
struct SealedList {
    arguments: Vec<DeferredArgument>,
}

/// One BE/BEI chain's reservation: the numbered places its links block for the
/// predicate's own terms, and the last place the chain filled. `ce'u` advances the
/// chain locally but never blocks a place here.
///
/// The resume point is derived from the last fill rather than stored, because a
/// conversion maps the fill and the resume has to follow it: `te ke klama be ta bei ti
/// be'o ke'e` fills inner x2 and x3, which are outer x2 and x1, so the outer terms
/// resume at outer x3, not at the inner cursor's x4 (CLL 5.70).
#[invariant(blocked[0] & 1 == 0, "bit zero is not a place")]
#[derive(Debug, Clone, Copy)]
struct LinkExit {
    blocked: [u64; 4],
    last: Option<NonZeroU8>,
}

impl LinkExit {
    #[requires(true)]
    #[ensures(ret == self.last.map_or(NextPlace::SECOND, NextPlace::after))]
    fn resume(&self) -> NextPlace {
        self.last.map_or(NextPlace::SECOND, NextPlace::after)
    }

    /// Record one link fill. A nonblocking fill (`ce'u`) still advances the chain.
    #[requires(true)]
    #[ensures(match slot.numbered_index() {
        Some(place) => ret.last == Some(NonZeroU8::new(place).expect("numbered place")),
        None => ret.last == self.last,
    })]
    #[ensures(ret.blocked.iter().zip(self.blocked.iter()).all(|(new, old)| new & old == *old))]
    fn record(self, slot: PlaceSlot, blocks: bool) -> Self {
        let mut data = self.into_data();
        if let Some(place) = slot.numbered_index() {
            let place = NonZeroU8::new(place).expect("numbered place");
            data.last = Some(place);
            if blocks {
                let (word, bit) = place_bit(place);
                data.blocked[word] |= bit;
            }
        }
        Self::from_data(data)
    }

    /// Express the reservation in the coordinates of a `se`/`te`/`ve`/`xe` wrapper,
    /// which swaps x1 with the converted place and leaves every other place alone.
    #[requires(true)]
    #[ensures(ret.blocked[0] & 1 == 0)]
    fn map_conversion(self, converted_place: NonZeroU8) -> Self {
        if converted_place == NonZeroU8::MIN {
            return self;
        }
        let (word_one, bit_one) = place_bit(NonZeroU8::MIN);
        let (word_other, bit_other) = place_bit(converted_place);
        let mut blocked = self.blocked;
        let had_one = blocked[word_one] & bit_one != 0;
        let had_other = blocked[word_other] & bit_other != 0;
        blocked[word_one] &= !bit_one;
        blocked[word_other] &= !bit_other;
        if had_one {
            blocked[word_other] |= bit_other;
        }
        if had_other {
            blocked[word_one] |= bit_one;
        }
        let last = self.last.map(|place| {
            let PlaceSlot::Numbered(mapped) = convert_slot(numbered_slot(place), converted_place)
            else {
                unreachable!("a numbered place converts to a numbered place")
            };
            mapped
        });
        new!(LinkExit {
            blocked: blocked,
            last: last,
        })
    }

    /// Express the reservation in the coordinates of a `jai` wrapper. Inner x1 becomes
    /// the outer `fai`, which is not a numbered place, so it blocks nothing and leaves
    /// the outer terms starting at x2.
    #[requires(true)]
    #[ensures(ret.blocked[0] & 1 == 0 && ret.last.is_none_or(|place| place.get() > 1))]
    fn map_jai(self) -> Self {
        let mut blocked = self.blocked;
        let (word, bit) = place_bit(NonZeroU8::MIN);
        blocked[word] &= !bit;
        let last = self.last.filter(|place| place.get() > 1);
        new!(LinkExit {
            blocked: blocked,
            last: last,
        })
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

/// The next candidate place and the places already filled, with no frame attached.
/// Bit n of `filled` stands for xn, so bit 0 is never a place. `next` may point at a
/// filled place until a lookup skips it.
#[invariant(filled[0] & 1 == 0, "bit zero is not a place")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PlacePosition {
    next: NextPlace,
    filled: [u64; 4],
}

#[requires(true)]
#[ensures(ret.0 < 4 && ret.1 != 0)]
fn place_bit(place: NonZeroU8) -> (usize, u64) {
    let index = usize::from(place.get());
    (index / 64, 1u64 << (index % 64))
}

/// Whether every place in `from..to` is already filled. Four words, so it is cheap
/// enough for the ordinary contracts that state the first-clear-bit rule.
#[requires(from >= 1 && from <= to)]
#[ensures(true)]
fn places_filled_between(filled: &[u64; 4], from: u8, to: u8) -> bool {
    if from >= to {
        return true;
    }
    let lo = usize::from(from);
    let hi = usize::from(to);
    for word in lo / 64..=(hi - 1) / 64 {
        let start_bit = if word == lo / 64 { lo % 64 } else { 0 };
        let end_bit = if word == (hi - 1) / 64 {
            (hi - 1) % 64 + 1
        } else {
            64
        };
        let mut mask = u64::MAX << start_bit;
        if end_bit < 64 {
            mask &= u64::MAX >> (64 - end_bit);
        }
        if filled[word] & mask != mask {
            return false;
        }
    }
    true
}

impl PlacePosition {
    #[requires(true)]
    #[ensures(ret.next == NextPlace::FIRST && ret.filled == [0; 4])]
    fn empty() -> Self {
        new!(PlacePosition {
            next: NextPlace::FIRST,
            filled: [0; 4],
        })
    }

    #[requires(true)]
    #[ensures(ret == ((self.filled[usize::from(place.get()) / 64]
        & (1u64 << (usize::from(place.get()) % 64)))
        != 0))]
    fn is_filled(&self, place: NonZeroU8) -> bool {
        let (word, bit) = place_bit(place);
        self.filled[word] & bit != 0
    }

    #[requires(true)]
    #[ensures(ret.is_filled(place) && ret.next == self.next)]
    #[ensures(ret.filled.iter().enumerate().all(|(word, bits)| {
        let (place_word, place_mask) = place_bit(place);
        *bits == self.filled[word] | if word == place_word { place_mask } else { 0 }
    }))]
    fn fill(&self, place: NonZeroU8) -> Self {
        let (word, bit) = place_bit(place);
        let mut filled = self.filled;
        filled[word] |= bit;
        new!(PlacePosition {
            next: self.next,
            filled: filled,
        })
    }

    #[requires(word < 4)]
    #[ensures(ret.next == self.next && ret.filled[word] == self.filled[word] | bits)]
    #[ensures(ret.filled.iter().enumerate().all(|(index, value)| {
        index == word || *value == self.filled[index]
    }))]
    fn with_filled_word(&self, word: usize, bits: u64) -> Self {
        let mut filled = self.filled;
        filled[word] |= bits;
        new!(PlacePosition {
            next: self.next,
            filled: filled,
        })
    }

    /// The first clear bit at or above `next`, which is the implicit number an
    /// unmarked argument takes. Every place from `next` up to it is filled.
    #[requires(true)]
    #[ensures(ret.is_none_or(|place| !self.is_filled(place)
        && NextPlace::Numbered(place) >= self.next
        && match self.next {
            NextPlace::Numbered(start) =>
                places_filled_between(&self.filled, start.get(), place.get()),
            NextPlace::Exhausted => false,
        }))]
    #[ensures(ret.is_none() == match self.next {
        NextPlace::Numbered(start) => places_filled_between(&self.filled, start.get(), u8::MAX)
            && self.is_filled(NonZeroU8::MAX),
        NextPlace::Exhausted => true,
    })]
    fn first_clear_at_or_above_next(&self) -> Option<NonZeroU8> {
        let start = match self.next {
            NextPlace::Numbered(place) => usize::from(place.get()),
            NextPlace::Exhausted => return None,
        };
        for word in start / 64..self.filled.len() {
            let mut clear = !self.filled[word];
            if word == start / 64 {
                clear &= u64::MAX << (start % 64);
            }
            if clear != 0 {
                let place = word * 64 + clear.trailing_zeros() as usize;
                return Some(
                    NonZeroU8::new(u8::try_from(place).expect("place bit index fits in u8"))
                        .expect("bit zero is masked out of the first word"),
                );
            }
        }
        None
    }

    #[requires(true)]
    #[ensures(ret.next >= self.next && ret.filled == self.filled)]
    #[ensures(match ret.next {
        NextPlace::Numbered(place) => !ret.is_filled(place),
        NextPlace::Exhausted => true,
    })]
    #[ensures(match (self.next, ret.next) {
        (NextPlace::Numbered(from), NextPlace::Numbered(to)) =>
            places_filled_between(&self.filled, from.get(), to.get()),
        (NextPlace::Numbered(from), NextPlace::Exhausted) =>
            places_filled_between(&self.filled, from.get(), u8::MAX)
                && self.is_filled(NonZeroU8::MAX),
        _ => true,
    })]
    fn skip_filled(&self) -> Self {
        let mut next = self.next;
        while let NextPlace::Numbered(place) = next {
            if !self.is_filled(place) {
                break;
            }
            next = NextPlace::after(place);
        }
        new!(PlacePosition {
            next: next,
            filled: self.filled,
        })
    }

    #[requires(true)]
    #[ensures(ret.next >= minimum && ret.filled == self.filled)]
    fn next_at_least(&self, minimum: NextPlace) -> Self {
        new!(PlacePosition {
            next: self.next.max(minimum),
            filled: self.filled,
        })
    }

    #[requires(true)]
    #[ensures(ret.next == next && ret.filled == self.filled)]
    fn with_next(&self, next: NextPlace) -> Self {
        new!(PlacePosition {
            next: next,
            filled: self.filled,
        })
    }

    /// Resume after a link chain: the saved next number, then skip what is filled.
    #[requires(true)]
    #[ensures(ret.next >= resume && ret.filled == self.filled)]
    fn resume_at(&self, resume: NextPlace) -> Self {
        self.with_next(resume).skip_filled()
    }
}

/// The one place transition for typed, elided and linked arguments. An implicit number
/// is the first clear bit at or above `next`; only the failure to find one is exhaustion,
/// which the caller reports against its own frame. An explicit number wins even on
/// repetition or exhaustion. Modal and Fai leave both fields intact, and PlaceQuestion
/// advances once without marking.
#[requires(true)]
#[ensures(ret.is_none() == (explicit.is_none() && position.first_clear_at_or_above_next().is_none()))]
#[ensures(match explicit {
    Some(PlaceSlot::Numbered(place)) => ret.as_ref().is_some_and(|(slot, next)| {
        *slot == PlaceSlot::Numbered(place)
            && next.is_filled(place)
            && next.next == NextPlace::after(place)
            && next.filled == position.fill(place).filled
    }),
    Some(PlaceSlot::Modal(_)) | Some(PlaceSlot::Fai) => ret == Some((explicit.unwrap(), position)),
    Some(PlaceSlot::PlaceQuestion) => ret.as_ref().is_some_and(|(slot, next)| {
        *slot == PlaceSlot::PlaceQuestion
            && next.filled == position.filled
            && next.next == match position.next {
                NextPlace::Numbered(place) => NextPlace::after(place),
                NextPlace::Exhausted => NextPlace::Exhausted,
            }
    }),
    None => ret.as_ref().is_some_and(|(slot, next)| {
        slot.numbered_index()
            .and_then(NonZeroU8::new)
            .is_some_and(|place| {
                !position.is_filled(place)
                    && NextPlace::Numbered(place) >= position.next
                    && match position.next {
                        NextPlace::Numbered(start) =>
                            places_filled_between(&position.filled, start.get(), place.get()),
                        NextPlace::Exhausted => false,
                    }
                    && next.is_filled(place)
                    && next.next == NextPlace::after(place)
                    && next.filled == position.fill(place).filled
            })
    }),
})]
fn advance_place(
    position: PlacePosition,
    explicit: Option<PlaceSlot>,
) -> Option<(PlaceSlot, PlacePosition)> {
    match explicit {
        Some(PlaceSlot::Numbered(place)) => Some((
            PlaceSlot::Numbered(place),
            position.fill(place).with_next(NextPlace::after(place)),
        )),
        Some(slot @ (PlaceSlot::Modal(_) | PlaceSlot::Fai)) => Some((slot, position)),
        Some(PlaceSlot::PlaceQuestion) => {
            let next = match position.next {
                NextPlace::Numbered(place) => NextPlace::after(place),
                NextPlace::Exhausted => NextPlace::Exhausted,
            };
            Some((PlaceSlot::PlaceQuestion, position.with_next(next)))
        }
        None => {
            let place = position.first_clear_at_or_above_next()?;
            Some((
                numbered_slot(place),
                position.fill(place).with_next(NextPlace::after(place)),
            ))
        }
    }
}

#[derive(Debug)]
#[invariant(true)]
pub struct GeneratedSyntaxIndex<'tree> {
    nodes: Vec<GeneratedIndexedSyntaxNode<'tree>>,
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

#[derive(Debug)]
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
        if generated_prenex_binding_should_skip_node(node) {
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
#[derive(Debug)]
#[invariant(true)]
struct GeneratedDiscourseReferenceBuilder<'index, 'tree> {
    index: &'index GeneratedSyntaxIndex<'tree>,
    places: &'index PlaceAnalysis,
    edges: Vec<ReferenceEdge>,
    koha_bindings: HashMap<Cmavo, SumtiNodeId>,
    cei_bridi_bindings: HashMap<CeiLabel, BridiNodeId>,
    selbri_variable_bindings: HashMap<Cmavo, SelbriNodeId>,
    da_bindings: HashMap<Cmavo, SumtiNodeId>,
    sumti_mentions: Vec<SumtiMention>,
    letter_sumti_mentions: HashMap<String, Vec<SumtiMention>>,
    predicate_mentions: Vec<NodeMention>,
    quote_sumti_mentions: Vec<SumtiMention>,
    quote_letter_sumti_mentions: HashMap<String, Vec<SumtiMention>>,
    quote_predicate_mentions: Vec<NodeMention>,
    quote_utterance_history: Vec<RawSyntaxNodeId>,
    quote_current_utterance: Option<RawSyntaxNodeId>,
    quote_pending_next_utterance_sources: Vec<RawSyntaxNodeId>,
    quote_depth: usize,
    last_bridi: Option<BridiNodeId>,
    current_bridi: Option<BridiNodeId>,
    predicate_stack: Vec<RawSyntaxNodeId>,
    discourse_predicate_stack: Vec<RawSyntaxNodeId>,
    abstraction_stack: Vec<RawSyntaxNodeId>,
    utterance_history: Vec<RawSyntaxNodeId>,
    current_utterance: Option<RawSyntaxNodeId>,
    pending_next_utterance_sources: Vec<RawSyntaxNodeId>,
    current_bridi_frames: Vec<SelbriPlaceFrameId>,
    relative_heads: Vec<SumtiNodeId>,
    cancellation: CancellationToken,
    stopped: bool,
}

impl<'index, 'tree> GeneratedDiscourseReferenceBuilder<'index, 'tree> {
    #[requires(true)]
    #[ensures(ret.edges.is_empty())]
    fn new(
        index: &'index GeneratedSyntaxIndex<'tree>,
        places: &'index PlaceAnalysis,
        cancellation: &CancellationToken,
    ) -> Self {
        Self {
            index,
            places,
            edges: Vec::new(),
            koha_bindings: HashMap::new(),
            cei_bridi_bindings: HashMap::new(),
            selbri_variable_bindings: HashMap::new(),
            da_bindings: HashMap::new(),
            sumti_mentions: Vec::new(),
            letter_sumti_mentions: HashMap::new(),
            predicate_mentions: Vec::new(),
            quote_sumti_mentions: Vec::new(),
            quote_letter_sumti_mentions: HashMap::new(),
            quote_predicate_mentions: Vec::new(),
            quote_utterance_history: Vec::new(),
            quote_current_utterance: None,
            quote_pending_next_utterance_sources: Vec::new(),
            quote_depth: 0,
            last_bridi: None,
            current_bridi: None,
            predicate_stack: Vec::new(),
            discourse_predicate_stack: Vec::new(),
            abstraction_stack: Vec::new(),
            utterance_history: Vec::new(),
            current_utterance: None,
            pending_next_utterance_sources: Vec::new(),
            current_bridi_frames: Vec::new(),
            relative_heads: Vec::new(),
            cancellation: cancellation.clone(),
            stopped: false,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn finish(mut self) -> Result<DiscourseReferences, ReferenceAnalysisError> {
        // A cancelled walk must not flush partial utterance state into edges
        // that a caller could read as a finished analysis.
        if self.stopped || self.cancellation.is_cancelled_exit() {
            return Err(ReferenceAnalysisError::Interrupted);
        }
        self.flush_unresolved_pending_next_utterance_sources();
        if self.cancellation.is_cancelled_exit() {
            return Err(ReferenceAnalysisError::Interrupted);
        }
        Ok(DiscourseReferences { edges: self.edges })
    }

    #[requires(true)]
    #[ensures(self.pending_next_utterance_sources.is_empty())]
    fn flush_unresolved_pending_next_utterance_sources(&mut self) {
        for source in std::mem::take(&mut self.pending_next_utterance_sources) {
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
        for source in std::mem::take(&mut self.pending_next_utterance_sources) {
            self.add_edge(
                ReferenceKind::Utterance,
                source,
                target_resolved_node(statement_id.0),
                ReferenceRule::DiheFollowing,
            );
        }
        let previous_utterance = self.current_utterance.replace(statement_id.0);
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
        self.current_utterance = previous_utterance;
        self.utterance_history.push(statement_id.0);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_statement_base(&mut self, statement: &'tree generated::StatementBaseSyntax) {
        match statement {
            generated::StatementBaseSyntax::PrenexStatement(statement) => {
                let previous_da_bindings = self.da_bindings.clone();
                for term in &statement.prenex_terms {
                    self.walk_node(term);
                }
                let previous_selbri_variable_bindings = self.selbri_variable_bindings.clone();
                self.bind_prenex_relation_variables(&statement.prenex_terms);
                let previous_cei_bridi_bindings = self.cei_bridi_bindings.clone();
                self.bind_prenex_cei_predicate_targets_for_statement(
                    &statement.prenex_terms,
                    &statement.inner_statement,
                );
                self.visit_statement(&statement.inner_statement);
                self.cei_bridi_bindings = previous_cei_bridi_bindings;
                self.selbri_variable_bindings = previous_selbri_variable_bindings;
                self.da_bindings = previous_da_bindings;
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
                let previous_da_bindings = self.da_bindings.clone();
                for term in &subbridi.prenex_terms {
                    self.walk_node(term);
                }
                let previous_selbri_variable_bindings = self.selbri_variable_bindings.clone();
                self.bind_prenex_relation_variables(&subbridi.prenex_terms);
                let previous_cei_bridi_bindings = self.cei_bridi_bindings.clone();
                self.bind_prenex_cei_predicate_targets_for_subbridi(
                    &subbridi.prenex_terms,
                    &subbridi.inner_subbridi,
                );
                self.visit_subbridi(&subbridi.inner_subbridi);
                self.cei_bridi_bindings = previous_cei_bridi_bindings;
                self.selbri_variable_bindings = previous_selbri_variable_bindings;
                self.da_bindings = previous_da_bindings;
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_predicate(&mut self, bridi: &'tree generated::BridiSyntax) {
        let predicate_id = BridiNodeId(self.raw_for_node(bridi));
        let frames = self.places.frames_for_node(predicate_id.0).to_vec();
        let previous_frames = std::mem::replace(&mut self.current_bridi_frames, frames);
        let previous_predicate = self.current_bridi.replace(predicate_id);
        let was_top_predicate = self.predicate_stack.is_empty();
        let is_in_abstraction = !self.abstraction_stack.is_empty();
        self.predicate_stack.push(predicate_id.0);
        if !is_in_abstraction {
            self.discourse_predicate_stack.push(predicate_id.0);
        }
        for term in generated_bridi_leading_terms(bridi) {
            self.walk_node(term);
        }
        self.visit_sentence_bridi_tail(generated_bridi_tail(bridi));
        if !is_in_abstraction {
            self.discourse_predicate_stack.pop();
        }
        self.predicate_stack.pop();
        self.current_bridi_frames = previous_frames;
        self.current_bridi = previous_predicate;
        self.last_bridi = Some(predicate_id);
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
            self.selbri_variable_bindings.insert(cmavo, target);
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
            self.cei_bridi_bindings.insert(source.label, bridi);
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
    fn visit_argument(&mut self, sumti: &'tree generated::SumtiSyntax) {
        let argument_id = SumtiNodeId(self.raw_for_node(sumti));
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
                self.visit_description_tail(argument_id, &sumti.tail);
                false
            }
            generated::SumtiBaseSyntax::DescriptorWithGadriSumti(sumti) => {
                self.visit_description_tail(argument_id, &sumti.tail);
                false
            }
            // camxes-exp's full-sumti leading element: the leading sumti is an argument in its
            // own right, and the body is the shared one.
            generated::SumtiBaseSyntax::ExpDescriptorWithLeadingSumtiSumti(sumti) => {
                self.visit_argument(&sumti.tail.leading_sumti);
                self.visit_description_tail_body(argument_id, sumti.tail.tail.as_ref());
                false
            }
            generated::SumtiBaseSyntax::DescriptorWithoutGadriSumti(sumti) => {
                self.walk_node(&sumti.quantifier);
                self.visit_relation(&sumti.selbri);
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
        self.visit_description_tail_body(argument_id, tail.tail.as_ref());
    }

    /// The shared body of a description tail, whichever leading-element route reached it.
    #[requires(true)]
    #[ensures(true)]
    fn visit_description_tail_body(
        &mut self,
        argument_id: SumtiNodeId,
        body: &'tree generated::DescriptionTailBodySyntax,
    ) {
        match body {
            generated::DescriptionTailBodySyntax::RelationDescriptionTail(tail) => {
                self.visit_relation(&tail.selbri);
                if let Some(clauses) = &tail.relative_clauses {
                    self.visit_relative_clause_list(argument_id, argument_id, clauses);
                }
            }
            generated::DescriptionTailBodySyntax::QuantifierRelationDescriptionTail(tail) => {
                self.walk_node(&tail.quantifier);
                self.visit_relation(&tail.selbri);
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
        if self.quote_depth > 0 {
            self.quote_depth += 1;
            self.walk_node(text);
            self.quote_depth -= 1;
            return;
        }

        self.quote_depth = 1;
        // CLL 7.4 defines the di'u-series as discourse-relative, and Example
        // 7.16 uses outer di'e to refer to a following quotation. Quoted text
        // therefore gets its own utterance history while outer pending di'e
        // references remain outside the quote context.
        std::mem::swap(&mut self.sumti_mentions, &mut self.quote_sumti_mentions);
        std::mem::swap(
            &mut self.letter_sumti_mentions,
            &mut self.quote_letter_sumti_mentions,
        );
        std::mem::swap(
            &mut self.predicate_mentions,
            &mut self.quote_predicate_mentions,
        );
        std::mem::swap(
            &mut self.utterance_history,
            &mut self.quote_utterance_history,
        );
        std::mem::swap(
            &mut self.current_utterance,
            &mut self.quote_current_utterance,
        );
        std::mem::swap(
            &mut self.pending_next_utterance_sources,
            &mut self.quote_pending_next_utterance_sources,
        );
        let outer_predicate_stack = std::mem::take(&mut self.predicate_stack);
        let outer_discourse_predicate_stack = std::mem::take(&mut self.discourse_predicate_stack);
        let outer_current_bridi = self.current_bridi.take();
        let outer_cei_bridi_bindings = std::mem::take(&mut self.cei_bridi_bindings);
        self.walk_node(text);
        self.flush_unresolved_pending_next_utterance_sources();
        self.cei_bridi_bindings = outer_cei_bridi_bindings;
        self.current_bridi = outer_current_bridi;
        self.discourse_predicate_stack = outer_discourse_predicate_stack;
        self.predicate_stack = outer_predicate_stack;
        std::mem::swap(
            &mut self.pending_next_utterance_sources,
            &mut self.quote_pending_next_utterance_sources,
        );
        std::mem::swap(
            &mut self.current_utterance,
            &mut self.quote_current_utterance,
        );
        std::mem::swap(
            &mut self.utterance_history,
            &mut self.quote_utterance_history,
        );
        std::mem::swap(
            &mut self.predicate_mentions,
            &mut self.quote_predicate_mentions,
        );
        std::mem::swap(
            &mut self.letter_sumti_mentions,
            &mut self.quote_letter_sumti_mentions,
        );
        std::mem::swap(&mut self.sumti_mentions, &mut self.quote_sumti_mentions);
        self.quote_depth = 0;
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
                    self.relative_heads.push(reference_head_id);
                    self.visit_subbridi(&clause.subbridi);
                    self.relative_heads.pop();
                }
                generated::BridiRelativeClauseSyntax::IncidentalBridiRelativeClause(clause) => {
                    self.relative_heads.push(reference_head_id);
                    self.visit_subbridi(&clause.subbridi);
                    self.relative_heads.pop();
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
            self.koha_bindings.insert(cmavo, base_id);
        } else if let Some(cmavo) = generated_argument_koha_cmavo_from_index(self.index, base_id) {
            self.koha_bindings.insert(cmavo, goi_argument_id);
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
    fn visit_relation(&mut self, selbri: &'tree generated::SelbriSyntax) {
        match selbri {
            generated::SelbriSyntax::TaggedSelbri(selbri) => {
                self.walk_node(&selbri.tense_modal);
                self.visit_untagged_relation(&selbri.inner_selbri);
            }
            generated::SelbriSyntax::UntaggedSelbri(selbri) => {
                self.visit_untagged_relation(selbri);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_untagged_relation(&mut self, selbri: &'tree generated::UntaggedSelbriSyntax) {
        match selbri {
            generated::UntaggedSelbriSyntax::NegatedSelbri(selbri) => {
                self.visit_relation(&selbri.inner_selbri);
            }
            generated::UntaggedSelbriSyntax::CoSelbri(selbri) => {
                self.visit_co_selbri(selbri);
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
        self.visit_linked_tanru_unit(&unit.base);
        for assignment in &unit.assignments {
            self.visit_linked_tanru_unit(&assignment.tanru_unit);
            if let Some(label) = generated_relation_unit_assignment_label(&assignment.tanru_unit)
                && let Some(predicate_id) = self.current_bridi
            {
                self.cei_bridi_bindings.insert(label, predicate_id);
            }
            if let Some(predicate_id) = self.current_bridi {
                self.add_edge(
                    ReferenceKind::ProBridiAssignment,
                    self.raw_for_node(assignment.tanru_unit.as_ref()),
                    target_resolved_node(predicate_id.0),
                    ReferenceRule::CeiAssignsEnclosingBridi,
                );
            }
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
    fn visit_tanru_unit_atom_base(&mut self, unit: &'tree generated::TanruUnitAtomBaseSyntax) {
        match unit {
            generated::TanruUnitAtomBaseSyntax::ProBridiTanruUnit(unit) => {
                self.resolve_goha_source(self.raw_for_node(unit), unit.goha.value.cmavo());
            }
            generated::TanruUnitAtomBaseSyntax::GohaWordTanruUnit(unit) => {
                self.resolve_goha_source(self.raw_for_node(unit), unit.0.value.cmavo());
            }
            generated::TanruUnitAtomBaseSyntax::WordTanruUnit(unit) => {
                if let Some(label) = CeiLabel::from_broda_word_like(unit.0.value.core_word()) {
                    self.resolve_broda_source(self.raw_for_node(unit), label);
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
        self.abstraction_stack.push(abstraction_id);
        self.visit_subbridi(&abstraction.subbridi);
        self.abstraction_stack.pop();
    }

    #[requires(true)]
    #[ensures(self.predicate_mentions.len() == old(self.predicate_mentions.len()) + 1)]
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
            &mut self.predicate_mentions,
            NodeMention {
                source,
                target: source,
                position,
            },
        );
    }

    #[requires(true)]
    #[ensures(self.sumti_mentions.len() == old(self.sumti_mentions.len()) + 1)]
    fn note_self_sumti_mention_with_availability(
        &mut self,
        source: SumtiNodeId,
        available_to_ri: bool,
    ) {
        self.note_sumti_mention_with_availability(source, source, available_to_ri);
    }

    #[requires(true)]
    #[ensures(self.sumti_mentions.len() == old(self.sumti_mentions.len()) + 1)]
    fn note_sumti_mention_with_availability(
        &mut self,
        source: SumtiNodeId,
        target: SumtiNodeId,
        available_to_ri: bool,
    ) {
        let position = self.sumti_mention_position(source);
        insert_sumti_mention_sorted(
            &mut self.sumti_mentions,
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
            self.letter_sumti_mentions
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
        self.letter_sumti_mentions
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
                    .and_then(|index| self.relative_heads.iter().rev().nth(index).copied())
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
        self.predicate_mentions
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
        self.sumti_mentions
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
                    .and_then(|index| self.abstraction_stack.iter().rev().nth(index).copied())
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
                    .and_then(|index| self.relative_heads.iter().rev().nth(index).copied())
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
                self.pending_next_utterance_sources.push(source.0);
                None
            }
            Cmavo::Dei | Cmavo::Dihu => {
                let target_node = match cmavo {
                    Cmavo::Dei => self.current_utterance,
                    Cmavo::Dihu => self.utterance_history.last().copied(),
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
                let slot = voha_slot(cmavo);
                let target = slot
                    .and_then(|slot| {
                        self.current_bridi_frames
                            .first()
                            .copied()
                            .map(|frame| (frame, slot))
                    })
                    .and_then(|(frame, slot)| self.places.first_argument_for_place(frame, slot))
                    .map(|sumti| target_resolved_node(sumti.0))
                    .unwrap_or_else(|| {
                        target_unresolved("vo'a-series place is not filled in the current bridi")
                    });
                self.add_edge(
                    ReferenceKind::VohaSeries,
                    source.0,
                    target,
                    ReferenceRule::VohaCurrentBridiPlace,
                );
                None
            }
            Cmavo::Da | Cmavo::De | Cmavo::Di => {
                if let Some(target) = self.da_bindings.get(&cmavo).copied() {
                    self.add_edge(
                        ReferenceKind::DaSeries,
                        source.0,
                        target_resolved_node(target.0),
                        ReferenceRule::DaActiveVariableBinding,
                    );
                    Some(target)
                } else {
                    self.da_bindings.insert(cmavo, source);
                    None
                }
            }
            _ => {
                if let Some(target) = self.koha_bindings.get(&cmavo).copied() {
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
    fn resolve_goha_source(&mut self, source: RawSyntaxNodeId, cmavo: Option<Cmavo>) {
        let Some(cmavo) = cmavo else {
            return;
        };
        match cmavo {
            Cmavo::Gohi => {
                let target = self
                    .predicate_mention_target_by_recency(1)
                    .map(target_resolved_node)
                    .unwrap_or_else(|| target_unresolved("go'i has no prior bridi"));
                self.add_edge(
                    ReferenceKind::GohaSeries,
                    source,
                    target,
                    ReferenceRule::GohiPreviousBridi,
                );
            }
            Cmavo::Gohe => {
                let target = self
                    .predicate_mention_target_by_recency(2)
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
                if let Some(target) = self.selbri_variable_bindings.get(&cmavo).copied() {
                    self.add_edge(
                        ReferenceKind::BrodaSeries,
                        source,
                        target_resolved_node(target.0),
                        ReferenceRule::PrenexBindingProSelbri,
                    );
                }
                if let Some(label) = CeiLabel::from_buha_cmavo(cmavo)
                    && let Some(target) = self.cei_bridi_bindings.get(&label).copied()
                {
                    self.add_edge(
                        ReferenceKind::BrodaSeries,
                        source,
                        target_resolved_node(target.0),
                        ReferenceRule::CeiBindingProBridi,
                    );
                }
            }
            _ => {}
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn resolve_broda_source(&mut self, source: RawSyntaxNodeId, label: CeiLabel) {
        if let Some(target) = self.cei_bridi_bindings.get(&label).copied() {
            self.add_edge(
                ReferenceKind::BrodaSeries,
                source,
                target_resolved_node(target.0),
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
        let id = ReferenceEdgeId(self.edges.len());
        self.edges.push(ReferenceEdge {
            id,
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
                self.visit_statement(&statement.0);
            }
            generated::StatementOrFragmentSyntax::FragmentStatement(fragment) => {
                self.walk_node(fragment);
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn walk_statement(&mut self, node: &'tree generated::StatementSyntax) {
        self.visit_statement(node);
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
        self.visit_predicate(&node.0);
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
    fn walk_text_quote(&mut self, _node: &'tree generated::TextQuoteSyntax) {
        // Direct quote-as-paragraph nodes never entered the old quote-context
        // visitor. Quoted sumti still use `visit_quote`, which installs the
        // dedicated quote anaphora context.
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
fn generated_sumti_spine_cmavo(sumti: &generated::SumtiSyntax) -> Option<Cmavo> {
    if sumti.vuho_attachment.is_some() || sumti.base_sumti.grouped_tail.is_some() {
        return None;
    }
    generated_sumti_afterthought_spine_cmavo(&sumti.base_sumti.leading_sumti)
}

#[requires(true)]
#[ensures(true)]
fn generated_sumti_afterthought_spine_cmavo(
    sumti: &generated::SumtiAfterthoughtSyntax,
) -> Option<Cmavo> {
    if !sumti.continuations.is_empty() {
        return None;
    }
    generated_sumti_bound_spine_cmavo(&sumti.leading_sumti)
}

#[requires(true)]
#[ensures(true)]
fn generated_sumti_bound_spine_cmavo(sumti: &generated::SumtiBoundSyntax) -> Option<Cmavo> {
    if sumti.bound_tail.is_some() {
        return None;
    }
    generated_sumti_forethought_spine_cmavo(&sumti.leading_sumti)
}

#[requires(true)]
#[ensures(true)]
fn generated_sumti_forethought_spine_cmavo(
    sumti: &generated::SumtiForethoughtSyntax,
) -> Option<Cmavo> {
    match sumti {
        generated::SumtiForethoughtSyntax::SimpleSumti(simple) => {
            generated_simple_sumti_spine_cmavo(simple)
        }
        generated::SumtiForethoughtSyntax::ForethoughtSumti(_) => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_simple_sumti_spine_cmavo(sumti: &generated::SimpleSumtiSyntax) -> Option<Cmavo> {
    generated_sumti_atom_spine_cmavo(&sumti.base_sumti)
}

#[requires(true)]
#[ensures(true)]
fn generated_sumti_atom_spine_cmavo(sumti: &generated::SumtiAtomSyntax) -> Option<Cmavo> {
    match sumti {
        generated::SumtiAtomSyntax::SumtiBase(base) => generated_sumti_base_spine_cmavo(base),
        generated::SumtiAtomSyntax::QuantifiedSumti(sumti) => {
            generated_sumti_base_spine_cmavo(&sumti.inner_sumti)
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_sumti_base_spine_cmavo(sumti: &generated::SumtiBaseSyntax) -> Option<Cmavo> {
    match sumti {
        generated::SumtiBaseSyntax::ProSumti(pro_sumti) => pro_sumti.0.value.cmavo(),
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
    let (cmavo, _subscript) = match index.node(sumti.0)? {
        GeneratedSyntaxNodeRef::SumtiSyntax(sumti) => {
            generated_argument_koha_cmavo_with_subscript(sumti)
        }
        GeneratedSyntaxNodeRef::SimpleSumtiSyntax(sumti) => {
            generated_simple_sumti_koha_cmavo_with_subscript(sumti)
        }
        _ => None,
    }?;
    is_assignable_koha(cmavo).then_some(cmavo)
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
    fn numbered_place_boundary_probes_finish_within_the_deadline() {
        const CHILD_FLAG: &str = "JBOTCI_TEST_PLACE_BOUNDARY_CHILD";
        const PROBE_PASSED: i32 = 42;
        if std::env::var(CHILD_FLAG).as_deref() == Ok("1") {
            probe_place_position_boundary();
            probe_public_place_analysis_boundary();
            std::process::exit(PROBE_PASSED);
        }

        // A broken progression loop must not hang the workspace test process.
        // The child runs both probes in this process and then exits.
        // There is no grandchild, so the stop signals this one process.
        // The test proves the probes finish within 30 seconds.
        let mut probe = xtask_common::stub_io::StopOnceChild::new(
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
    fn probe_place_position_boundary() {
        let frame = SelbriPlaceFrameId(7);
        let maximum = NonZeroU8::MAX;
        let below = NonZeroU8::new(u8::MAX - 1).unwrap();
        let exhausted = ReferenceAnalysisError::NumberedPlaceExhausted { frame };
        let mut position = PlacePosition::empty().with_next(NextPlace::Numbered(below));
        let (slot, next) = advance_place(position, None).expect("x254 is clear");
        assert_eq!(slot, numbered_slot(below));
        position = next;
        let (slot, next) = advance_place(position, None).expect("x255 is clear");
        assert_eq!(slot, numbered_slot(maximum));
        position = next;
        assert_eq!(position.next, NextPlace::Exhausted);
        assert!(advance_place(position, None).is_none());
        assert_eq!(
            position.next_at_least(NextPlace::SECOND).next,
            NextPlace::Exhausted
        );

        assert_eq!(
            position.resume_at(NextPlace::Numbered(below)).next,
            NextPlace::Exhausted
        );
        assert_eq!(
            advance_place(position.resume_at(NextPlace::FIRST), None)
                .expect("x1 is still clear")
                .0,
            numbered_slot(NonZeroU8::MIN)
        );

        // An explicit FA number wins even after exhaustion, and resumes at its successor.
        let (slot, next) =
            advance_place(position, Some(numbered_slot(below))).expect("explicit wins");
        assert_eq!(slot, numbered_slot(below));
        assert_eq!(next.next, NextPlace::after(below));

        let mut position = PlacePosition::empty().with_next(NextPlace::Numbered(below));
        position = position.fill(below);
        assert_eq!(
            advance_place(position, None).expect("x255 is clear").0,
            numbered_slot(maximum)
        );
        position = position.fill(maximum);
        // `next` may point at a filled place until a lookup skips it.
        assert!(advance_place(position, None).is_none());
        assert_eq!(position.skip_filled().next, NextPlace::Exhausted);

        // The caller reports exhaustion against its own real frame.
        assert!(advance_place(position, None).is_none());
        assert_eq!(
            ReferenceAnalysisError::NumberedPlaceExhausted { frame },
            exhausted
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn probe_public_place_analysis_boundary() {
        for count in [u8::MAX - 1, u8::MAX] {
            let source = format!("mi klama{}", " mi".repeat(usize::from(count) - 1));
            let syntax = parse_generated_syntax(&source);
            let analysis = GeneratedReferenceAnalysis::analyze(
                &syntax,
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
        GeneratedReferenceAnalysis::analyze(&syntax, &jbotci_interrupt::CancellationToken::never())
            .unwrap();

        // BE starts at x2. Its 254 arguments fill x2 through x255.
        let linked = format!(
            "mi klama be mi{} be'o",
            " bei mi".repeat(usize::from(u8::MAX) - 2)
        );
        let syntax = parse_generated_syntax(&linked);
        GeneratedReferenceAnalysis::analyze(&syntax, &jbotci_interrupt::CancellationToken::never())
            .unwrap();
        assert_public_place_exhaustion(&format!("{linked} do"));
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn assert_public_place_exhaustion(source: &str) {
        let syntax = parse_generated_syntax(source);
        let error =
            analyze_generated_references(&syntax, &jbotci_interrupt::CancellationToken::never())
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

    /// The slots each base predicate gives its arguments, in argument source order.
    /// A TanruUnit frame is the base of one selbri; its propagated assignments are the
    /// places that selbri actually fills.
    #[requires(true)]
    #[ensures(true)]
    fn base_predicate_argument_slots(source: &str) -> Vec<String> {
        let syntax = parse_generated_syntax(source);
        let analysis =
            analyze_generated_references(&syntax, &jbotci_interrupt::CancellationToken::never())
                .expect("reference analysis succeeds");
        let mut predicates = Vec::new();
        for frame in analysis.place_analysis.frames() {
            if frame.kind != PlaceFrameKind::TanruUnit {
                continue;
            }
            let mut rows: Vec<(usize, usize, String)> = Vec::new();
            for id in analysis.place_analysis.assignments_for_frame(frame.id) {
                let assignment = &analysis.place_analysis.assignments()[id.0];
                let span = analysis
                    .syntax_index
                    .metadata(assignment.sumti.0)
                    .and_then(|metadata| metadata.first_source_span.as_ref());
                let (offset, text) = match span {
                    Some(span) => (
                        span.byte_start,
                        source[span.byte_start..span.byte_end].to_owned(),
                    ),
                    None => (usize::MAX, "<elided>".to_owned()),
                };
                let slot = match assignment.slot {
                    PlaceSlot::Numbered(place) => place.get().to_string(),
                    PlaceSlot::Modal(_) => "M".to_owned(),
                    PlaceSlot::Fai => "fai".to_owned(),
                    PlaceSlot::PlaceQuestion => "fi'a".to_owned(),
                };
                rows.push((offset, id.0, format!("{text}:{slot}")));
            }
            rows.sort();
            predicates.push(
                rows.into_iter()
                    .map(|(_, _, row)| row)
                    .collect::<Vec<_>>()
                    .join(" "),
            );
        }
        predicates
    }

    /// Issue #1487, shared heads and links. Every branch numbers the head against its
    /// own position, so a place one branch's BE chain reserved does not push the head
    /// of another branch, and a branch's own terms skip what the head really filled.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_heads_and_links_number_each_branch_from_its_own_position() {
        let cases: &[(&str, &[&str])] = &[
            (
                "fi mi fa do cu klama ta ti gi'e tavla ta ti",
                &["mi:3 do:1 ta:2 ti:4", "mi:3 do:1 ta:2 ti:4"],
            ),
            (
                "fi mi fa do cu klama ta ti .ije fi mi fa do cu tavla ta ti",
                &["mi:3 do:1 ta:2 ti:4", "mi:3 do:1 ta:2 ti:4"],
            ),
            (
                "fi mi fa do cu klama ta ti gi'e tavla tu vau ko'a",
                &["mi:3 do:1 ta:2 ti:4 ko'a:5", "mi:3 do:1 tu:2 ko'a:4"],
            ),
            (
                "fi mi fa do cu klama ta ti gi'e bo tavla tu ti",
                &["mi:3 do:1 ta:2 ti:4", "mi:3 do:1 tu:2 ti:4"],
            ),
            (
                "fi mi fa do cu klama ta ti gi'e ke tavla tu ti ke'e",
                &["mi:3 do:1 ta:2 ti:4", "mi:3 do:1 tu:2 ti:4"],
            ),
            (
                "fi mi fa do cu klama ta ti vau bi'i tavla tu ti",
                &["mi:3 do:1 ta:2 ti:4", "mi:3 do:1 tu:2 ti:4"],
            ),
            (
                "fi mi fa do cu ge klama ta gi tavla tu vau ko'a",
                &["mi:3 do:1 ta:2 ko'a:4", "mi:3 do:1 tu:2 ko'a:4"],
            ),
            (
                "mi ge klama fi ta gi tavla tu vau do",
                &["mi:1 ta:3 do:4", "mi:1 tu:2 do:3"],
            ),
            (
                "mi do cu klama be ta be'o ti gi'e tavla tu",
                &["mi:1 do:3 ta:2 ti:4", "mi:1 do:2 tu:3"],
            ),
            (
                "mi do cu klama be ta be'o ti .ije mi do cu tavla tu",
                &["mi:1 do:3 ta:2 ti:4", "mi:1 do:2 tu:3"],
            ),
            (
                "fi mi .e ba bo fa do .a fe ti cu klama ta gi'e tavla tu",
                &["mi:3 do:1 ti:2 ta:4", "mi:3 do:1 ti:2 tu:4"],
            ),
        ];
        for (input, expected) in cases {
            assert_eq!(
                base_predicate_argument_slots(input),
                expected
                    .iter()
                    .map(|row| (*row).to_owned())
                    .collect::<Vec<_>>(),
                "places for {input}"
            );
        }
    }

    /// Issue #1487: the shared head records the union of its branches' slots on the
    /// common wrapper, once per distinct slot, while each branch keeps only the slot its
    /// own position produced. A link fill keeps `term: None`, and a repeated word keeps
    /// a distinct sumti ID per occurrence.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_head_union_keeps_distinct_slots_and_link_ids() {
        let input = "mi do cu klama be ta be'o ti gi'e tavla tu";
        let syntax = parse_generated_syntax(input);
        let analysis =
            analyze_generated_references(&syntax, &jbotci_interrupt::CancellationToken::never())
                .expect("reference analysis succeeds");
        let places = &analysis.place_analysis;
        let bases: Vec<_> = places
            .frames()
            .iter()
            .filter(|frame| frame.kind == PlaceFrameKind::TanruUnit)
            .collect();
        assert_eq!(bases.len(), 2);
        let links: Vec<_> = places
            .assignments_for_frame(bases[0].id)
            .iter()
            .map(|id| &places.assignments()[id.0])
            .filter(|assignment| assignment.source == AssignmentSource::LinkedSumti)
            .collect();
        assert_eq!(links.len(), 1);
        assert_eq!(links[0].term, None);
        assert_eq!(links[0].slot, numbered_slot(NonZeroU8::new(2).unwrap()));

        // `do` is x3 on the klama branch and x2 on the tavla branch; the wrapper keeps
        // both, once each, with distinct assignment IDs.
        let bridi = places
            .frames()
            .iter()
            .find(|frame| frame.kind == PlaceFrameKind::Bridi)
            .expect("a bridi frame");
        let do_sumti = places
            .assignments()
            .iter()
            .map(|assignment| assignment.sumti)
            .find(|sumti| {
                analysis
                    .syntax_index
                    .metadata(sumti.0)
                    .and_then(|metadata| metadata.first_source_span.as_ref())
                    .is_some_and(|span| span.byte_start == 3 && span.byte_end == 5)
            })
            .expect("do is assigned");
        let mut wrapper_slots: Vec<_> = places
            .assignments_for_frame(bridi.id)
            .iter()
            .map(|id| &places.assignments()[id.0])
            .filter(|assignment| assignment.sumti == do_sumti)
            .map(|assignment| (assignment.slot, assignment.id.0))
            .collect();
        wrapper_slots.sort();
        assert_eq!(
            wrapper_slots
                .iter()
                .map(|(slot, _)| *slot)
                .collect::<Vec<_>>(),
            vec![
                numbered_slot(NonZeroU8::new(2).unwrap()),
                numbered_slot(NonZeroU8::new(3).unwrap())
            ]
        );
        assert_ne!(wrapper_slots[0].1, wrapper_slots[1].1);

        // Each branch keeps only its own slot for `do`.
        for (base, place) in [(bases[0], 3u8), (bases[1], 2u8)] {
            let slots: Vec<_> = places
                .assignments_for_frame(base.id)
                .iter()
                .map(|id| &places.assignments()[id.0])
                .filter(|assignment| assignment.sumti == do_sumti)
                .map(|assignment| assignment.slot)
                .collect();
            assert_eq!(slots, vec![numbered_slot(NonZeroU8::new(place).unwrap())]);
        }

        // The expansion writes `mi` twice; the two occurrences are distinct nodes.
        let expansion = "mi do cu klama be ta be'o ti .ije mi do cu tavla tu";
        let syntax = parse_generated_syntax(expansion);
        let analysis =
            analyze_generated_references(&syntax, &jbotci_interrupt::CancellationToken::never())
                .expect("reference analysis succeeds");
        let mut mi_ids: Vec<_> = analysis
            .place_analysis
            .assignments()
            .iter()
            .filter(|assignment| {
                analysis
                    .syntax_index
                    .metadata(assignment.sumti.0)
                    .and_then(|metadata| metadata.first_source_span.as_ref())
                    .is_some_and(|span| &expansion[span.byte_start..span.byte_end] == "mi")
            })
            .map(|assignment| assignment.sumti)
            .collect();
        mi_ids.sort();
        mi_ids.dedup();
        assert_eq!(
            mi_ids.len(),
            2,
            "the two written mi occurrences stay distinct"
        );
    }

    /// The slots one frame gives its arguments, in argument source order. `kind` and the
    /// frame's own span text select the frame, so a wrapper above the base predicate can
    /// be checked as well as the base predicate itself.
    #[requires(true)]
    #[ensures(true)]
    fn frame_argument_slots(source: &str, kind: PlaceFrameKind, span: &str) -> String {
        let syntax = parse_generated_syntax(source);
        let analysis =
            analyze_generated_references(&syntax, &jbotci_interrupt::CancellationToken::never())
                .expect("reference analysis succeeds");
        let frame = analysis
            .place_analysis
            .frames()
            .iter()
            .find(|frame| {
                frame.kind == kind
                    && analysis
                        .syntax_index
                        .metadata(frame.node)
                        .and_then(|metadata| metadata.first_source_span.as_ref())
                        .zip(
                            analysis
                                .syntax_index
                                .metadata(frame.node)
                                .and_then(|metadata| metadata.last_source_span.as_ref()),
                        )
                        .is_some_and(|(first, last)| {
                            &source[first.byte_start..last.byte_end] == span
                        })
            })
            .unwrap_or_else(|| panic!("no {kind:?} frame spanning {span:?} in {source:?}"));
        let mut rows: Vec<(usize, String)> = Vec::new();
        for id in analysis.place_analysis.assignments_for_frame(frame.id) {
            let assignment = &analysis.place_analysis.assignments()[id.0];
            let span = analysis
                .syntax_index
                .metadata(assignment.sumti.0)
                .and_then(|metadata| metadata.first_source_span.as_ref());
            let (offset, text) = match span {
                Some(span) => (
                    span.byte_start,
                    source[span.byte_start..span.byte_end].to_owned(),
                ),
                None => (usize::MAX, "<elided>".to_owned()),
            };
            let slot = match assignment.slot {
                PlaceSlot::Numbered(place) => place.get().to_string(),
                PlaceSlot::Modal(_) => "M".to_owned(),
                PlaceSlot::Fai => "fai".to_owned(),
                PlaceSlot::PlaceQuestion => "fi'a".to_owned(),
            };
            rows.push((offset, format!("{text}:{slot}")));
        }
        rows.sort();
        rows.into_iter()
            .map(|(_, row)| row)
            .collect::<Vec<_>>()
            .join(" ")
    }

    /// Issue #1487 round 2, Carbon H1: a BE reservation crosses a `se`/`te`/`ve`/`xe` or
    /// `jai` wrapper, and an outer BE continues the links already inside its group.
    /// Main is the control wherever main is right.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn link_exits_cross_conversions_and_stack_inside_groups() {
        use PlaceFrameKind::{Bridi, JaiConverted, TanruUnit};
        // CLL 5.70: the link is inside the ke group, so the conversion maps it.
        assert_eq!(
            frame_argument_slots("mi se ke klama be ta be'o ke'e do", TanruUnit, "klama"),
            "mi:1 ta:2 do:3"
        );
        assert_eq!(
            frame_argument_slots(
                "mi te ke klama be ta bei ti be'o ke'e do",
                TanruUnit,
                "klama"
            ),
            "mi:1 ta:2 ti:3 do:4"
        );
        // No head: the outer terms resume after the mapped links, at outer x3 = klama x1.
        assert_eq!(
            frame_argument_slots("te ke klama be ta bei ti be'o ke'e do", TanruUnit, "klama"),
            "ta:2 ti:3 do:1"
        );
        assert_eq!(
            frame_argument_slots(
                "te ke klama be ta bei ti be'o ke'e do",
                Bridi,
                "te ke klama be ta bei ti be'o ke'e do"
            ),
            "do:3"
        );
        // jai: inner x1 is the outer fai, so it blocks no outer numbered place.
        assert_eq!(
            frame_argument_slots(
                "mi jai bau ke cusku be fa ta be'o ke'e do",
                TanruUnit,
                "cusku"
            ),
            "ta:1 do:2"
        );
        assert_eq!(
            frame_argument_slots(
                "mi jai bau ke cusku be fa ta be'o ke'e do",
                JaiConverted,
                "jai bau ke cusku be fa ta be'o ke'e"
            ),
            "mi:1 do:2"
        );
        // An outer BE over a group that already has links continues those inner links.
        assert_eq!(
            frame_argument_slots(
                "mi do cu ke klama be ta be'o ke'e be fi ti be'o ko'a",
                TanruUnit,
                "klama"
            ),
            "mi:1 do:4 ta:2 ti:3 ko'a:5"
        );
    }

    /// Issue #1487 round 2, Carbon H2: a connected selbri is a set of alternatives. Each
    /// branch keeps its own BE exit and gets only its own slots; the wrapper records the
    /// union. One wrapper kind per row, so every frame that can stand between a link and
    /// its predicate is covered.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn connected_selbri_branches_keep_their_own_link_exits() {
        use PlaceFrameKind::{ConnectiveBranching, TanruUnit};
        // je: only klama has a link, so tavla keeps x2 for its own terms.
        assert_eq!(
            frame_argument_slots("mi do cu klama be ta be'o je tavla ti", TanruUnit, "klama"),
            "mi:1 do:3 ta:2 ti:4"
        );
        assert_eq!(
            frame_argument_slots("mi do cu klama be ta be'o je tavla ti", TanruUnit, "tavla"),
            "mi:1 do:2 ti:3"
        );
        assert_eq!(
            frame_argument_slots(
                "mi do cu klama be ta be'o je tavla ti",
                ConnectiveBranching,
                "klama be ta be'o je tavla"
            ),
            "mi:1 do:2 do:3 ti:3 ti:4"
        );
        // Both branches linked: the union of blockers must not cross branches.
        assert_eq!(
            frame_argument_slots(
                "mi cu klama be fi ta be'o je tavla be tu be'o ko'a",
                TanruUnit,
                "klama"
            ),
            "mi:1 ta:3 ko'a:4"
        );
        assert_eq!(
            frame_argument_slots(
                "mi cu klama be fi ta be'o je tavla be tu be'o ko'a",
                TanruUnit,
                "tavla"
            ),
            "mi:1 tu:2 ko'a:3"
        );
        // Forward wrappers: a plain link, a ke group, a scalar negation.
        for input in [
            "mi klama be ta be'o do",
            "mi ke klama be ta be'o ke'e do",
            "mi na'e klama be ta be'o do",
        ] {
            assert_eq!(
                frame_argument_slots(input, TanruUnit, "klama"),
                "mi:1 ta:2 do:3",
                "forward wrapper for {input}"
            );
        }
        // Conversion with the link outside the conversion: already in outer coordinates.
        assert_eq!(
            frame_argument_slots("mi se klama be ta be'o do", TanruUnit, "klama"),
            "mi:2 ta:1 do:3"
        );
        assert_eq!(
            frame_argument_slots("mi te klama be ta be'o do", TanruUnit, "klama"),
            "mi:3 ta:2 do:1"
        );
        assert_eq!(
            frame_argument_slots("mi ve klama be ta be'o do", TanruUnit, "klama"),
            "mi:4 ta:2 do:3"
        );
        assert_eq!(
            frame_argument_slots("mi xe klama be ta be'o do", TanruUnit, "klama"),
            "mi:5 ta:2 do:3"
        );
        // Compound: a link on a modifier stays on the modifier; the head numbers freely.
        assert_eq!(
            frame_argument_slots("mi broda be ta be'o klama do", TanruUnit, "broda"),
            "ta:2"
        );
        assert_eq!(
            frame_argument_slots("mi broda be ta be'o klama do", TanruUnit, "klama"),
            "mi:1 do:2"
        );
        assert_eq!(
            frame_argument_slots("mi klama be ta be'o broda do", TanruUnit, "klama"),
            "ta:2"
        );
        assert_eq!(
            frame_argument_slots("mi klama be ta be'o broda do", TanruUnit, "broda"),
            "mi:1 do:2"
        );
        // CO: the seltau keeps its own link and its own x2 destination.
        assert_eq!(
            frame_argument_slots("mi broda co klama be ta be'o do", TanruUnit, "broda"),
            "mi:1"
        );
        assert_eq!(
            frame_argument_slots("mi broda co klama be ta be'o do", TanruUnit, "klama"),
            "ta:2 do:3"
        );
        // Selbri BO and selbri forethought: the head of the compound / each subbridi.
        assert_eq!(
            frame_argument_slots("mi klama be ta be'o bo cadzu do", TanruUnit, "klama"),
            "ta:2"
        );
        assert_eq!(
            frame_argument_slots("mi klama be ta be'o bo cadzu do", TanruUnit, "cadzu"),
            "mi:1 do:2"
        );
        assert_eq!(
            frame_argument_slots("mi ge klama be ta be'o gi cadzu do", TanruUnit, "klama"),
            "mi:1 ta:2"
        );
        assert_eq!(
            frame_argument_slots("mi ge klama be ta be'o gi cadzu do", TanruUnit, "cadzu"),
            "mi:1 do:2"
        );
        // Both je branches linked at the same place: the slots agree, and stay per branch.
        assert_eq!(
            frame_argument_slots(
                "mi klama be ta be'o je cadzu be tu be'o do",
                TanruUnit,
                "klama"
            ),
            "mi:1 ta:2 do:3"
        );
        assert_eq!(
            frame_argument_slots(
                "mi klama be ta be'o je cadzu be tu be'o do",
                TanruUnit,
                "cadzu"
            ),
            "mi:1 tu:2 do:3"
        );
    }

    /// Issue #1487 round 2, Carbon M1: CO's seltau numbers through its own link exit, and
    /// nothing inside an abstraction seeds it.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn co_seltau_numbers_through_its_own_link_exit() {
        use PlaceFrameKind::{Abstraction, TanruUnit};
        assert_eq!(
            frame_argument_slots("mi broda co klama be fi ta be'o do", TanruUnit, "broda"),
            "mi:1"
        );
        assert_eq!(
            frame_argument_slots("mi broda co klama be fi ta be'o do", TanruUnit, "klama"),
            "ta:3 do:4"
        );
        assert_eq!(
            frame_argument_slots("mi broda co ka ce'u citka ti kei ta", TanruUnit, "broda"),
            "mi:1"
        );
        assert_eq!(
            frame_argument_slots(
                "mi broda co ka ce'u citka ti kei ta",
                Abstraction,
                "ka ce'u citka ti kei"
            ),
            "ta:2"
        );
    }
    /// Issue #1487 commit 1a: a `ka` abstraction behaves like every other abstraction.
    /// CLL §11.4 after 11.32 and §11.13 give KA one place for the property; its parameter
    /// belongs inside (11.24-32). No outer argument is copied into the body, and no
    /// implicit node is synthesized. Excess outer places stay raw assignments on KA.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn ka_abstraction_keeps_outer_arguments_out_of_its_body() {
        use PlaceFrameKind::{Abstraction, TanruUnit};
        assert_eq!(
            frame_argument_slots("ko'a ka mi djica ti", Abstraction, "ka mi djica ti"),
            "ko'a:1"
        );
        assert_eq!(
            frame_argument_slots("ko'a ka mi djica ti", TanruUnit, "djica"),
            "mi:1 ti:2"
        );
        // tu is an excess outer place: KA keeps it as a raw assignment only.
        assert_eq!(
            frame_argument_slots(
                "ti ka mi djica ce'u kei tu",
                Abstraction,
                "ka mi djica ce'u kei"
            ),
            "ti:1 tu:2"
        );
        assert_eq!(
            frame_argument_slots("ti ka mi djica ce'u kei tu", TanruUnit, "djica"),
            "mi:1 ce'u:2"
        );
        // A link on the abstraction stays on the abstraction; the body keeps its own.
        // djica takes mi at x1 and the whole description at x2 in all three rows.
        for input in [
            "mi djica lo ka ce'u klama kei be do",
            "mi djica lo ka ce'u klama kei be fa do",
            "mi djica lo ka ce'u klama be do be'o kei",
        ] {
            assert_eq!(
                frame_argument_slots(input, TanruUnit, "djica"),
                "mi:1 lo:2",
                "djica places for {input}"
            );
        }
        assert_eq!(
            frame_argument_slots(
                "mi djica lo ka ce'u klama kei be do",
                Abstraction,
                "ka ce'u klama kei"
            ),
            "do:2"
        );
        assert_eq!(
            frame_argument_slots("mi djica lo ka ce'u klama kei be do", TanruUnit, "klama"),
            "ce'u:1"
        );
        assert_eq!(
            frame_argument_slots(
                "mi djica lo ka ce'u klama kei be fa do",
                Abstraction,
                "ka ce'u klama kei"
            ),
            "do:1"
        );
        assert_eq!(
            frame_argument_slots("mi djica lo ka ce'u klama kei be fa do", TanruUnit, "klama"),
            "ce'u:1"
        );
        // A link inside the ka belongs to the body's own predicate, not to KA.
        assert_eq!(
            frame_argument_slots(
                "mi djica lo ka ce'u klama be do be'o kei",
                Abstraction,
                "ka ce'u klama be do be'o kei"
            ),
            ""
        );
        assert_eq!(
            frame_argument_slots(
                "mi djica lo ka ce'u klama be do be'o kei",
                TanruUnit,
                "klama"
            ),
            "ce'u:1 do:2"
        );
        // CO's seltau no longer leaks the body's fills either.
        assert_eq!(
            frame_argument_slots("mi broda co ka ce'u citka ti kei ta", TanruUnit, "citka"),
            "ce'u:1 ti:2"
        );
        assert_eq!(
            frame_argument_slots(
                "mi broda co ka ce'u citka ti kei ta",
                Abstraction,
                "ka ce'u citka ti kei"
            ),
            "ta:2"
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
                                place: first_place + 3
                            }),
                "following term must continue after linked arguments: {input}"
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
