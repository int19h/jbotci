//! Display model for semantic reference edges.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroUsize;

#[allow(unused_imports)]
use bityzba::{contract_trait, data, ensures, expensive_invariant, invariant, new, requires};
use jbotci_morphology::{
    Cmavo, PhonemeRenderOptions, Word, WordKind, WordLike, WordLikeData, canonicalize_text,
};
use jbotci_orthography::LojbanOrthography;
use jbotci_semantics::references::{
    DiscourseReferences, GeneratedReferenceAnalysis, GeneratedSyntaxIndex, PlaceAnalysis,
    PlaceFrameKind, PlaceSlot, RawSyntaxNodeId, ReferenceEdgeId, ReferenceKind, ReferenceTarget,
    SelbriPlaceFrame, SelbriPlaceFrameId, SumtiPlaceAssignment, SumtiPlaceAssignmentId,
    SyntaxNodeMetadata,
};
use jbotci_syntax::generated_model::{
    self as generated, AtomRef as GeneratedSyntaxAtomRef, NodeRef as GeneratedSyntaxNodeRef,
    SelbriSyntax as GeneratedSelbriSyntax, TreeNode as GeneratedSyntaxTreeNode,
};
use jbotci_tree::TreeVisitor;
use serde::{Deserialize, Serialize};

use crate::TreeRenderOptions;
use crate::supplied::supplied_fai;
use crate::tree::{TreeValue, word_kind_from_constructor, word_leaf_in_orthography};

/// Keep the assignment order so all the optional marks form one group,
/// even when the name of the last predicate sorts first.
#[invariant(!hint.is_empty())]
#[invariant(reading.shared_only || (!open && !close))]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct JoinLabel {
    pub order: usize,
    #[serde(default)]
    pub route: usize,
    pub reading: jbotci_semantics::references::JoinReading,
    pub open: bool,
    pub close: bool,
    pub hint: String,
}

#[requires(true)]
#[ensures(true)]
fn join_label(
    tree: &TreeValue,
    discourse: &DiscourseReferences,
    route: Option<jbotci_semantics::references::UseProjection>,
    places: &PlaceAnalysis,
    assignment: &SumtiPlaceAssignment,
    names: &HashMap<RawSyntaxNodeId, ReferenceSourceName>,
) -> Option<JoinLabel> {
    let reading = route.map_or(assignment.reading, |p| p.reading)?;
    let key = (assignment.id, route);
    let mut optional = Vec::new();
    let mut required = Vec::new();
    let mut first = None;
    let mut last = None;
    for id in places.assignments_for_sumti(assignment.sumti) {
        let a = places.assignment(*id)?;
        let paths = discourse.routes(*id);
        for index in 0..paths.map_or(1, |p| p.len()) {
            let path = paths.map(|p| p[index]);
            let Some(r) = path.map_or(a.reading, |p| p.reading) else {
                continue;
            };
            if r.join != reading.join || r.rank != reading.rank {
                continue;
            }
            // Count each terminal route, including sides without a marker.
            // Only the bracket endpoints depend on which marks the view prints.
            let frame = places.frame(path.map_or(a.frame, |p| p.origin))?;
            if !matches!(
                frame.propagation,
                jbotci_semantics::references::PlaceFramePropagation::None
            ) {
                continue;
            }
            let visible = displayed_place_frame_source_from_names(frame, names);
            let word = visible
                .and_then(|node| names.get(&node))
                .map(|n| n.lookup_word.clone())
                .or_else(|| {
                    word_for_syntax_id(tree, frame.node).map(|w| canonicalize_text(&w.text))
                })
                .unwrap_or_else(|| "predicate".to_owned());
            let label = format!(
                "{word} x{}",
                path.map_or(a.slot.numbered_index()?, |p| p.place.get())
            );
            if r.shared_only {
                if visible.is_some() {
                    first.get_or_insert((*id, path));
                    last = Some((*id, path));
                }
                optional.push(label);
            } else {
                required.push(label);
            }
        }
    }
    if optional.is_empty() || required.is_empty() {
        return None;
    }
    let common = required.join(" + ");
    Some(new!(JoinLabel {
        order: assignment.id.0,
        route: discourse
            .routes(assignment.id)
            .and_then(|paths| paths.iter().position(|p| Some(*p) == route))
            .unwrap_or_default(),
        reading,
        open: first == Some(key),
        close: last == Some(key),
        hint: format!("{} + {common} / {common} only", optional.join(" + "))
    }))
}

/// Mutually exclusive dictionary places for one argument of one predicate.
#[invariant(!self.hint.is_empty() && self.last > 0 && self.index <= self.last)]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub struct SlotAlternative {
    pub index: usize,
    pub last: usize,
    pub hint: String,
}

#[requires(true)]
#[ensures(true)]
fn slot_alternative(
    places: &PlaceAnalysis,
    discourse: &DiscourseReferences,
    a: &SumtiPlaceAssignment,
    route: Option<jbotci_semantics::references::UseProjection>,
    word: &str,
) -> Option<SlotAlternative> {
    let rank = route.map_or(a.slot.numbered_index()?, |p| p.place.get());
    if places.assignments_for_sumti(a.sumti).len() == 1 && discourse.routes(a.id).is_none() {
        return None;
    }
    let mut ranks = Vec::new();
    for id in places.assignments_for_sumti(a.sumti) {
        let other = places.assignment(*id)?;
        if a.frame != other.frame {
            continue;
        }
        if let Some(path) = route {
            for p in discourse.routes(*id)? {
                if p.origin == path.origin && !ranks.contains(&p.place.get()) {
                    ranks.push(p.place.get());
                }
            }
        } else if let Some(n) = other.slot.numbered_index()
            && !ranks.contains(&n)
        {
            ranks.push(n);
        }
    }
    if ranks.len() < 2 {
        return None;
    }
    let index = ranks.iter().position(|&n| n == rank)?;
    Some(new!(SlotAlternative {
        index,
        last: ranks.len() - 1,
        hint: ranks
            .iter()
            .map(|n| format!("{word} x{n}"))
            .collect::<Vec<_>>()
            .join(" / ")
    }))
}

/// A reference name. `stem` is the start of the word that the name stands
/// for, and `stem_kind` is the kind of that word. A view that writes the
/// stem in another orthography needs the kind, because Zbalermorna writes
/// vowels differently in some kinds of words.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[invariant(true)]
pub struct ReferenceName {
    pub choice: Option<String>,
    pub join: Option<JoinLabel>,
    pub stem: String,
    pub stem_kind: WordKind,
    pub occurrence: Option<NonZeroUsize>,
    pub alternative: Option<SlotAlternative>,
    pub slot: Option<ReferenceSlotName>,
}

/// How a view spells the start of a word in a reference label. The input is
/// a prefix in the spelling of the model, with the kind of its word. Two
/// different words can look the same in one view and not in another, so the
/// model needs the spelling to choose the prefixes.
pub type ReferenceStemSpelling<'a> = dyn Fn(&str, WordKind) -> String + 'a;

/// The spelling of a view that prints the prefixes of the model as they are.
#[requires(true)]
#[ensures(ret == stem)]
pub(crate) fn verbatim_stem(stem: &str, _kind: WordKind) -> String {
    stem.to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord)]
#[invariant(::Numbered(_) => true)]
#[invariant(::Modal(..) => true)]
#[invariant(::PlaceQuestion => true)]
#[invariant(::Fai => true)]
pub enum ReferenceSlotName {
    Numbered(u8),
    Modal(Vec<ReferenceSlotWord>),
    PlaceQuestion,
    Fai,
}

impl ReferenceSlotName {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn text(&self) -> String {
        match self {
            Self::Numbered(place) => place.to_string(),
            Self::Modal(words) if words.is_empty() => "modal".to_owned(),
            Self::Modal(words) => words
                .iter()
                .map(ReferenceSlotWord::text)
                .collect::<Vec<_>>()
                .join(" "),
            Self::PlaceQuestion => "place-question".to_owned(),
            Self::Fai => "fai".to_owned(),
        }
    }
}

/// The slot text of a `fai` place label in `orthography`. The slot names the
/// cmavo `fai`, so a view in another orthography writes it like a word
/// leaf, with `phonemes`. Latin keeps the plain text `fai`, which is also
/// the slot key.
#[requires(true)]
#[ensures(orthography == LojbanOrthography::Latin -> ret == "fai")]
#[ensures(!ret.is_empty())]
pub fn fai_slot_display_text(
    orthography: LojbanOrthography,
    phonemes: PhonemeRenderOptions,
) -> String {
    if orthography == LojbanOrthography::Latin {
        return Cmavo::Fai.canonical_text().to_owned();
    }
    supplied_fai().text(orthography, phonemes)
}

/// A Lojban word that a reference label quotes, with its kind. A view that
/// writes the word in another orthography needs the kind.
#[invariant(!text.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct ReferenceLabelWord {
    pub kind: WordKind,
    pub text: String,
}

/// One entry in the words of a modal place label.
#[invariant(::Word(_) => true)]
#[invariant(::SourceText(text) => !text.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum ReferenceSlotWord {
    /// A word of the tag.
    Word(ReferenceLabelWord),
    /// The source text of a tag that has no word tokens. The label keeps
    /// this text as the user typed it, in every orthography.
    SourceText(String),
}

impl ReferenceSlotWord {
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn text(&self) -> &str {
        match self.as_data() {
            data!(ReferenceSlotWord::Word(word)) => &word.text,
            data!(ReferenceSlotWord::SourceText(text)) => text,
        }
    }
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
#[invariant(true)]
pub struct ReferenceAnnotations {
    pub incoming: Vec<ReferenceName>,
    pub outgoing: Vec<ReferenceName>,
}

#[invariant(true)]
#[expensive_invariant(
    self.incoming.iter().enumerate().all(|(index, annotation)| !self.incoming[..index].contains(annotation)),
    "incoming rich annotations have no duplicates"
)]
#[expensive_invariant(
    self.outgoing.iter().enumerate().all(|(index, annotation)| !self.outgoing[..index].contains(annotation)),
    "outgoing rich annotations have no duplicates"
)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct RichReferenceAnnotations {
    pub incoming: Vec<RichReferenceAnnotation>,
    pub outgoing: Vec<RichReferenceAnnotation>,
}

#[invariant(!self.name.stem.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RichReferenceAnnotation {
    pub name: ReferenceName,
    pub source: ReferenceAnnotationSource,
}

#[invariant(::PlaceFrame { display_word, lookup_word, .. } => !display_word.is_empty() && !lookup_word.is_empty())]
#[invariant(::PlaceAssignment { display_word, lookup_word, .. } => !display_word.is_empty() && !lookup_word.is_empty())]
#[invariant(::DiscourseEdge { display_word, lookup_word, .. } => !display_word.is_empty() && !lookup_word.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ReferenceAnnotationSource {
    PlaceFrame {
        frame: SelbriPlaceFrameId,
        source_node: RawSyntaxNodeId,
        display_word: String,
        lookup_word: String,
    },
    PlaceAssignment {
        frame: SelbriPlaceFrameId,
        assignment: SumtiPlaceAssignmentId,
        source_node: RawSyntaxNodeId,
        target_node: RawSyntaxNodeId,
        display_word: String,
        lookup_word: String,
    },
    DiscourseEdge {
        edge: ReferenceEdgeId,
        kind: ReferenceKind,
        source_node: RawSyntaxNodeId,
        target_node: RawSyntaxNodeId,
        display_word: String,
        lookup_word: String,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
pub struct ReferenceDisplayModel {
    incoming_by_node: BTreeMap<RawSyntaxNodeId, Vec<RichReferenceAnnotation>>,
    outgoing_by_node: BTreeMap<RawSyntaxNodeId, Vec<RichReferenceAnnotation>>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
#[invariant(true)]
struct ReferenceSource {
    node: RawSyntaxNodeId,
    word: ReferenceLabelWord,
    pro_cmavo: bool,
    preorder: usize,
}

#[invariant(!self.name.stem.is_empty())]
#[invariant(!self.display_word.is_empty())]
#[invariant(!self.lookup_word.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
struct ReferenceSourceName {
    name: ReferenceName,
    display_word: String,
    lookup_word: String,
}

impl ReferenceDisplayModel {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn new_generated(
        analysis: &GeneratedReferenceAnalysis<'_>,
        tree: &TreeValue,
        source: &str,
        options: TreeRenderOptions,
        stem_spelling: &ReferenceStemSpelling<'_>,
    ) -> Self {
        Self::from_analysis_view(analysis, tree, source, options, stem_spelling)
    }

    #[requires(true)]
    #[ensures(true)]
    fn from_analysis_view<'tree, A>(
        analysis: &A,
        tree: &TreeValue,
        source: &str,
        options: TreeRenderOptions,
        stem_spelling: &ReferenceStemSpelling<'_>,
    ) -> Self
    where
        A: ReferenceAnalysisView<'tree>,
    {
        let visible_words = visible_word_texts(tree);
        let sources = reference_sources(analysis, tree);
        let source_names = source_names(&sources, &visible_words, stem_spelling);
        let mut model = Self {
            incoming_by_node: BTreeMap::new(),
            outgoing_by_node: BTreeMap::new(),
        };
        model.add_place_annotations(analysis, tree, source, options, &source_names);
        model.add_discourse_annotations(analysis, tree, source, &source_names);
        model
    }

    /// The names that a text view prints at `syntax_ids`. Text has no place
    /// for the identity of a reference, so each name occurs once in each
    /// direction. A view that can follow a reference uses
    /// [`Self::rich_annotations_for_syntax_ids`].
    #[requires(true)]
    #[ensures(ret.incoming.windows(2).all(|pair| pair[0] < pair[1]))]
    #[ensures(ret.outgoing.windows(2).all(|pair| pair[0] < pair[1]))]
    pub fn annotations_for_syntax_ids(
        &self,
        syntax_ids: &[RawSyntaxNodeId],
    ) -> ReferenceAnnotations {
        ReferenceAnnotations {
            incoming: sorted_unique_names(&self.incoming_by_node, syntax_ids),
            outgoing: sorted_unique_names(&self.outgoing_by_node, syntax_ids),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn rich_annotations_for_syntax_ids(
        &self,
        syntax_ids: &[RawSyntaxNodeId],
    ) -> RichReferenceAnnotations {
        let mut incoming = Vec::new();
        let mut outgoing = Vec::new();
        for id in syntax_ids {
            if let Some(annotations) = self.incoming_by_node.get(id) {
                extend_unique_rich_annotations(&mut incoming, annotations.iter().cloned());
            }
            if let Some(annotations) = self.outgoing_by_node.get(id) {
                extend_unique_rich_annotations(&mut outgoing, annotations.iter().cloned());
            }
        }
        new!(RichReferenceAnnotations { incoming, outgoing })
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_place_annotations<'tree, A>(
        &mut self,
        analysis: &A,
        tree: &TreeValue,
        source: &str,
        options: TreeRenderOptions,
        source_names: &HashMap<RawSyntaxNodeId, ReferenceSourceName>,
    ) where
        A: ReferenceAnalysisView<'tree>,
    {
        for frame in analysis.place_analysis().frames() {
            if analysis
                .place_analysis()
                .assignments_for_frame(frame.id)
                .is_empty()
            {
                continue;
            }
            let Some(source_node) = displayed_place_frame_source_from_names(frame, source_names)
            else {
                continue;
            };
            let Some(source_name) = source_names.get(&source_node).cloned() else {
                continue;
            };
            let base_name = source_name.name.clone();
            let lookup_word = analysis
                .place_analysis()
                .assignments_for_frame(frame.id)
                .iter()
                .find_map(|id| analysis.discourse_references().projection(*id))
                .and_then(|p| analysis.place_analysis().frame(p.origin))
                .and_then(|origin| word_for_syntax_id(tree, origin.node))
                .map(|word| canonicalize_text(&word.text))
                .unwrap_or_else(|| source_name.lookup_word.clone());
            self.outgoing_by_node
                .entry(source_node)
                .or_default()
                .push(new!(RichReferenceAnnotation {
                    name: base_name.clone(),
                    source: new!(ReferenceAnnotationSource::PlaceFrame {
                        frame: frame.id,
                        source_node,
                        display_word: source_name.display_word.clone(),
                        lookup_word: lookup_word.clone(),
                    }),
                }));
            for assignment_id in analysis.place_analysis().assignments_for_frame(frame.id) {
                let Some(assignment) = analysis.place_analysis().assignment(*assignment_id) else {
                    continue;
                };
                let discourse = analysis.discourse_references();
                let paths = discourse.routes(*assignment_id);
                for index in 0..paths.map_or(1, |r| r.len()) {
                    let path = paths.map(|p| p[index]);
                    let origin = path
                        .and_then(|p| analysis.place_analysis().frame(p.origin))
                        .and_then(|f| displayed_place_frame_source_from_names(f, source_names))
                        .and_then(|id| source_names.get(&id));
                    let mut place_name = if paths.is_some_and(|r| r.len() > 1) {
                        origin.map_or(&base_name, |n| &n.name)
                    } else {
                        &base_name
                    }
                    .clone();
                    let lookup_word = origin.map_or(&lookup_word, |n| &n.lookup_word);
                    place_name.alternative = slot_alternative(
                        analysis.place_analysis(),
                        discourse,
                        assignment,
                        path,
                        lookup_word,
                    );
                    place_name.join = join_label(
                        tree,
                        discourse,
                        path,
                        analysis.place_analysis(),
                        assignment,
                        source_names,
                    );
                    place_name.slot = Some(match path {
                        Some(p) => ReferenceSlotName::Numbered(p.place.get()),
                        None => reference_slot_name_for_assignment(
                            analysis, assignment, source, options,
                        ),
                    });
                    self.incoming_by_node
                        .entry(assignment.sumti.0)
                        .or_default()
                        .push(new!(RichReferenceAnnotation {
                            name: place_name,
                            source: new!(ReferenceAnnotationSource::PlaceAssignment {
                                frame: frame.id,
                                assignment: *assignment_id,
                                source_node,
                                target_node: assignment.sumti.0,
                                display_word: source_name.display_word.clone(),
                                lookup_word: lookup_word.clone(),
                            }),
                        }));
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn add_discourse_annotations<'tree, A>(
        &mut self,
        analysis: &A,
        tree: &TreeValue,
        source: &str,
        source_names: &HashMap<RawSyntaxNodeId, ReferenceSourceName>,
    ) where
        A: ReferenceAnalysisView<'tree>,
    {
        for edge in analysis.discourse_references().edges() {
            let targets = reference_targets(analysis, &edge.target);
            let choice = if matches!(edge.target, ReferenceTarget::AmbiguousNodes(_)) {
                let mut hints = Vec::new();
                for &id in targets {
                    if let Some(meta) = analysis.syntax_index().metadata(id)
                        && let (Some(first), Some(last)) =
                            (&meta.first_source_span, &meta.last_source_span)
                        && let Some(text) = source.get(first.byte_start..last.byte_end)
                    {
                        hints.push(format!("{text} [{}..{}]", first.char_start, last.char_end));
                    }
                }
                if edge.includes_unspecified {
                    hints.push("unspecified".to_owned());
                }
                Some(hints.join(" / "))
            } else {
                None
            };
            for &target in targets {
                if !contains_syntax_id(tree, target) {
                    continue;
                }
                let Some(source_name) = source_names.get(&edge.source).cloned() else {
                    continue;
                };
                let source_name = source_name.into_data();
                let mut name = source_name.name;
                name.choice = choice.clone();
                name.slot = reference_slot_for_discourse_edge_kind(edge.kind.clone());
                // Both ends get the same record, so each end knows the edge that
                // joins it to the other.
                let annotation = new!(RichReferenceAnnotation {
                    name,
                    source: new!(ReferenceAnnotationSource::DiscourseEdge {
                        edge: edge.id,
                        kind: edge.kind,
                        source_node: edge.source,
                        target_node: target,
                        display_word: source_name.display_word,
                        lookup_word: source_name.lookup_word,
                    }),
                });
                self.outgoing_by_node
                    .entry(edge.source)
                    .or_default()
                    .push(annotation.clone());
                self.incoming_by_node
                    .entry(target)
                    .or_default()
                    .push(annotation);
            }
        }
    }
}

#[contract_trait]
trait ReferenceAnalysisView<'tree> {
    type Index: ReferenceIndexView<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn syntax_index(&self) -> &Self::Index;

    #[requires(true)]
    #[ensures(true)]
    fn place_analysis(&self) -> &PlaceAnalysis;

    #[requires(true)]
    #[ensures(true)]
    fn discourse_references(&self) -> &DiscourseReferences;
}

#[contract_trait]
impl<'tree> ReferenceAnalysisView<'tree> for GeneratedReferenceAnalysis<'tree> {
    type Index = GeneratedSyntaxIndex<'tree>;

    fn syntax_index(&self) -> &Self::Index {
        &self.syntax_index
    }

    fn place_analysis(&self) -> &PlaceAnalysis {
        &self.place_analysis
    }

    fn discourse_references(&self) -> &DiscourseReferences {
        &self.discourse_references
    }
}

#[contract_trait]
trait ReferenceIndexView<'tree> {
    #[requires(true)]
    #[ensures(true)]
    fn metadata(&self, id: RawSyntaxNodeId) -> Option<&SyntaxNodeMetadata>;

    #[requires(true)]
    #[ensures(true)]
    fn termset_ancestor_for_term(&self, term: RawSyntaxNodeId) -> Option<RawSyntaxNodeId>;

    #[requires(true)]
    #[ensures(true)]
    fn sumti_is_omitted_placeholder(&self, sumti: RawSyntaxNodeId) -> bool;

    #[requires(true)]
    #[ensures(true)]
    fn modal_slot_words(
        &self,
        tag: RawSyntaxNodeId,
        source: &str,
        options: TreeRenderOptions,
    ) -> Vec<ReferenceSlotWord>;

    #[requires(true)]
    #[ensures(true)]
    fn reference_slot_name_for_place_slot(
        &self,
        slot: PlaceSlot,
        source: &str,
        options: TreeRenderOptions,
    ) -> ReferenceSlotName {
        match slot {
            PlaceSlot::Numbered(place) => ReferenceSlotName::Numbered(place.get()),
            PlaceSlot::Modal(Some(tag)) => {
                ReferenceSlotName::Modal(self.modal_slot_words(tag, source, options))
            }
            PlaceSlot::Modal(None) => ReferenceSlotName::Modal(Vec::new()),
            PlaceSlot::PlaceQuestion => ReferenceSlotName::PlaceQuestion,
            PlaceSlot::Fai => ReferenceSlotName::Fai,
        }
    }
}

#[contract_trait]
impl<'tree> ReferenceIndexView<'tree> for GeneratedSyntaxIndex<'tree> {
    fn metadata(&self, id: RawSyntaxNodeId) -> Option<&SyntaxNodeMetadata> {
        GeneratedSyntaxIndex::metadata(self, id)
    }

    fn termset_ancestor_for_term(&self, term: RawSyntaxNodeId) -> Option<RawSyntaxNodeId> {
        let mut current = Some(term);
        while let Some(node) = current {
            if self.node(node).is_some_and(|syntax| {
                matches!(
                    syntax,
                    GeneratedSyntaxNodeRef::TermSyntaxTermsetGroup(_)
                        | GeneratedSyntaxNodeRef::SimpleTermSyntaxNuhiTermset(_)
                        | GeneratedSyntaxNodeRef::NuhiTermsetSyntax(_)
                        | GeneratedSyntaxNodeRef::TermsetGroupSyntax(_)
                )
            }) {
                return Some(node);
            }
            current =
                GeneratedSyntaxIndex::metadata(self, node).and_then(|metadata| metadata.parent);
        }
        None
    }

    fn sumti_is_omitted_placeholder(&self, sumti: RawSyntaxNodeId) -> bool {
        self.node(sumti).is_some_and(|node| {
            matches!(
                node,
                GeneratedSyntaxNodeRef::TaggedElidedSumtiSyntax(_)
                    | GeneratedSyntaxNodeRef::TaggedOrElidedSumtiSyntaxTaggedElidedSumti(_)
            )
        })
    }

    fn modal_slot_words(
        &self,
        tag: RawSyntaxNodeId,
        source: &str,
        options: TreeRenderOptions,
    ) -> Vec<ReferenceSlotWord> {
        generated_modal_slot_words(self, tag, source, options)
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|slot| matches!(slot, ReferenceSlotName::Numbered(1 | 2))))]
fn reference_slot_for_discourse_edge_kind(kind: ReferenceKind) -> Option<ReferenceSlotName> {
    match kind {
        ReferenceKind::RelativePhraseHead => Some(ReferenceSlotName::Numbered(1)),
        ReferenceKind::RelativePhraseArgument => Some(ReferenceSlotName::Numbered(2)),
        ReferenceKind::SumtiAssociation
        | ReferenceKind::ProBridiAssignment
        | ReferenceKind::Koha
        | ReferenceKind::Ri
        | ReferenceKind::Cehu
        | ReferenceKind::Letter
        | ReferenceKind::Ra
        | ReferenceKind::Ru
        | ReferenceKind::Keha
        | ReferenceKind::VohaSeries
        | ReferenceKind::DaSeries
        | ReferenceKind::BrodaSeries
        | ReferenceKind::PlaceSelection
        | ReferenceKind::GohaSeries
        | ReferenceKind::Utterance => None,
    }
}

#[requires(true)]
#[ensures(ret.windows(2).all(|pair| pair[0] < pair[1]))]
fn sorted_unique_names(
    annotations_by_node: &BTreeMap<RawSyntaxNodeId, Vec<RichReferenceAnnotation>>,
    syntax_ids: &[RawSyntaxNodeId],
) -> Vec<ReferenceName> {
    let names = syntax_ids
        .iter()
        .filter_map(|id| annotations_by_node.get(id))
        .flatten()
        .map(|annotation| &annotation.name)
        .collect::<BTreeSet<_>>();
    names.into_iter().cloned().collect()
}

#[requires(true)]
#[ensures(target.len() >= old(target.len()))]
fn extend_unique_rich_annotations(
    target: &mut Vec<RichReferenceAnnotation>,
    source: impl IntoIterator<Item = RichReferenceAnnotation>,
) {
    for item in source {
        if !target.iter().any(|existing| existing == &item) {
            target.push(item);
        }
    }
}

#[requires(true)]
#[ensures(ret.windows(2).all(|pair| pair[0].preorder < pair[1].preorder))]
fn reference_sources<'tree, A>(analysis: &A, tree: &TreeValue) -> Vec<ReferenceSource>
where
    A: ReferenceAnalysisView<'tree>,
{
    let mut nodes = BTreeMap::<RawSyntaxNodeId, bool>::new();
    for frame in analysis.place_analysis().frames().iter().filter(|frame| {
        !analysis
            .place_analysis()
            .assignments_for_frame(frame.id)
            .is_empty()
    }) {
        if let Some(source) = displayed_place_frame_source_in_tree(frame, tree) {
            nodes.entry(source).or_insert(false);
        }
    }
    for assignment in analysis.place_analysis().assignments() {
        if let Some(routes) = analysis.discourse_references().routes(assignment.id) {
            for route in routes {
                if let Some(frame) = analysis.place_analysis().frame(route.origin)
                    && let Some(node) = displayed_place_frame_source_in_tree(frame, tree)
                {
                    nodes.entry(node).or_insert(false);
                }
            }
        }
    }
    for edge in analysis.discourse_references().edges() {
        if !reference_targets(analysis, &edge.target)
            .iter()
            .any(|&target| contains_syntax_id(tree, target))
        {
            continue;
        }
        let is_pro_cmavo = edge.kind != ReferenceKind::BrodaSeries
            && word_for_syntax_id(tree, edge.source)
                .is_some_and(|word| word.kind == WordKind::Cmavo);
        nodes
            .entry(edge.source)
            .and_modify(|pro_cmavo| *pro_cmavo |= is_pro_cmavo)
            .or_insert(is_pro_cmavo);
    }
    let mut sources = nodes
        .into_iter()
        .filter_map(|(node, pro_cmavo)| {
            let word = word_for_syntax_id(tree, node)?;
            let preorder = analysis
                .syntax_index()
                .metadata(node)
                .map(|metadata| metadata.preorder)
                .unwrap_or(node.0);
            Some(ReferenceSource {
                node,
                word,
                pro_cmavo,
                preorder,
            })
        })
        .collect::<Vec<_>>();
    sources.sort_by_key(|source| source.preorder);
    sources
}

/// Name every source once. Both ends of a reference and all the rows of its
/// card reuse that name.
#[requires(sources.windows(2).all(|pair| pair[0].preorder < pair[1].preorder), "sources are distinct nodes in preorder")]
#[ensures(ret.len() == sources.len())]
#[expensive_ensures(stems_name_one_word(sources, &ret, stem_spelling))]
fn source_names(
    sources: &[ReferenceSource],
    visible_words: &HashSet<String>,
    stem_spelling: &ReferenceStemSpelling<'_>,
) -> HashMap<RawSyntaxNodeId, ReferenceSourceName> {
    let mut words = shortest_prefixes(sources, stem_spelling);
    lengthen_equal_stems(&mut words, stem_spelling);
    number_sources(sources, visible_words, &words)
}

/// Whether sources with the same stem in the view always have the same full
/// spelling in the view.
#[requires(true)]
#[ensures(true)]
fn stems_name_one_word(
    sources: &[ReferenceSource],
    names: &HashMap<RawSyntaxNodeId, ReferenceSourceName>,
    stem_spelling: &ReferenceStemSpelling<'_>,
) -> bool {
    let mut words = HashMap::<String, String>::new();
    sources.iter().all(|source| {
        let kind = source.word.kind;
        let word = stem_spelling(&source.word.text, kind);
        names.get(&source.node).is_some_and(|name| {
            words
                .entry(stem_spelling(&name.name.stem, kind))
                .or_insert_with(|| word.clone())
                == &word
        })
    })
}

/// A distinct source word and the prefix that stands for it in labels.
#[invariant(*prefix_end > 0 && word.text.is_char_boundary(*prefix_end))]
#[invariant(!stem.is_empty() && !full_spelling.is_empty())]
#[derive(Debug, Clone)]
struct AbbreviatedWord<'a> {
    word: &'a ReferenceLabelWord,
    prefix_end: usize,
    /// The prefix as the view spells it.
    stem: String,
    /// The whole word as the view spells it.
    full_spelling: String,
}

impl<'a> AbbreviatedWord<'a> {
    #[requires(prefix_end > 0 && word.text.is_char_boundary(prefix_end))]
    #[ensures(ret.prefix_end == prefix_end)]
    fn new(
        word: &'a ReferenceLabelWord,
        prefix_end: usize,
        stem_spelling: &ReferenceStemSpelling<'_>,
    ) -> Self {
        new!(AbbreviatedWord {
            word,
            prefix_end,
            stem: stem_spelling(&word.text[..prefix_end], word.kind),
            full_spelling: stem_spelling(&word.text, word.kind),
        })
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn prefix(&self) -> &'a str {
        &self.word.text[..self.prefix_end]
    }

    /// The same word with the next prefix that the view spells in another way.
    /// One more character is not always enough, because Cyrillic does not
    /// write an apostrophe.
    #[requires(self.stem != self.full_spelling)]
    #[ensures(ret.prefix_end > old(self.prefix_end) && ret.stem != old(self.stem.clone()))]
    fn lengthened(self, stem_spelling: &ReferenceStemSpelling<'_>) -> Self {
        let word = self.word;
        let text = &word.text;
        let (prefix_end, stem) = text[self.prefix_end..]
            .char_indices()
            .map(|(offset, character)| self.prefix_end + offset + character.len_utf8())
            .map(|end| (end, stem_spelling(&text[..end], word.kind)))
            .find(|(_, stem)| *stem != self.stem)
            .expect("the whole word has another spelling than its prefix");
        self.with_data(data! {
            prefix_end: prefix_end,
            stem: stem,
        })
    }
}

/// The first prefix of each distinct source word, before the view can make
/// two of them equal. A pro-word keeps its full form. The ordinary words with
/// the same first letter share one width, which is the shortest width that
/// separates them all.
#[requires(true)]
#[ensures(true)]
fn shortest_prefixes<'a>(
    sources: &'a [ReferenceSource],
    stem_spelling: &ReferenceStemSpelling<'_>,
) -> Vec<AbbreviatedWord<'a>> {
    let pro_words = sources
        .iter()
        .filter(|source| source.pro_cmavo)
        .map(|source| source.word.text.as_str())
        .collect::<HashSet<_>>();
    let ordinary_words = sources
        .iter()
        .map(|source| source.word.text.as_str())
        .filter(|text| !pro_words.contains(text))
        .collect::<BTreeSet<_>>();
    // The words with a common prefix are adjacent in sorted order, so the
    // longest common prefix of a group is one of two neighbors.
    let mut widths = HashMap::<Option<char>, usize>::new();
    let mut previous = "";
    for text in ordinary_words {
        let common = previous
            .chars()
            .zip(text.chars())
            .take_while(|(left, right)| left == right)
            .count();
        let width = widths.entry(text.chars().next()).or_insert(1);
        *width = (*width).max(common + 1);
        previous = text;
    }
    sources
        .iter()
        .map(|source| &source.word)
        .collect::<BTreeSet<_>>()
        .into_iter()
        .map(|word| {
            let text = &word.text;
            let width = widths
                .get(&text.chars().next())
                .filter(|_| !pro_words.contains(text.as_str()));
            let prefix_end = width
                .and_then(|width| text.char_indices().nth(*width))
                .map_or(text.len(), |(end, _)| end);
            AbbreviatedWord::new(word, prefix_end, stem_spelling)
        })
        .collect()
}

/// Lengthen prefixes until no two words with different full spellings have
/// the same stem in the view.
///
/// Words with the same full spelling look the same at any length, so they
/// move as one group. When several groups have one stem, one of them can
/// keep it: the group whose whole word is that stem, or else the group that
/// was alone at the stem before any prefix grew. Every other group moves on.
/// All the moves of a round use the same state, so the order of the words
/// has no effect. A prefix only grows, so the rounds end. At full length, two
/// groups are always apart.
#[requires(true)]
#[ensures(words.len() == old(words.len()))]
#[expensive_ensures(words.iter().all(|word| words.iter().all(|other| word.stem != other.stem || word.full_spelling == other.full_spelling)))]
fn lengthen_equal_stems(
    words: &mut [AbbreviatedWord<'_>],
    stem_spelling: &ReferenceStemSpelling<'_>,
) {
    let mut buckets = BTreeMap::<String, BTreeMap<String, Vec<usize>>>::new();
    for (index, word) in words.iter().enumerate() {
        buckets
            .entry(word.stem.clone())
            .or_default()
            .entry(word.full_spelling.clone())
            .or_default()
            .push(index);
    }
    let first_holders = buckets
        .iter()
        .filter(|(_, groups)| groups.len() == 1)
        .filter_map(|(stem, groups)| Some((stem.clone(), groups.keys().next()?.clone())))
        .collect::<HashMap<_, _>>();
    let mut changed_stems = buckets.keys().cloned().collect::<BTreeSet<_>>();
    while !changed_stems.is_empty() {
        let mut movers = Vec::new();
        for stem in std::mem::take(&mut changed_stems) {
            let Some(groups) = buckets.get_mut(&stem).filter(|groups| groups.len() > 1) else {
                continue;
            };
            let keeper = if groups.contains_key(&stem) {
                Some(&stem)
            } else {
                first_holders.get(&stem)
            };
            groups.retain(|full_spelling, members| {
                let stays = Some(&*full_spelling) == keeper;
                if !stays {
                    movers.append(members);
                }
                stays
            });
        }
        for index in movers {
            words[index] = words[index].clone().lengthened(stem_spelling);
            let word = &words[index];
            changed_stems.insert(word.stem.clone());
            buckets
                .entry(word.stem.clone())
                .or_default()
                .entry(word.full_spelling.clone())
                .or_default()
                .push(index);
        }
    }
}

/// Number the sources that share a stem in the view, in preorder. A stem of
/// one source has no number, unless its prefix is also a word of the text.
#[requires(sources.iter().all(|source| words.iter().any(|word| *word.word == source.word)))]
#[ensures(ret.len() == sources.len())]
fn number_sources(
    sources: &[ReferenceSource],
    visible_words: &HashSet<String>,
    words: &[AbbreviatedWord<'_>],
) -> HashMap<RawSyntaxNodeId, ReferenceSourceName> {
    let words = words
        .iter()
        .map(|word| (word.word, word))
        .collect::<HashMap<_, _>>();
    let mut sources_by_stem = BTreeMap::<&str, Vec<&ReferenceSource>>::new();
    for source in sources {
        sources_by_stem
            .entry(&words[&source.word].stem)
            .or_default()
            .push(source);
    }
    let mut names = HashMap::with_capacity(sources.len());
    for sources in sources_by_stem.into_values() {
        let repeated = sources.len() > 1;
        for (index, source) in sources.into_iter().enumerate() {
            let prefix = words[&source.word].prefix();
            let numbered = repeated || visible_words.contains(prefix);
            names.insert(
                source.node,
                new!(ReferenceSourceName {
                    name: ReferenceName {
                        choice: None,
                        join: None,
                        alternative: None,
                        stem: prefix.to_owned(),
                        stem_kind: source.word.kind,
                        occurrence: numbered
                            .then(|| NonZeroUsize::new(index + 1).expect("index is one-based")),
                        slot: None,
                    },
                    display_word: source.word.text.clone(),
                    lookup_word: canonicalize_text(&source.word.text),
                }),
            );
        }
    }
    names
}

#[requires(true)]
#[ensures(true)]
fn reference_targets<'a, 'tree, A>(
    analysis: &'a A,
    target: &'a ReferenceTarget,
) -> &'a [RawSyntaxNodeId]
where
    A: ReferenceAnalysisView<'tree>,
{
    match target {
        ReferenceTarget::ResolvedNode(node) => std::slice::from_ref(node),
        ReferenceTarget::ResolvedFrame(frame) => analysis
            .place_analysis()
            .frame(*frame)
            .map_or(&[], |f| std::slice::from_ref(&f.node)),
        ReferenceTarget::AmbiguousNodes(nodes) => nodes,
        ReferenceTarget::Unresolved(_) | ReferenceTarget::Vague(_) => &[],
    }
}

#[requires(true)]
#[ensures(true)]
fn displayed_place_frame_source_from_names(
    frame: &SelbriPlaceFrame,
    source_names: &HashMap<RawSyntaxNodeId, ReferenceSourceName>,
) -> Option<RawSyntaxNodeId> {
    displayed_place_frame_candidates(frame).find(|node| source_names.contains_key(node))
}

#[requires(true)]
#[ensures(true)]
fn displayed_place_frame_source_in_tree(
    frame: &SelbriPlaceFrame,
    tree: &TreeValue,
) -> Option<RawSyntaxNodeId> {
    displayed_place_frame_candidates(frame).find(|node| word_for_syntax_id(tree, *node).is_some())
}

#[requires(true)]
#[ensures(true)]
fn displayed_place_frame_candidates(
    frame: &SelbriPlaceFrame,
) -> impl Iterator<Item = RawSyntaxNodeId> + '_ {
    let displayable = matches!(
        frame.kind,
        PlaceFrameKind::BaseSelbri | PlaceFrameKind::TanruUnit
    );
    [
        displayable.then_some(frame.node),
        displayable
            .then_some(())
            .and_then(|_| frame.tanru_unit.map(|tanru_unit| tanru_unit.0)),
        displayable
            .then_some(())
            .and_then(|_| frame.selbri.map(|selbri| selbri.0)),
    ]
    .into_iter()
    .flatten()
}

#[requires(true)]
#[ensures(true)]
pub fn generated_reference_slot_name_for_place_slot(
    slot: PlaceSlot,
    index: &GeneratedSyntaxIndex<'_>,
    source: &str,
    options: TreeRenderOptions,
) -> ReferenceSlotName {
    ReferenceIndexView::reference_slot_name_for_place_slot(index, slot, source, options)
}

#[requires(true)]
#[ensures(true)]
fn reference_slot_name_for_assignment<'tree, A>(
    analysis: &A,
    assignment: &SumtiPlaceAssignment,
    source: &str,
    options: TreeRenderOptions,
) -> ReferenceSlotName
where
    A: ReferenceAnalysisView<'tree>,
{
    let slot = governed_termset_display_slot(analysis, assignment)
        .unwrap_or_else(|| analysis.discourse_references().dictionary_slot(assignment));
    analysis
        .syntax_index()
        .reference_slot_name_for_place_slot(slot, source, options)
}

#[requires(true)]
#[ensures(ret.is_none_or(|slot| matches!(slot, PlaceSlot::Modal(Some(_)))))]
fn governed_termset_display_slot<'tree, A>(
    analysis: &A,
    assignment: &SumtiPlaceAssignment,
) -> Option<PlaceSlot>
where
    A: ReferenceAnalysisView<'tree>,
{
    let PlaceSlot::Numbered(_) = assignment.slot else {
        return None;
    };
    let term = assignment.term?;
    let termset = analysis.syntax_index().termset_ancestor_for_term(term.0)?;
    let termset_order = source_order_for_node(analysis.syntax_index(), termset)?;
    analysis
        .place_analysis()
        .assignments_for_frame(assignment.frame)
        .iter()
        .filter_map(|assignment_id| {
            let modal_assignment = analysis.place_analysis().assignment(*assignment_id)?;
            let PlaceSlot::Modal(Some(tag)) = modal_assignment.slot else {
                return None;
            };
            if !analysis
                .syntax_index()
                .sumti_is_omitted_placeholder(modal_assignment.sumti.0)
            {
                return None;
            }
            let modal_order = source_order_for_node(analysis.syntax_index(), tag)?;
            if modal_order >= termset_order {
                return None;
            }
            let following =
                nearest_following_termset_for_assignment(analysis, modal_assignment, modal_order)?;
            (following == termset).then_some((modal_order, tag))
        })
        .max_by_key(|(order, _tag)| *order)
        .map(|(_order, tag)| PlaceSlot::Modal(Some(tag)))
}

#[requires(true)]
#[ensures(true)]
fn nearest_following_termset_for_assignment<'tree, A>(
    analysis: &A,
    assignment: &SumtiPlaceAssignment,
    assignment_order: usize,
) -> Option<RawSyntaxNodeId>
where
    A: ReferenceAnalysisView<'tree>,
{
    analysis
        .place_analysis()
        .assignments_for_frame(assignment.frame)
        .iter()
        .filter_map(|assignment_id| {
            let candidate = analysis.place_analysis().assignment(*assignment_id)?;
            let term = candidate.term?;
            let termset = analysis.syntax_index().termset_ancestor_for_term(term.0)?;
            let termset_order = source_order_for_node(analysis.syntax_index(), termset)?;
            (termset_order > assignment_order).then_some((termset_order, termset))
        })
        .min_by_key(|(order, _termset)| *order)
        .map(|(_order, termset)| termset)
}

#[requires(true)]
#[ensures(true)]
fn source_order_for_node<'tree, I>(index: &I, node: RawSyntaxNodeId) -> Option<usize>
where
    I: ReferenceIndexView<'tree>,
{
    index.metadata(node).map(|metadata| metadata.leaf_start)
}

#[requires(true)]
#[ensures(true)]
fn generated_modal_slot_words(
    index: &GeneratedSyntaxIndex<'_>,
    tag: RawSyntaxNodeId,
    source: &str,
    options: TreeRenderOptions,
) -> Vec<ReferenceSlotWord> {
    match index.node(tag) {
        Some(GeneratedSyntaxNodeRef::FihoTenseSyntax(tense)) => {
            generated_words_for_relation(&tense.selbri, source, options)
        }
        Some(GeneratedSyntaxNodeRef::TenseModalSyntax(tense)) => {
            generated_words_for_tense_modal(tense, source, options)
        }
        Some(node) => {
            let words = generated_words_for_node(node, source, options);
            if words.is_empty() {
                generated_source_span_words(index, tag, source)
            } else {
                words
            }
        }
        None => Vec::new(),
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_source_span_words(
    index: &GeneratedSyntaxIndex<'_>,
    node: RawSyntaxNodeId,
    source: &str,
) -> Vec<ReferenceSlotWord> {
    index
        .metadata(node)
        .into_iter()
        .filter_map(|metadata| generated_metadata_source_text(metadata, source))
        .map(|text| new!(ReferenceSlotWord::SourceText(text)))
        .collect()
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| !text.is_empty()))]
fn generated_metadata_source_text(metadata: &SyntaxNodeMetadata, source: &str) -> Option<String> {
    let first = metadata.first_source_span.as_ref()?;
    let last = metadata.last_source_span.as_ref()?;
    // Reference labels preserve the user's raw spacing between boundary tokens.
    source
        .get(first.byte_start..last.byte_end)
        .filter(|text| !text.is_empty())
        .map(str::to_owned)
}

#[requires(true)]
#[ensures(true)]
fn generated_words_for_tense_modal(
    tense: &generated::TenseModalSyntax,
    source: &str,
    options: TreeRenderOptions,
) -> Vec<ReferenceSlotWord> {
    match tense.0.as_ref() {
        generated::TenseModalBodySyntax::TenseModalAtom(atom) => {
            generated_words_for_tense_modal_atom(atom, source, options)
        }
        generated::TenseModalBodySyntax::ConnectedTenseModal(connected) => {
            let mut words = generated_words_for_tense_modal_atom(&connected.first, source, options);
            for continuation in &connected.continuations {
                words.extend(generated_words_for_node(
                    GeneratedSyntaxNodeRef::ConnectedTenseModalContinuationSyntax(continuation),
                    source,
                    options,
                ));
            }
            words
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_words_for_tense_modal_atom(
    atom: &generated::TenseModalAtomSyntax,
    source: &str,
    options: TreeRenderOptions,
) -> Vec<ReferenceSlotWord> {
    match atom {
        generated::TenseModalAtomSyntax::FihoTense(tense) => {
            generated_words_for_relation(&tense.selbri, source, options)
        }
        _ => generated_words_for_node(generated_tense_modal_atom_node_ref(atom), source, options),
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_tense_modal_atom_node_ref(
    atom: &generated::TenseModalAtomSyntax,
) -> GeneratedSyntaxNodeRef<'_> {
    match atom {
        generated::TenseModalAtomSyntax::CompositeTense(_) => {
            GeneratedSyntaxNodeRef::TenseModalAtomSyntaxCompositeTense(atom)
        }
        generated::TenseModalAtomSyntax::FihoTense(_) => {
            GeneratedSyntaxNodeRef::TenseModalAtomSyntaxFihoTense(atom)
        }
        generated::TenseModalAtomSyntax::ModalTense(_) => {
            GeneratedSyntaxNodeRef::TenseModalAtomSyntaxModalTense(atom)
        }
        generated::TenseModalAtomSyntax::ExpTagAtomRun(_) => {
            GeneratedSyntaxNodeRef::TenseModalAtomSyntaxExpTagAtomRun(atom)
        }
        generated::TenseModalAtomSyntax::StickyTense(_) => {
            GeneratedSyntaxNodeRef::TenseModalAtomSyntaxStickyTense(atom)
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn generated_words_for_relation(
    selbri: &GeneratedSelbriSyntax,
    source: &str,
    options: TreeRenderOptions,
) -> Vec<ReferenceSlotWord> {
    let _ = source;
    let mut collector = GeneratedSyntaxWordCollector::new(options);
    selbri.visit_in_order(&mut collector);
    collector.words
}

#[requires(true)]
#[ensures(true)]
fn generated_words_for_node(
    node: GeneratedSyntaxNodeRef<'_>,
    source: &str,
    options: TreeRenderOptions,
) -> Vec<ReferenceSlotWord> {
    let _ = source;
    let mut collector = GeneratedSyntaxWordCollector::new(options);
    match node {
        GeneratedSyntaxNodeRef::TenseModalSyntax(value) => value.visit_in_order(&mut collector),
        GeneratedSyntaxNodeRef::TenseModalBodySyntaxConnectedTenseModal(value)
        | GeneratedSyntaxNodeRef::TenseModalBodySyntaxTenseModalAtom(value) => {
            value.visit_in_order(&mut collector)
        }
        GeneratedSyntaxNodeRef::ConnectedTenseModalSyntax(value) => {
            value.visit_in_order(&mut collector)
        }
        GeneratedSyntaxNodeRef::ConnectedTenseModalContinuationSyntax(value) => {
            value.visit_in_order(&mut collector)
        }
        GeneratedSyntaxNodeRef::LeadingTermTagTenseModalSyntaxPuBeforeNaheLeadingTermTagTense(
            value,
        )
        | GeneratedSyntaxNodeRef::LeadingTermTagTenseModalSyntaxPuDistanceBeforeTagLeadingTermTagTense(
            value,
        )
        | GeneratedSyntaxNodeRef::LeadingTermTagTenseModalSyntaxZiBeforeZiLeadingTermTagTense(
            value,
        )
        | GeneratedSyntaxNodeRef::LeadingTermTagTenseModalSyntaxVaBeforeVaLeadingTermTagTense(
            value,
        )
        | GeneratedSyntaxNodeRef::LeadingTermTagTenseModalSyntaxMohiBeforeMohiLeadingTermTagTense(
            value,
        )
        | GeneratedSyntaxNodeRef::LeadingTermTagTenseModalSyntaxCahaBeforeTagLeadingTermTagTense(
            value,
        )
        | GeneratedSyntaxNodeRef::LeadingTermTagTenseModalSyntaxIntervalPropertyLeadingTermTagTense(
            value,
        )
        | GeneratedSyntaxNodeRef::LeadingTermTagTenseModalSyntaxTenseModal(value) => {
            value.visit_in_order(&mut collector)
        }
        GeneratedSyntaxNodeRef::TenseModalAtomSyntaxCompositeTense(value)
        | GeneratedSyntaxNodeRef::TenseModalAtomSyntaxFihoTense(value)
        | GeneratedSyntaxNodeRef::TenseModalAtomSyntaxModalTense(value)
        | GeneratedSyntaxNodeRef::TenseModalAtomSyntaxExpTagAtomRun(value)
        | GeneratedSyntaxNodeRef::TenseModalAtomSyntaxStickyTense(value) => {
            value.visit_in_order(&mut collector)
        }
        GeneratedSyntaxNodeRef::FihoTenseSyntax(value) => value.visit_in_order(&mut collector),
        GeneratedSyntaxNodeRef::CompositeTenseSyntaxPrefixedTimeSpaceCahaTense(value)
        | GeneratedSyntaxNodeRef::CompositeTenseSyntaxTimeSpaceCahaKiTense(value)
        | GeneratedSyntaxNodeRef::CompositeTenseSyntaxCuheTense(value) => {
            value.visit_in_order(&mut collector)
        }
        GeneratedSyntaxNodeRef::ModalTenseSyntax(value) => value.visit_in_order(&mut collector),
        GeneratedSyntaxNodeRef::ExpTagAtomRunSyntax(value) => {
            value.visit_in_order(&mut collector)
        }
        GeneratedSyntaxNodeRef::StickyTenseSyntax(value) => value.visit_in_order(&mut collector),
        _ => {}
    }
    collector.words
}

#[derive(Debug)]
#[invariant(true)]
struct GeneratedSyntaxWordCollector {
    options: TreeRenderOptions,
    words: Vec<ReferenceSlotWord>,
}

impl GeneratedSyntaxWordCollector {
    #[requires(true)]
    #[ensures(ret.options == options)]
    fn new(options: TreeRenderOptions) -> Self {
        Self {
            options,
            words: Vec::new(),
        }
    }
}

impl<'tree> TreeVisitor<'tree> for GeneratedSyntaxWordCollector {
    type Node = GeneratedSyntaxNodeRef<'tree>;
    type Atom = GeneratedSyntaxAtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let GeneratedSyntaxAtomRef::Token(token) = atom;
        self.words.push(new!(ReferenceSlotWord::Word(
            first_word_label_for_word_like(token.core_word(), self.options)
        )));
    }
}

#[requires(true)]
#[ensures(!ret.text.is_empty())]
fn first_word_label_for_word_like(
    word_like: &WordLike,
    options: TreeRenderOptions,
) -> ReferenceLabelWord {
    match word_like.as_data() {
        data!(WordLike::PlainWord(word)) => word_label_for_word(word, options),
        data!(WordLike::QuotedWord { zo, .. }) => word_label_for_word(zo, options),
        data!(WordLike::SelmahoQuotedWord { mahoi, .. }) => word_label_for_word(mahoi, options),
        data!(WordLike::DelimitedNonLojbanQuote { zoi, .. }) => word_label_for_word(zoi, options),
        data!(WordLike::QuotedWords { lohu, .. }) => word_label_for_word(lohu, options),
        data!(WordLike::ReplacementQuote { runs, lehai }) => word_label_for_word(
            runs.first().map_or(lehai.as_ref(), |run| &run.marker),
            options,
        ),
        data!(WordLike::DelimitedWordQuote { marker, .. }) => word_label_for_word(marker, options),
        data!(WordLike::LerfuWord { base, .. }) => first_word_label_for_word_like(base, options),
        data!(WordLike::ZeiCompound { left, .. }) => first_word_label_for_word_like(left, options),
    }
}

#[requires(true)]
#[ensures(!ret.text.is_empty())]
fn word_label_for_word(word: &Word, options: TreeRenderOptions) -> ReferenceLabelWord {
    let kind = word.kind();
    let text = if let Some(parts) = word.lujvo_parts() {
        if options.decompose_lujvo {
            parts
                .iter()
                .map(|part| {
                    crate::surface::render_phonemes(part.phonemes(), options.view_phonemes())
                })
                .collect::<Vec<_>>()
                .join(options.glyphs.lujvo_separator())
        } else {
            let mut text = String::new();
            for part in parts {
                text.push_str(&crate::surface::render_phonemes(
                    part.phonemes(),
                    options.view_phonemes(),
                ));
            }
            text
        }
    } else {
        crate::surface::render_phonemes(
            word.phonemes_ref()
                .expect("non-lujvo words expose borrowed phonemes"),
            options.view_phonemes(),
        )
    };
    new!(ReferenceLabelWord {
        kind,
        // A modal place label quotes the words of its tag, and the tree
        // writes those words in its orthography.
        text: word_leaf_in_orthography(kind, text, options.orthography),
    })
}

#[requires(true)]
#[ensures(true)]
fn visible_word_texts(tree: &TreeValue) -> HashSet<String> {
    let mut words = HashSet::new();
    collect_visible_word_texts(tree, &mut words);
    words
}

#[requires(true)]
#[ensures(true)]
fn collect_visible_word_texts(tree: &TreeValue, words: &mut HashSet<String>) {
    match tree {
        TreeValue::Node(node) => {
            for entry in &node.entries {
                collect_visible_word_texts(&entry.value, words);
            }
        }
        TreeValue::Collection(items) => {
            for item in items {
                collect_visible_word_texts(item, words);
            }
        }
        TreeValue::Syntax { value, .. } => collect_visible_word_texts(value, words),
        TreeValue::Word { phonemes, .. } => {
            words.insert(phonemes.clone());
        }
        TreeValue::Verbatim { .. }
        | TreeValue::Error { .. }
        | TreeValue::Text(_)
        | TreeValue::Phonemes(_)
        | TreeValue::Span { .. } => {}
    }
}

#[requires(true)]
#[ensures(true)]
fn word_for_syntax_id(tree: &TreeValue, id: RawSyntaxNodeId) -> Option<ReferenceLabelWord> {
    match tree {
        TreeValue::Syntax { syntax_ids, value } if syntax_ids.contains(&id) => {
            first_word_label(value).or_else(|| word_for_syntax_id(value, id))
        }
        TreeValue::Syntax { value, .. } => word_for_syntax_id(value, id),
        TreeValue::Node(node) => node
            .entries
            .iter()
            .find_map(|entry| word_for_syntax_id(&entry.value, id)),
        TreeValue::Collection(items) => items.iter().find_map(|item| word_for_syntax_id(item, id)),
        TreeValue::Word { .. }
        | TreeValue::Verbatim { .. }
        | TreeValue::Error { .. }
        | TreeValue::Text(_)
        | TreeValue::Phonemes(_)
        | TreeValue::Span { .. } => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn contains_syntax_id(tree: &TreeValue, id: RawSyntaxNodeId) -> bool {
    match tree {
        TreeValue::Syntax { syntax_ids, value } => {
            syntax_ids.contains(&id) || contains_syntax_id(value, id)
        }
        TreeValue::Node(node) => node
            .entries
            .iter()
            .any(|entry| contains_syntax_id(&entry.value, id)),
        TreeValue::Collection(items) => items.iter().any(|item| contains_syntax_id(item, id)),
        TreeValue::Word { .. }
        | TreeValue::Verbatim { .. }
        | TreeValue::Error { .. }
        | TreeValue::Text(_)
        | TreeValue::Phonemes(_)
        | TreeValue::Span { .. } => false,
    }
}

#[requires(true)]
#[ensures(true)]
fn first_word_label(tree: &TreeValue) -> Option<ReferenceLabelWord> {
    match tree {
        TreeValue::Node(node) => node
            .entries
            .iter()
            .find_map(|entry| first_word_label(&entry.value)),
        TreeValue::Collection(items) => items.iter().find_map(first_word_label),
        TreeValue::Syntax { value, .. } => first_word_label(value),
        TreeValue::Word { .. } => tree_word_label(tree),
        TreeValue::Verbatim { .. }
        | TreeValue::Error { .. }
        | TreeValue::Text(_)
        | TreeValue::Phonemes(_)
        | TreeValue::Span { .. } => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn tree_word_label(tree: &TreeValue) -> Option<ReferenceLabelWord> {
    match tree {
        // Every word leaf carries a word-kind constructor and a non-empty text.
        TreeValue::Word {
            constructor,
            phonemes,
            ..
        } => {
            let kind = word_kind_from_constructor(constructor)?;
            Some(new!(ReferenceLabelWord {
                kind,
                text: phonemes.clone(),
            }))
        }
        TreeValue::Syntax { value, .. } => tree_word_label(value),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};
    use jbotci_orthography::render_latin_word_surface_for_orthography;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn disambiguates_prefix_group_with_shared_length() {
        let sources = vec![source(1, "kláma", false, 1), source(2, "kárce", false, 2)];
        let names = source_names(&sources, &HashSet::new(), &verbatim_stem);
        assert_eq!(names[&RawSyntaxNodeId(1)].name.stem, "kl");
        assert_eq!(names[&RawSyntaxNodeId(2)].name.stem, "ká");
        assert_eq!(names[&RawSyntaxNodeId(1)].name.occurrence, None);
        assert_eq!(names[&RawSyntaxNodeId(1)].lookup_word, "klama");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn numbers_duplicate_words_by_preorder() {
        let sources = vec![
            source(10, "kláma", false, 20),
            source(11, "kláma", false, 30),
        ];
        let names = source_names(&sources, &HashSet::new(), &verbatim_stem);
        assert_eq!(names[&RawSyntaxNodeId(10)].name.stem, "k");
        assert_eq!(names[&RawSyntaxNodeId(10)].name.occurrence, occurrence(1));
        assert_eq!(names[&RawSyntaxNodeId(11)].name.occurrence, occurrence(2));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn numbers_full_pro_cmavo_stems() {
        let sources = vec![source(1, "ri", true, 1)];
        let visible_words = HashSet::from(["ri".to_owned()]);
        let names = source_names(&sources, &visible_words, &verbatim_stem);
        assert_eq!(names[&RawSyntaxNodeId(1)].name.stem, "ri");
        assert_eq!(names[&RawSyntaxNodeId(1)].name.occurrence, occurrence(1));
    }

    /// The names of `sources` in a view with this spelling, in preorder.
    #[requires(true)]
    #[ensures(ret.len() == sources.len())]
    fn labels(
        sources: &[ReferenceSource],
        names: &HashMap<RawSyntaxNodeId, ReferenceSourceName>,
        stem_spelling: &ReferenceStemSpelling<'_>,
    ) -> Vec<String> {
        sources
            .iter()
            .map(|source| {
                let name = &names[&source.node].name;
                let mut label = stem_spelling(&name.stem, name.stem_kind);
                if let Some(occurrence) = name.occurrence {
                    label.push_str(&occurrence.to_string());
                }
                label
            })
            .collect()
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn cyrillic_stem(stem: &str, kind: WordKind) -> String {
        render_latin_word_surface_for_orthography(LojbanOrthography::Cyrillic, kind, stem)
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    fn zbalermorna_stem(stem: &str, kind: WordKind) -> String {
        render_latin_word_surface_for_orthography(LojbanOrthography::Zbalermorna, kind, stem)
    }

    /// The labels of `sources` when the first prefixes are given instead of
    /// computed. Only the source words themselves are visible.
    #[requires(sources.len() == prefixes.len())]
    #[ensures(ret.len() == sources.len())]
    fn labels_from_prefixes(
        sources: &[ReferenceSource],
        prefixes: &[&str],
        stem_spelling: &ReferenceStemSpelling<'_>,
    ) -> Vec<String> {
        let visible_words = sources
            .iter()
            .map(|source| source.word.text.clone())
            .collect::<HashSet<_>>();
        let words = || {
            sources
                .iter()
                .zip(prefixes)
                .map(|(source, prefix)| {
                    assert!(source.word.text.starts_with(prefix));
                    AbbreviatedWord::new(&source.word, prefix.len(), stem_spelling)
                })
                .collect::<Vec<_>>()
        };
        let mut forward = words();
        lengthen_equal_stems(&mut forward, stem_spelling);
        let mut backward = words();
        backward.reverse();
        lengthen_equal_stems(&mut backward, stem_spelling);
        backward.reverse();
        assert!(
            forward
                .iter()
                .zip(&backward)
                .all(|(left, right)| left.prefix() == right.prefix()),
            "the order of the words changed a stem"
        );
        let names = number_sources(sources, &visible_words, &forward);
        labels(sources, &names, stem_spelling)
    }

    /// Two stems are equal only if the view spells them in the same way.
    /// Cyrillic has no apostrophe, and Zbalermorna has other vowels for names.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stems_collide_in_the_spelling_of_the_view() {
        let sources = [
            source_of_kind(1, "ba'i", WordKind::Cmavo),
            source_of_kind(2, "barda", WordKind::Gismu),
        ];
        assert_eq!(
            labels_from_prefixes(&sources, &["ba'", "ba"], &cyrillic_stem),
            ["баи1", "бар"]
        );
        assert_eq!(
            labels_from_prefixes(&sources, &["ba'", "ba"], &verbatim_stem),
            ["ba'", "ba"]
        );

        let sources = [
            source_of_kind(1, "rinka", WordKind::Gismu),
            source_of_kind(2, "rin", WordKind::Cmevla),
        ];
        assert_eq!(
            labels_from_prefixes(&sources, &["ri", "ri"], &zbalermorna_stem),
            ["\u{ED94}\u{EDA2}", "\u{ED94}\u{EDB2}"]
        );
        // The same two prefixes are equal in Latin.
        assert_eq!(
            labels_from_prefixes(&sources, &["ri", "ri"], &verbatim_stem),
            ["rink", "rin1"]
        );
    }

    /// A growing stem can meet a third word. The order of the words does not
    /// decide which of them keeps the stem.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_longer_stem_that_collides_again_has_a_fixed_winner() {
        let name = |node, text| source_of_kind(node, text, WordKind::Cmevla);
        let sources = [
            name(1, "abak"),
            name(2, "aban"),
            name(3, "abaks"),
            name(4, "abal"),
        ];
        assert_eq!(
            labels_from_prefixes(&sources, &["aba", "aba", "abak", "abal"], &verbatim_stem),
            ["abak1", "aban1", "abaks1", "abal1"]
        );
        let sources = [
            name(1, "abakan"),
            name(2, "aban"),
            name(3, "abaks"),
            name(4, "abals"),
        ];
        assert_eq!(
            labels_from_prefixes(&sources, &["aba", "aba", "abak", "abal"], &verbatim_stem),
            ["abaka", "aban1", "abak", "abal"]
        );
    }

    /// The width of a group comes from neighbors in sorted order. A direct
    /// comparison of all the pairs gives the same prefixes.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_widths_separate_every_pair_of_words() {
        let texts = [
            "barda", "ba", "bajra", "ba'i", "blanu", "klama", "kláma", "karce", "ká", "zarci",
        ];
        let sources = texts
            .iter()
            .enumerate()
            .map(|(index, text)| source(index, text, false, index))
            .collect::<Vec<_>>();
        for word in shortest_prefixes(&sources, &verbatim_stem) {
            let first = word.word.text.chars().next();
            let width = texts
                .iter()
                .filter(|text| text.chars().next() == first)
                .flat_map(|left| {
                    texts
                        .iter()
                        .filter(move |right| left != *right)
                        .filter(move |right| right.chars().next() == first)
                        .map(move |right| {
                            left.chars()
                                .zip(right.chars())
                                .take_while(|(left, right)| left == right)
                                .count()
                        })
                })
                .max()
                .unwrap_or(0)
                + 1;
            assert_eq!(
                word.prefix(),
                word.word.text.chars().take(width).collect::<String>()
            );
        }
    }

    #[requires(value > 0)]
    #[ensures(ret.is_some())]
    fn occurrence(value: usize) -> Option<NonZeroUsize> {
        NonZeroUsize::new(value)
    }

    #[requires(!word.is_empty())]
    #[ensures(ret.word.text == word && ret.word.kind == kind)]
    fn source_of_kind(node: usize, word: &str, kind: WordKind) -> ReferenceSource {
        ReferenceSource {
            node: RawSyntaxNodeId(node),
            word: new!(ReferenceLabelWord {
                kind,
                text: word.to_owned(),
            }),
            pro_cmavo: false,
            preorder: node,
        }
    }

    #[requires(!word.is_empty())]
    #[ensures(ret.word.text == word)]
    fn source(node: usize, word: &str, pro_cmavo: bool, preorder: usize) -> ReferenceSource {
        ReferenceSource {
            node: RawSyntaxNodeId(node),
            word: new!(ReferenceLabelWord {
                kind: if pro_cmavo {
                    WordKind::Cmavo
                } else {
                    WordKind::Gismu
                },
                text: word.to_owned(),
            }),
            pro_cmavo,
            preorder,
        }
    }
}
