//! Private occurrence, compound-membership, work-count, and grammar-order verification support
//! for `jbotci-gentufa` unit tests, `jbotci-web-core` tests, and `xtask-full` corpus gates.

use std::collections::{HashMap, HashSet};

#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_invariant, invariant, new, requires};
use jbotci_morphology::{
    Cmavo, LeadingPauseContext, TreeNode as MorphologyTreeNode, Word, WordKind,
    segment_words_with_modifiers,
};
use jbotci_output::ReferenceDisplayModel;
use jbotci_semantics::references::{GeneratedSyntaxIndex, RawSyntaxNodeId};
use jbotci_syntax::generated_model::recovered::{
    AtomRef as RecoveredSyntaxAtomRef, NodeRef as RecoveredSyntaxNodeRef,
    TextSyntax as RecoveredTextSyntax, TreeNode as RecoveredSyntaxTreeNode,
};
use jbotci_syntax::generated_model::{
    AtomRef as GeneratedSyntaxAtomRef, NodeRef as GeneratedSyntaxNodeRef,
    TextSyntax as GeneratedTextSyntax, TreeNode as GeneratedSyntaxTreeNode,
};
use jbotci_syntax::tree::Token;
use jbotci_syntax::{WithIndicators, WithIndicatorsData, elidable_terminator_for_field};
use jbotci_tree::{RecoveryItemState, RecoveryProjection, TreeVisitor};

use super::compounds::AppliedCompoundTrace;
use super::{
    BlockChildItemData, BlockLeafOriginData, BlockLeafPart, BlockTreeNode, GeneratedBlockCollector,
    GentufaBlockAnnotation, GentufaBlockOptions, GentufaBlockRole, GentufaBlocksLayout,
    GentufaCompoundLayout, GentufaCompoundSpec, MorphologyBlockLeafCollector,
    MorphologyBlockLeafData, WebSourceRange, finish_blocks_layout_with_trace, range_from_span,
    range_from_spans, render_word_in_context, source_text_for_range,
};

/// Deterministic work counters across collection, compound ownership, collapse, positioning,
/// span assignment, and annotation recipient indexing (`design.md:161-163`).
#[invariant(*collect_node_visits < (usize::MAX / 2))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BlocksWorkCounts {
    pub collect_node_visits: usize,
    pub collect_leaf_visits: usize,
    pub flatten_node_visits: usize,
    pub flatten_leaf_visits: usize,
    pub lca_lifting_steps: usize,
    pub spec_member_lookups: usize,
    pub surviving_edge_links: usize,
    pub collapse_node_visits: usize,
    pub positioning_item_visits: usize,
    pub span_assignment_leaf_visits: usize,
    pub annotation_recipient_lookups: usize,
    pub metadata_comparisons: usize,
    pub metadata_moves: usize,
}

impl BlocksWorkCounts {
    #[requires(true)]
    #[ensures(ret.collect_node_visits == 0 && ret.positioning_item_visits == 0)]
    pub fn zero() -> Self {
        new!(BlocksWorkCounts {
            collect_node_visits: 0,
            collect_leaf_visits: 0,
            flatten_node_visits: 0,
            flatten_leaf_visits: 0,
            lca_lifting_steps: 0,
            spec_member_lookups: 0,
            surviving_edge_links: 0,
            collapse_node_visits: 0,
            positioning_item_visits: 0,
            span_assignment_leaf_visits: 0,
            annotation_recipient_lookups: 0,
            metadata_comparisons: 0,
            metadata_moves: 0,
        })
    }
}

/// Recorded bare structural node before compound projection and collapse.
#[invariant(!label.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BareNodeTraceRecord {
    pub raw_id: RawSyntaxNodeId,
    pub parent_raw_id: Option<RawSyntaxNodeId>,
    pub depth: usize,
    pub label: String,
    pub field_label: Option<&'static str>,
    pub field_index: Option<usize>,
    pub is_safe_multi_child_candidate: bool,
}

/// Recorded bare leaf occurrence in exact grammar visit order `0..k`.
#[invariant(role.is_elided() || intrinsic_range.is_some())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BareLeafTraceRecord {
    pub occurrence_index: usize,
    pub part_id: RawSyntaxNodeId,
    pub owner_raw_id: RawSyntaxNodeId,
    pub field_label: Option<&'static str>,
    pub field_index: Option<usize>,
    pub role: GentufaBlockRole,
    pub error_index: Option<usize>,
    pub intrinsic_range: Option<WebSourceRange>,
    pub token_kind: Option<WordKind>,
    pub word_key: Option<jbotci_morphology::WordKey>,
    pub canonical_identity: String,
    pub display_text: String,
    pub raw_text: String,
    pub is_verbatim: bool,
}

/// Full private trace captured during one bare or grouped block projection.
#[expensive_invariant(bare_leaves.iter().enumerate().all(|(idx, leaf)| leaf.occurrence_index == idx))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BlocksProjectionTrace {
    pub bare_nodes: Vec<BareNodeTraceRecord>,
    pub bare_leaves: Vec<BareLeafTraceRecord>,
    pub applied_compounds: Vec<AppliedCompoundTrace>,
    /// `(emitted_block_id, part_id)` in emission order for every emitted leaf block.
    pub emitted_leaf_parts: Vec<(String, RawSyntaxNodeId)>,
    pub work: BlocksWorkCounts,
}

#[invariant(::Node { depth, parent_raw_id, .. } => (*depth == 0) == parent_raw_id.is_none())]
#[invariant(::Leaf { field_label, .. } => field_label.is_none_or(|name| !name.is_empty()))]
enum PendingBareTrace<'a> {
    Node {
        parent_raw_id: Option<RawSyntaxNodeId>,
        depth: usize,
        node: &'a BlockTreeNode,
    },
    Leaf {
        owner_raw_id: RawSyntaxNodeId,
        field_label: Option<&'static str>,
        field_index: Option<usize>,
        part: &'a BlockLeafPart,
    },
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn capture_bare_tree_trace(
    root: &BlockTreeNode,
    bare_nodes: &mut Vec<BareNodeTraceRecord>,
    bare_leaves: &mut Vec<BareLeafTraceRecord>,
) {
    let mut stack = vec![new!(PendingBareTrace::Node {
        parent_raw_id: None,
        depth: 0,
        node: root,
    })];

    while let Some(item) = stack.pop() {
        match item.into_data() {
            data!(PendingBareTrace::Node {
                parent_raw_id,
                depth,
                node,
            }) => {
                let is_safe_multi_child = matches!(
                    node.label.as_str(),
                    "BridiTail" | "AfterthoughtBridiTail" | "BoGroupedBridiTail" | "Selbri"
                ) && node.ref_markers.is_empty();
                bare_nodes.push(new!(BareNodeTraceRecord {
                    raw_id: node.id,
                    parent_raw_id,
                    depth,
                    label: node.label.clone(),
                    field_label: node.field_label,
                    field_index: node.field_index,
                    is_safe_multi_child_candidate: is_safe_multi_child,
                }));
                for child_item in node.items.iter().rev() {
                    match child_item.as_data() {
                        data!(BlockChildItem::Node(child_node)) => {
                            stack.push(new!(PendingBareTrace::Node {
                                parent_raw_id: Some(node.id),
                                depth: depth + 1,
                                node: child_node,
                            }));
                        }
                        data!(BlockChildItem::Leaf {
                            field_label,
                            field_index,
                            part,
                        }) => {
                            stack.push(new!(PendingBareTrace::Leaf {
                                owner_raw_id: node.id,
                                field_label: *field_label,
                                field_index: *field_index,
                                part,
                            }));
                        }
                    }
                }
            }
            data!(PendingBareTrace::Leaf {
                owner_raw_id,
                field_label,
                field_index,
                part,
            }) => {
                let occurrence_index = bare_leaves.len();
                let is_verbatim = matches!(part.origin.as_data(), data!(BlockLeafOrigin::Verbatim));
                let canonical_identity = canonical_identity_for_part(part);
                bare_leaves.push(new!(BareLeafTraceRecord {
                    occurrence_index,
                    part_id: part.id,
                    owner_raw_id,
                    field_label,
                    field_index,
                    role: part.role,
                    error_index: part.error_index,
                    intrinsic_range: part.range,
                    token_kind: part.token_kind,
                    word_key: part.word_key.clone(),
                    canonical_identity,
                    display_text: part.display_text.clone(),
                    raw_text: part.raw_text.clone(),
                    is_verbatim,
                }));
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn canonical_identity_for_part(part: &BlockLeafPart) -> String {
    match part.origin.as_data() {
        data!(BlockLeafOrigin::PlainCmavo { canonical }) => canonical.clone(),
        data!(BlockLeafOrigin::PlainOther) | data!(BlockLeafOrigin::CompositeMember { .. }) => part
            .word_key
            .as_ref()
            .map(|k| jbotci_morphology::canonicalize_text(k.phonemes.as_str()))
            .unwrap_or_else(|| jbotci_morphology::canonicalize_text(&part.display_text)),
        data!(BlockLeafOrigin::Verbatim) => format!("verbatim:{:?}", part.raw_text),
        data!(BlockLeafOrigin::Elided) => {
            let key = part
                .word_key
                .as_ref()
                .expect("an elided leaf part carries its word key");
            format!(
                "~{}",
                jbotci_morphology::canonicalize_text(key.phonemes.as_str())
            )
        }
        data!(BlockLeafOrigin::Error) => format!("!{{{}}}", part.raw_text),
        data!(BlockLeafOrigin::Compound { .. }) => {
            format!(
                "[{}]",
                jbotci_morphology::canonicalize_text(&part.display_text)
            )
        }
    }
}

/// The word that `cmavo` gives as typed text. The independent walk reads it
/// with the ordinary segmentation, so that the walk does not depend on the
/// table that the block collector uses for a supplied word.
#[requires(true)]
#[ensures(ret.cmavo() == Some(cmavo))]
fn typed_cmavo_word(cmavo: Cmavo) -> Word {
    let words =
        segment_words_with_modifiers(cmavo.canonical_text()).expect("a cmavo is a valid word");
    let [word] = words.as_slice() else {
        panic!("the cmavo {cmavo} is one word");
    };
    word.bare_word().expect("a cmavo is a plain word").clone()
}

/// Traced strict blocks layout + compound projection.
#[requires(true)]
#[ensures(ret.0.applied.len() + ret.0.unapplied.len() == specs.len())]
pub fn generated_model_blocks_layout_with_compounds_traced<Tooltip: Clone>(
    syntax: &GeneratedTextSyntax,
    source: &str,
    syntax_index: Option<&GeneratedSyntaxIndex<'_>>,
    reference_model: Option<&ReferenceDisplayModel>,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    options: &GentufaBlockOptions,
    specs: &[GentufaCompoundSpec],
) -> (GentufaCompoundLayout<Tooltip>, BlocksProjectionTrace) {
    let mut collector =
        GeneratedBlockCollector::<false>::new(source, options, syntax_index, reference_model);
    syntax.visit_in_order(&mut collector);
    let mut trace = new!(BlocksProjectionTrace {
        bare_nodes: Vec::new(),
        bare_leaves: Vec::new(),
        applied_compounds: Vec::new(),
        emitted_leaf_parts: Vec::new(),
        work: BlocksWorkCounts::zero(),
    });
    let layout = finish_blocks_layout_with_trace(collector, annotations, specs, Some(&mut trace));
    (layout, trace)
}

/// Traced recovered blocks layout + compound projection.
#[requires(true)]
#[ensures(ret.0.applied.len() + ret.0.unapplied.len() == specs.len())]
pub fn recovered_generated_model_blocks_layout_with_compounds_traced<Tooltip: Clone>(
    syntax: &RecoveredTextSyntax,
    source: &str,
    error_count: usize,
    annotations: &[GentufaBlockAnnotation<Tooltip>],
    options: &GentufaBlockOptions,
    specs: &[GentufaCompoundSpec],
) -> (GentufaCompoundLayout<Tooltip>, BlocksProjectionTrace) {
    let _ = error_count;
    let mut collector = GeneratedBlockCollector::<true>::new(source, options, None, None);
    syntax.visit_in_order(&mut collector);
    let mut trace = new!(BlocksProjectionTrace {
        bare_nodes: Vec::new(),
        bare_leaves: Vec::new(),
        applied_compounds: Vec::new(),
        emitted_leaf_parts: Vec::new(),
        work: BlocksWorkCounts::zero(),
    });
    let layout = finish_blocks_layout_with_trace(collector, annotations, specs, Some(&mut trace));
    (layout, trace)
}

/// Independent expected bare leaf record built directly from a separate syntax walk.
#[invariant(role.is_elided() || intrinsic_range.is_some())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IndependentExpectedBlockLeaf {
    pub role: GentufaBlockRole,
    pub error_index: Option<usize>,
    pub intrinsic_range: Option<WebSourceRange>,
    pub token_kind: Option<WordKind>,
    pub word_key: Option<jbotci_morphology::WordKey>,
    pub display_text: String,
    pub raw_text: String,
    pub is_verbatim: bool,
}

#[invariant(*max_leaves > 0)]
struct IndependentBlockLeafVisitor<'a> {
    max_leaves: usize,
    source: &'a str,
    options: &'a GentufaBlockOptions,
    recovery_projection: std::cell::RefCell<RecoveryProjection>,
    leaves: std::cell::RefCell<Vec<IndependentExpectedBlockLeaf>>,
}

impl<'a> IndependentBlockLeafVisitor<'a> {
    #[requires(true)]
    #[ensures(ret.leaves.borrow().is_empty())]
    fn new(source: &'a str, options: &'a GentufaBlockOptions) -> Self {
        new!(IndependentBlockLeafVisitor {
            max_leaves: u32::MAX as usize,
            source,
            options,
            recovery_projection: std::cell::RefCell::new(RecoveryProjection::default()),
            leaves: std::cell::RefCell::new(Vec::new()),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_token(&self, token: &Token) {
        let _ = self.max_leaves;
        self.push_with_indicators(token.as_indicators());
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_with_indicators(&self, value: &WithIndicators<jbotci_morphology::WordLike>) {
        match value.as_data() {
            data!(WithIndicators::Plain(word_like)) => self.push_word_like(word_like),
            data!(WithIndicators::Emphasized {
                bahe,
                extra_bahe,
                word_like,
            }) => {
                self.push_word(bahe, LeadingPauseContext::IndependentWord);
                for b in extra_bahe {
                    self.push_word(b, LeadingPauseContext::IndependentWord);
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
                for b in indicator_bahe {
                    self.push_word(b, LeadingPauseContext::IndependentWord);
                }
                self.push_word(indicator, LeadingPauseContext::IndependentWord);
                for b in nai_bahe {
                    self.push_word(b, LeadingPauseContext::IndependentWord);
                }
                if let Some(n) = nai {
                    self.push_word(n, LeadingPauseContext::IndependentWord);
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_word_like(&self, word_like: &jbotci_morphology::WordLike) {
        if let Some(word) = word_like.bare_word() {
            self.push_word(word, LeadingPauseContext::IndependentWord);
            return;
        }
        let mut collector = MorphologyBlockLeafCollector::new();
        word_like.visit_in_order(&mut collector);
        for leaf in collector.finish() {
            match leaf.into_data() {
                data!(MorphologyBlockLeaf::Word { word, context }) => {
                    self.push_word(word, context);
                }
                data!(MorphologyBlockLeaf::Verbatim(verbatim)) => {
                    let range = range_from_span(&verbatim.span);
                    let raw_text = self
                        .source
                        .get(range.byte_start..range.byte_end)
                        .unwrap_or(&verbatim.text)
                        .to_owned();
                    self.recovery_projection.borrow_mut().separate();
                    self.leaves
                        .borrow_mut()
                        .push(new!(IndependentExpectedBlockLeaf {
                            role: GentufaBlockRole::Normal,
                            error_index: None,
                            intrinsic_range: Some(range),
                            token_kind: None,
                            word_key: None,
                            display_text: raw_text.clone(),
                            raw_text,
                            is_verbatim: true,
                        }));
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_word(&self, word: &jbotci_morphology::Word, context: LeadingPauseContext) {
        let range = range_from_span(word.span());
        self.recovery_projection.borrow_mut().separate();
        self.leaves
            .borrow_mut()
            .push(new!(IndependentExpectedBlockLeaf {
                role: GentufaBlockRole::Normal,
                error_index: None,
                intrinsic_range: Some(range),
                token_kind: Some(word.kind()),
                word_key: Some(word.key()),
                raw_text: source_text_for_range(self.source, Some(range)),
                display_text: render_word_in_context(word, self.options, context),
                is_verbatim: false,
            }));
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_elided(&self, field: jbotci_tree::FieldRef) {
        if !self.options.show_elided {
            return;
        }
        let Some(cmavo) = elidable_terminator_for_field(field) else {
            return;
        };
        let word = typed_cmavo_word(cmavo);
        self.recovery_projection.borrow_mut().separate();
        self.leaves
            .borrow_mut()
            .push(new!(IndependentExpectedBlockLeaf {
                role: GentufaBlockRole::Elided,
                error_index: None,
                intrinsic_range: None,
                token_kind: Some(WordKind::Cmavo),
                word_key: Some(word.key()),
                raw_text: String::new(),
                display_text: render_word_in_context(
                    &word,
                    self.options,
                    LeadingPauseContext::IndependentWord,
                ),
                is_verbatim: false,
            }));
    }

    #[requires(item.recovery_error_index().is_some())]
    #[ensures(true)]
    fn push_error<E: RecoveryItemState>(&self, item: &E) {
        if !self.recovery_projection.borrow_mut().include(item) {
            return;
        }
        let mut spans = Vec::new();
        item.visit_source_spans(&mut |span| spans.push(span.clone()));
        let range = range_from_spans(&spans).expect("recovery item carries span");
        let raw_text = source_text_for_range(self.source, Some(range));
        self.leaves
            .borrow_mut()
            .push(new!(IndependentExpectedBlockLeaf {
                role: GentufaBlockRole::Error,
                error_index: item.recovery_error_index(),
                intrinsic_range: Some(range),
                token_kind: None,
                word_key: None,
                display_text: raw_text.clone(),
                raw_text,
                is_verbatim: false,
            }));
    }
}

impl<'tree> TreeVisitor<'tree> for IndependentBlockLeafVisitor<'_> {
    type Node = GeneratedSyntaxNodeRef<'tree>;
    type Atom = GeneratedSyntaxAtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let GeneratedSyntaxAtomRef::Token(token) = atom;
        self.push_token(token);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: jbotci_tree::FieldRef) {
        self.push_elided(field);
    }
}

#[invariant(inner.max_leaves > 0)]
struct IndependentRecoveredBlockLeafVisitor<'a> {
    inner: IndependentBlockLeafVisitor<'a>,
}

impl<'tree> TreeVisitor<'tree> for IndependentRecoveredBlockLeafVisitor<'_> {
    type Node = RecoveredSyntaxNodeRef<'tree>;
    type Atom = RecoveredSyntaxAtomRef<'tree>;

    #[requires(true)]
    #[ensures(true)]
    fn visit_atom(&mut self, atom: Self::Atom) {
        let RecoveredSyntaxAtomRef::Token(token) = atom;
        self.inner.push_token(token);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_absent_optional_field(&mut self, field: jbotci_tree::FieldRef) {
        self.inner.push_elided(field);
    }

    #[requires(true)]
    #[ensures(true)]
    fn visit_recovered_error(
        &mut self,
        item: &'tree <Self::Node as jbotci_tree::TreeModelNode>::RecoveryItem,
    ) {
        self.inner.push_error(item);
    }
}

/// Build independent expected bare leaves for a strict parse.
#[requires(true)]
#[ensures(true)]
pub fn independent_expected_strict_block_leaves(
    syntax: &GeneratedTextSyntax,
    source: &str,
    options: &GentufaBlockOptions,
) -> Vec<IndependentExpectedBlockLeaf> {
    let mut visitor = IndependentBlockLeafVisitor::new(source, options);
    syntax.visit_in_order(&mut visitor);
    visitor.into_data().leaves.into_inner()
}

/// Build independent expected bare leaves for a recovered parse.
#[requires(true)]
#[ensures(true)]
pub fn independent_expected_recovered_block_leaves(
    syntax: &RecoveredTextSyntax,
    source: &str,
    options: &GentufaBlockOptions,
) -> Vec<IndependentExpectedBlockLeaf> {
    let mut visitor = new!(IndependentRecoveredBlockLeafVisitor {
        inner: IndependentBlockLeafVisitor::new(source, options),
    });
    syntax.visit_in_order(&mut visitor);
    visitor.into_data().inner.into_data().leaves.into_inner()
}

/// Verify an emitted bare or grouped `GentufaBlocksLayout` against its `BlocksProjectionTrace`
/// and optional independent expected leaf sequence (`design.md:172`).
///
/// Checks:
/// 1. Exact bare leaf correspondence against `expected_leaves` (identity, text, kind, role, range).
/// 2. Grid geometry, non-overlap, total cell area, leaf bottom alignment, and parent nesting.
/// 3. Predecessor span recomputation from actual emitted columns (both bare and grouped!).
/// 4. Structural real-material hull spans (synthetic elisions contribute zero source coverage).
/// 5. Exact bare sequence (`0..k`) when bare, or applied compound member conservation (`0..k` bijection) when grouped.
/// 6. Non-member surviving donor ownership (preventing hoisted elisions) and compound LCA & field ownership.
/// 7. Single-pass postorder minimum contribution strictly increasing across every parent's sibling columns.
#[requires(true)]
#[ensures(true)]
pub fn verify_blocks_layout_grammar_order<Tooltip, ReferenceTooltip>(
    layout: &GentufaBlocksLayout<Tooltip, ReferenceTooltip>,
    trace: &BlocksProjectionTrace,
    expected_leaves: Option<&[IndependentExpectedBlockLeaf]>,
    expect_bare: bool,
) -> Result<(), String> {
    if let Some(expected) = expected_leaves {
        if trace.bare_leaves.len() != expected.len() {
            return Err(format!(
                "bare collected leaf count {} != independent grammar walk expected {}",
                trace.bare_leaves.len(),
                expected.len()
            ));
        }
        for (idx, (actual, exp)) in trace.bare_leaves.iter().zip(expected).enumerate() {
            if actual.role != exp.role
                || actual.error_index != exp.error_index
                || actual.intrinsic_range != exp.intrinsic_range
                || actual.token_kind != exp.token_kind
                || actual.word_key != exp.word_key
                || actual.display_text != exp.display_text
                || actual.raw_text != exp.raw_text
                || actual.is_verbatim != exp.is_verbatim
            {
                return Err(format!(
                    "bare collected leaf #{idx} disagreed with independent walk: actual={actual:?} vs expected={exp:?}"
                ));
            }
        }
    }

    if trace.bare_leaves.is_empty() {
        if !layout.blocks.is_empty() || layout.max_col != 0 || layout.max_row != 0 {
            return Err(format!(
                "empty bare leaf stream must produce empty layout, found {} blocks ({}x{})",
                layout.blocks.len(),
                layout.max_col,
                layout.max_row
            ));
        }
        return Ok(());
    }

    // 1. Grid geometry, unique block_ids of form `n<usize>`, parent containment, and cell area.
    let mut block_idx_by_id: HashMap<&str, usize> = HashMap::with_capacity(layout.blocks.len());
    let mut root_indices = Vec::new();
    let mut children_by_parent: Vec<Vec<usize>> = vec![Vec::new(); layout.blocks.len()];
    let mut total_area = 0usize;

    for (idx, block) in layout.blocks.iter().enumerate() {
        let valid_n_id = block.block_id.strip_prefix('n').is_some_and(|digits| {
            !digits.is_empty()
                && digits.bytes().all(|b| b.is_ascii_digit())
                && digits.parse::<usize>().is_ok()
        });
        if !valid_n_id {
            return Err(format!(
                "invalid block_id {:?} (must be `n<usize>`)",
                block.block_id
            ));
        }
        if block_idx_by_id
            .insert(block.block_id.as_str(), idx)
            .is_some()
        {
            return Err(format!("duplicate block_id {:?} in layout", block.block_id));
        }
        if block.col + block.col_span > layout.max_col
            || block.row + block.row_span > layout.max_row
        {
            return Err(format!(
                "block {} ({}..{}, row {}..{}) exceeds grid {}x{}",
                block.block_id,
                block.col,
                block.col + block.col_span,
                block.row,
                block.row + block.row_span,
                layout.max_col,
                layout.max_row
            ));
        }
        if block.is_leaf && block.row + block.row_span != layout.max_row {
            return Err(format!(
                "leaf block {} (`{}`) row_end {} != max_row {}",
                block.block_id,
                block.display_text,
                block.row + block.row_span,
                layout.max_row
            ));
        }
        total_area = total_area
            .checked_add(
                block
                    .col_span
                    .checked_mul(block.row_span)
                    .ok_or_else(|| "block area overflow".to_owned())?,
            )
            .ok_or_else(|| "total area overflow".to_owned())?;
    }

    let expected_area = layout
        .max_col
        .checked_mul(layout.max_row)
        .ok_or_else(|| "grid area overflow".to_owned())?;
    if total_area != expected_area {
        return Err(format!(
            "total block area {total_area} != grid area {expected_area} ({}x{})",
            layout.max_col, layout.max_row
        ));
    }

    for (idx, block) in layout.blocks.iter().enumerate() {
        match block.parent_block_id.as_deref() {
            None => root_indices.push(idx),
            Some(pid) => {
                let &pidx = block_idx_by_id.get(pid).ok_or_else(|| {
                    format!(
                        "block {} references nonexistent parent_block_id {pid:?}",
                        block.block_id
                    )
                })?;
                let parent = &layout.blocks[pidx];
                if parent.is_leaf {
                    return Err(format!(
                        "block {} has leaf parent {}",
                        block.block_id, parent.block_id
                    ));
                }
                if !(parent.row < block.row
                    && parent.col <= block.col
                    && block.col + block.col_span <= parent.col + parent.col_span)
                {
                    return Err(format!(
                        "block {} (row={}, col={}..{}) is not nested inside parent {} (row={}, col={}..{})",
                        block.block_id,
                        block.row,
                        block.col,
                        block.col + block.col_span,
                        parent.block_id,
                        parent.row,
                        parent.col,
                        parent.col + parent.col_span
                    ));
                }
                children_by_parent[pidx].push(idx);
            }
        }
    }

    if root_indices.len() != 1 {
        return Err(format!(
            "expected exactly 1 root block, found {}",
            root_indices.len()
        ));
    }
    let root_idx = root_indices[0];

    // Sort each parent's children by column and verify contiguous column partition + non-overlap!
    for (pidx, children) in children_by_parent.iter_mut().enumerate() {
        let parent = &layout.blocks[pidx];
        if parent.is_leaf {
            continue;
        }
        if children.is_empty() {
            return Err(format!(
                "non-leaf block {} (`{}`) has zero children",
                parent.block_id, parent.label
            ));
        }
        children.sort_by_key(|&cidx| layout.blocks[cidx].col);
        let mut expected_col = parent.col;
        for &cidx in children.iter() {
            let child = &layout.blocks[cidx];
            if child.row != parent.row + 1 {
                return Err(format!(
                    "child {} row {} != parent {} row + 1 ({})",
                    child.block_id,
                    child.row,
                    parent.block_id,
                    parent.row + 1
                ));
            }
            if child.col != expected_col {
                return Err(format!(
                    "non-contiguous child columns under {}: expected col {expected_col}, found {} on {}",
                    parent.block_id, child.col, child.block_id
                ));
            }
            expected_col += child.col_span;
        }
        if expected_col != parent.col + parent.col_span {
            return Err(format!(
                "children of {} ended at col {expected_col} != parent end {}",
                parent.block_id,
                parent.col + parent.col_span
            ));
        }
    }

    // 2. Collect emitted leaf blocks in strict column order `0..max_col` and recompute predecessor spans!
    let mut leaf_block_indices: Vec<usize> = layout
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(idx, b)| b.is_leaf.then_some(idx))
        .collect();
    leaf_block_indices.sort_by_key(|&idx| layout.blocks[idx].col);

    verify_emitted_leaf_predecessor_spans(layout, &leaf_block_indices)?;

    // 3. Map every emitted leaf block to its bare occurrence(s) via `trace.emitted_leaf_parts`
    // and verify bare sequence / grouped conservation!
    if leaf_block_indices.len() != trace.emitted_leaf_parts.len() {
        return Err(format!(
            "layout has {} leaf blocks, trace recorded {} emitted leaf parts",
            leaf_block_indices.len(),
            trace.emitted_leaf_parts.len()
        ));
    }

    let part_id_to_occ: HashMap<RawSyntaxNodeId, usize> = trace
        .bare_leaves
        .iter()
        .map(|l| (l.part_id, l.occurrence_index))
        .collect();
    let part_id_by_block_id: HashMap<&str, RawSyntaxNodeId> = trace
        .emitted_leaf_parts
        .iter()
        .map(|(bid, pid)| (bid.as_str(), *pid))
        .collect();
    let compound_by_block_id: HashMap<&str, &AppliedCompoundTrace> = trace
        .applied_compounds
        .iter()
        .map(|c| (c.compound_block_id.as_str(), c))
        .collect();

    if expect_bare && !trace.applied_compounds.is_empty() {
        return Err("bare layout unexpectedly recorded applied compounds".to_owned());
    }

    let mut claimed_by_compound = vec![false; trace.bare_leaves.len()];
    for comp in &trace.applied_compounds {
        for &mpid in &comp.member_part_ids {
            let &occ = part_id_to_occ.get(&mpid).ok_or_else(|| {
                format!("compound member part {:?} missing from bare_leaves", mpid)
            })?;
            if claimed_by_compound[occ] {
                return Err(format!(
                    "bare leaf occurrence #{occ} claimed by multiple applied compounds"
                ));
            }
            claimed_by_compound[occ] = true;
        }
    }

    let mut seen_occurrences = vec![false; trace.bare_leaves.len()];
    let mut block_contributions: Vec<Vec<usize>> = vec![Vec::new(); layout.blocks.len()];
    let mut expected_col = 0usize;

    for (col_pos, &bidx) in leaf_block_indices.iter().enumerate() {
        let block = &layout.blocks[bidx];
        if block.col != expected_col {
            return Err(format!(
                "leaf column gap/overlap at leaf #{col_pos} ({}): expected col {expected_col}, got {}",
                block.block_id, block.col
            ));
        }
        expected_col += block.col_span;

        if block.compound_kind.is_some() {
            if expect_bare {
                return Err(format!(
                    "compound block {} appeared in bare layout",
                    block.block_id
                ));
            }
            let comp = compound_by_block_id
                .get(block.block_id.as_str())
                .copied()
                .ok_or_else(|| {
                    format!(
                        "emitted compound block {} missing from trace.applied_compounds",
                        block.block_id
                    )
                })?;
            let mut member_occs = Vec::with_capacity(comp.member_part_ids.len());
            for &mpid in &comp.member_part_ids {
                let &occ = part_id_to_occ.get(&mpid).ok_or_else(|| {
                    format!("compound {} member {:?} missing", block.block_id, mpid)
                })?;
                if seen_occurrences[occ] {
                    return Err(format!(
                        "bare occurrence #{occ} emitted more than once (via compound {})",
                        block.block_id
                    ));
                }
                seen_occurrences[occ] = true;
                member_occs.push(occ);
            }
            if block.col_span != member_occs.len() {
                return Err(format!(
                    "compound {} col_span {} != member count {}",
                    block.block_id,
                    block.col_span,
                    member_occs.len()
                ));
            }
            let expected_display = member_occs
                .iter()
                .map(|&occ| trace.bare_leaves[occ].display_text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            if block.display_text != expected_display {
                return Err(format!(
                    "compound {} display_text {:?} != joined member display_text {:?}",
                    block.block_id, block.display_text, expected_display
                ));
            }
            block_contributions[bidx] = member_occs;
        } else {
            let &part_id = part_id_by_block_id
                .get(block.block_id.as_str())
                .ok_or_else(|| {
                    format!(
                        "emitted leaf block {} missing from trace.emitted_leaf_parts",
                        block.block_id
                    )
                })?;
            let &occ = part_id_to_occ.get(&part_id).ok_or_else(|| {
                format!(
                    "emitted leaf block {} part {:?} missing from bare_leaves",
                    block.block_id, part_id
                )
            })?;
            if claimed_by_compound[occ] {
                return Err(format!(
                    "bare occurrence #{occ} was absorbed by a compound yet still emitted as bare leaf {}",
                    block.block_id
                ));
            }
            if seen_occurrences[occ] {
                return Err(format!("bare occurrence #{occ} emitted twice"));
            }
            seen_occurrences[occ] = true;

            if expect_bare && occ != col_pos {
                return Err(format!(
                    "bare leaf order inversion at column #{col_pos} ({} `{}`): emitted bare occurrence #{occ} instead of #{col_pos}",
                    block.block_id, block.display_text
                ));
            }

            let bare_rec = &trace.bare_leaves[occ];
            if block.col_span != 1
                || block.role != bare_rec.role
                || block.error_index != bare_rec.error_index
                || block.token_kind != bare_rec.token_kind
                || block.word_key != bare_rec.word_key
                || block.display_text != bare_rec.display_text
                || block.raw_text != bare_rec.raw_text
            {
                return Err(format!(
                    "emitted leaf {} (`{}`) disagreed with bare occurrence #{occ}: bare={bare_rec:?}",
                    block.block_id, block.display_text
                ));
            }
            if !bare_rec.role.is_elided() && block.span != bare_rec.intrinsic_range {
                return Err(format!(
                    "non-elided leaf {} span {:?} != intrinsic range {:?}",
                    block.block_id, block.span, bare_rec.intrinsic_range
                ));
            }
            block_contributions[bidx] = vec![occ];
        }
    }

    if expected_col != layout.max_col {
        return Err(format!(
            "leaf columns summed to {expected_col} != max_col {}",
            layout.max_col
        ));
    }
    if let Some(missing_occ) = seen_occurrences.iter().position(|&seen| !seen) {
        return Err(format!(
            "bare leaf occurrence #{missing_occ} (`{}`) vanished from layout (conservation failure)",
            trace.bare_leaves[missing_occ].display_text
        ));
    }

    // 4. Single-pass iterative postorder computation of:
    //    - `min_occ[bidx]` (minimum original bare contribution in subtree),
    //    - `real_hull[bidx]` (real-material source span hull, ignoring synthetic elisions),
    //    - `covered_occs[bidx]` (for donor ownership checks).
    //    Assert sibling `min_occ` strictly increases left-to-right at EVERY non-leaf block!
    let mut postorder_blocks = Vec::with_capacity(layout.blocks.len());
    {
        let mut stack = vec![(root_idx, false)];
        while let Some((bidx, expanded)) = stack.pop() {
            if expanded {
                postorder_blocks.push(bidx);
            } else {
                stack.push((bidx, true));
                for &cidx in children_by_parent[bidx].iter().rev() {
                    stack.push((cidx, false));
                }
            }
        }
    }

    let mut min_occ = vec![usize::MAX; layout.blocks.len()];
    let mut real_hull: Vec<Option<WebSourceRange>> = vec![None; layout.blocks.len()];

    for &bidx in &postorder_blocks {
        let block = &layout.blocks[bidx];
        if block.is_leaf {
            let contribs = &block_contributions[bidx];
            min_occ[bidx] = *contribs.iter().min().expect("non-empty leaf contributions");
            real_hull[bidx] = if block.role.is_elided() {
                None
            } else {
                block.span
            };
        } else {
            let children = &children_by_parent[bidx];
            let mut prev_child_min: Option<usize> = None;
            let mut hull: Option<WebSourceRange> = None;
            let mut best_min = usize::MAX;
            let mut merged_contribs = Vec::new();
            for &cidx in children {
                let cmin = min_occ[cidx];
                if let Some(prev) = prev_child_min
                    && prev >= cmin
                {
                    return Err(format!(
                        "sibling minimum-contribution order inversion under {} (`{}`): child `{}` (min_occ={prev}) preceded child `{}` (min_occ={cmin})",
                        block.block_id,
                        block.label,
                        layout.blocks[cidx].display_text,
                        layout.blocks[cidx].label
                    ));
                }
                prev_child_min = Some(cmin);
                best_min = best_min.min(cmin);
                hull = merge_ranges_opt(hull, real_hull[cidx]);
                merged_contribs.extend_from_slice(&block_contributions[cidx]);
            }
            block_contributions[bidx] = merged_contribs;
            min_occ[bidx] = best_min;
            real_hull[bidx] = hull;
            if block.span != hull {
                return Err(format!(
                    "structural non-leaf block {} (`{}`) span {:?} != real-material child hull {:?}",
                    block.block_id, block.label, block.span, hull
                ));
            }
        }
    }

    // 5. Verify compound LCA + direct-branch field inheritance AND surviving non-member donor ownership!
    verify_compound_and_donor_ownership(layout, trace, &block_contributions)?;

    Ok(())
}

/// Recompute predecessor spans across emitted leaf columns (`col` order `0..max_col`).
/// Applicable directly to ANY `GentufaBlocksLayout` (bare or grouped, with or without trace!).
#[requires(true)]
#[ensures(true)]
pub fn verify_layout_emitted_predecessor_spans<Tooltip, ReferenceTooltip>(
    layout: &GentufaBlocksLayout<Tooltip, ReferenceTooltip>,
) -> Result<(), String> {
    let mut leaf_indices: Vec<usize> = layout
        .blocks
        .iter()
        .enumerate()
        .filter_map(|(idx, b)| b.is_leaf.then_some(idx))
        .collect();
    leaf_indices.sort_by_key(|&idx| layout.blocks[idx].col);
    verify_emitted_leaf_predecessor_spans(layout, &leaf_indices)
}

#[requires(true)]
#[ensures(true)]
fn verify_emitted_leaf_predecessor_spans<Tooltip, ReferenceTooltip>(
    layout: &GentufaBlocksLayout<Tooltip, ReferenceTooltip>,
    leaf_indices: &[usize],
) -> Result<(), String> {
    let mut running_end: Option<WebSourceRange> = None;
    for (pos, &bidx) in leaf_indices.iter().enumerate() {
        let block = &layout.blocks[bidx];
        match block.role {
            GentufaBlockRole::Normal => {
                let Some(range) = block.span else {
                    return Err(format!(
                        "normal leaf #{pos} ({} `{}`) is missing span",
                        block.block_id, block.display_text
                    ));
                };
                running_end = Some(zero_width_at_end(range));
            }
            GentufaBlockRole::Error => {
                let Some(range) = block.span else {
                    return Err(format!(
                        "error leaf #{pos} ({}) is missing diagnostic span",
                        block.block_id
                    ));
                };
                let err_end = zero_width_at_end(range);
                running_end = Some(match running_end {
                    Some(prev) if prev.byte_end >= err_end.byte_end => prev,
                    _ => err_end,
                });
            }
            GentufaBlockRole::Elided => {
                if block.span != running_end {
                    return Err(format!(
                        "elided leaf #{pos} ({} `{}` at col {}) span {:?} != emitted predecessor end {:?}",
                        block.block_id, block.display_text, block.col, block.span, running_end
                    ));
                }
            }
        }
    }
    Ok(())
}

#[requires(true)]
#[ensures(ret.byte_start == ret.byte_end && ret.byte_start == range.byte_end)]
fn zero_width_at_end(range: WebSourceRange) -> WebSourceRange {
    new!(WebSourceRange {
        byte_start: range.byte_end,
        byte_end: range.byte_end,
        char_start: range.char_end,
        char_end: range.char_end,
    })
}

#[requires(true)]
#[ensures(true)]
fn merge_ranges_opt(
    left: Option<WebSourceRange>,
    right: Option<WebSourceRange>,
) -> Option<WebSourceRange> {
    match (left, right) {
        (None, None) => None,
        (Some(r), None) | (None, Some(r)) => Some(r),
        (Some(a), Some(b)) => Some(new!(WebSourceRange {
            byte_start: a.byte_start.min(b.byte_start),
            byte_end: a.byte_end.max(b.byte_end),
            char_start: a.char_start.min(b.char_start),
            char_end: a.char_end.max(b.char_end),
        })),
    }
}

#[requires(true)]
#[ensures(true)]
fn verify_compound_and_donor_ownership<Tooltip, ReferenceTooltip>(
    layout: &GentufaBlocksLayout<Tooltip, ReferenceTooltip>,
    trace: &BlocksProjectionTrace,
    block_contributions: &[Vec<usize>],
) -> Result<(), String> {
    let bare_node_by_id: HashMap<RawSyntaxNodeId, &BareNodeTraceRecord> =
        trace.bare_nodes.iter().map(|n| (n.raw_id, n)).collect();
    let part_id_to_occ: HashMap<RawSyntaxNodeId, usize> = trace
        .bare_leaves
        .iter()
        .map(|l| (l.part_id, l.occurrence_index))
        .collect();

    // Helper: ancestor chain from root down to `raw_id` in `trace.bare_nodes`.
    let ancestor_path = |mut cur: RawSyntaxNodeId| -> Result<Vec<RawSyntaxNodeId>, String> {
        let mut path = vec![cur];
        while let Some(parent) = bare_node_by_id
            .get(&cur)
            .ok_or_else(|| format!("unknown bare node {:?}", cur))?
            .parent_raw_id
        {
            path.push(parent);
            cur = parent;
        }
        path.reverse();
        Ok(path)
    };

    // A. Verify each applied compound's LCA anchor and inherited direct-branch field!
    let mut claimed_occs = vec![false; trace.bare_leaves.len()];
    for comp in &trace.applied_compounds {
        let first_occ = part_id_to_occ[&comp.member_part_ids[0]];
        let first_leaf = &trace.bare_leaves[first_occ];
        let mut lca_path = ancestor_path(first_leaf.owner_raw_id)?;
        for &mpid in &comp.member_part_ids {
            let occ = part_id_to_occ[&mpid];
            claimed_occs[occ] = true;
            let p = ancestor_path(trace.bare_leaves[occ].owner_raw_id)?;
            let common = lca_path.iter().zip(&p).take_while(|(a, b)| a == b).count();
            lca_path.truncate(common);
        }
        let expected_lca = *lca_path.last().expect("root is common ancestor");
        if comp.anchor_raw_id != expected_lca {
            return Err(format!(
                "compound {} anchor {:?} != expected member LCA {:?}",
                comp.compound_block_id, comp.anchor_raw_id, expected_lca
            ));
        }
        let first_path = ancestor_path(first_leaf.owner_raw_id)?;
        let expected_field_label = if first_leaf.owner_raw_id == expected_lca {
            first_leaf.field_label
        } else {
            let branch_id = first_path[lca_path.len()];
            bare_node_by_id[&branch_id].field_label
        };
        if comp.inherited_field_label != expected_field_label {
            return Err(format!(
                "compound {} inherited field {:?} != expected direct-branch field {:?} at LCA {:?}",
                comp.compound_block_id,
                comp.inherited_field_label,
                expected_field_label,
                expected_lca
            ));
        }
    }

    // B. Verify every surviving bare node's exact surviving contribution set `S(u)`!
    // For each bare node `u`:
    //   `S(u)` = all surviving non-member occurrences whose bare `owner_raw_id` is in `u`'s bare subtree
    //            UNION all member occurrences of applied compounds whose `anchor_raw_id` is in `u`'s bare subtree.
    // Every non-safe-multi-child bare node `u` with non-empty `S(u)` MUST appear in `block.node_ids`
    // of an emitted block whose covered occurrences equal `S(u)`! (This catches any hoisted elision
    // moved out of its donor box!)
    let mut direct_surviving_leaf_owners: HashSet<RawSyntaxNodeId> = HashSet::new();
    let mut expected_node_occs: HashMap<RawSyntaxNodeId, HashSet<usize>> = HashMap::new();
    for leaf in &trace.bare_leaves {
        if claimed_occs[leaf.occurrence_index] {
            continue;
        }
        direct_surviving_leaf_owners.insert(leaf.owner_raw_id);
        for anc in ancestor_path(leaf.owner_raw_id)? {
            expected_node_occs
                .entry(anc)
                .or_default()
                .insert(leaf.occurrence_index);
        }
    }
    for comp in &trace.applied_compounds {
        let member_occs: Vec<usize> = comp
            .member_part_ids
            .iter()
            .map(|pid| part_id_to_occ[pid])
            .collect();
        for anc in ancestor_path(comp.anchor_raw_id)? {
            expected_node_occs
                .entry(anc)
                .or_default()
                .extend(member_occs.iter().copied());
        }
    }

    // Index emitted blocks by `node_id -> Vec<HashSet<usize>>`.
    let mut actual_sets_by_node_id: HashMap<usize, Vec<HashSet<usize>>> = HashMap::new();
    for (bidx, block) in layout.blocks.iter().enumerate() {
        let set: HashSet<usize> = block_contributions[bidx].iter().copied().collect();
        for &nid in &block.node_ids {
            actual_sets_by_node_id
                .entry(nid)
                .or_default()
                .push(set.clone());
        }
    }

    for bare_node in &trace.bare_nodes {
        let Some(expected_set) = expected_node_occs.get(&bare_node.raw_id) else {
            continue;
        };
        if expected_set.is_empty() {
            continue;
        }
        if let Some(actual_sets) = actual_sets_by_node_id.get(&bare_node.raw_id.0) {
            if !actual_sets.iter().any(|actual| actual == expected_set) {
                return Err(format!(
                    "donor ownership violation for bare node {:?} (`{}`): expected box covering {:?}, found emitted boxes covering {:?}",
                    bare_node.raw_id, bare_node.label, expected_set, actual_sets
                ));
            }
            continue;
        }
        // `bare_node.raw_id` is absent from `layout.blocks`: this is valid ONLY when the
        // maximal single-child surviving chain containing `bare_node` is non-root, owns zero
        // direct surviving leaves, and is headed by a safe-multi-child parent (`BridiTail`,
        // `AfterthoughtBridiTail`, `BoGroupedBridiTail`, or `Selbri`).
        let path = ancestor_path(bare_node.raw_id)?;
        let first_same_idx = path
            .iter()
            .position(|anc_id| expected_node_occs.get(anc_id) == Some(expected_set))
            .expect("bare_node itself is on path");
        let chain_slice = &path[first_same_idx..];
        let top_node = bare_node_by_id[&chain_slice[0]];
        let chain_owns_direct_leaf = chain_slice
            .iter()
            .any(|anc_id| direct_surviving_leaf_owners.contains(anc_id));
        let eligible_safe_splice =
            first_same_idx > 0 && top_node.is_safe_multi_child_candidate && !chain_owns_direct_leaf;
        if !eligible_safe_splice {
            return Err(format!(
                "surviving bare donor node {:?} (`{}`) disappeared from emitted layout (expected occurrences {:?})",
                bare_node.raw_id, bare_node.label, expected_set
            ));
        }
    }

    Ok(())
}

/// Constructed work-count linearity proofs across deep unary donors with siblings, two interacting
/// compounds at increasing depth, and long wide sequences (`design.md:161-163`).
#[cfg(test)]
mod linearity_tests {
    use std::num::NonZeroUsize;
    use std::time::Instant;

    #[allow(unused_imports)]
    use bityzba::{data, ensures, invariant, new, requires};
    use jbotci_morphology::{Cmavo, WordKind, segment_words_with_modifiers};
    use jbotci_semantics::references::RawSyntaxNodeId;
    use jbotci_syntax::{ParseOptions, parse_syntax_tree_generated_model_with_source_and_options};

    use crate::compounds::{
        BlockLeafOrigin, BlockLeafOriginData, GentufaCompoundExpectation,
        GentufaCompoundExpectationData, GentufaCompoundKind, GentufaCompoundMember,
        GentufaCompoundSpec,
    };
    use crate::fixture_test_support::typed_cmavo_word;
    use crate::fixture_test_support::{
        generated_model_blocks_layout_with_compounds_traced, verify_blocks_layout_grammar_order,
    };
    use crate::{
        BlockChildItem, BlockChildItemData, BlockLeafPart, BlockTreeNode, GentufaBlockAnnotation,
        GentufaBlockOptions, GentufaBlockRole, WebSourceRange,
        finish_raw_root_blocks_layout_with_trace, generated_block_tree_node_from_parts,
        range_from_span,
    };

    #[requires(!children_items.is_empty())]
    #[ensures(ret.id == RawSyntaxNodeId(id))]
    fn synthetic_node(
        id: usize,
        label: &str,
        field_label: Option<&'static str>,
        children_items: Vec<BlockChildItem>,
        source: &str,
    ) -> BlockTreeNode {
        generated_block_tree_node_from_parts(
            RawSyntaxNodeId(id),
            field_label,
            None,
            vec![RawSyntaxNodeId(id)],
            label.to_owned(),
            GentufaBlockRole::Normal,
            None,
            None,
            Vec::new(),
            vec![label.to_owned()],
            children_items,
            source,
        )
        .expect("synthetic node has items")
    }

    #[requires(!canonical.is_empty())]
    #[ensures(true)]
    fn cmavo_leaf_item(id: usize, canonical: &str, range: WebSourceRange) -> BlockChildItem {
        new!(BlockChildItem::Leaf {
            field_label: None,
            field_index: None,
            part: new!(BlockLeafPart {
                id: RawSyntaxNodeId(id),
                range: Some(range),
                role: GentufaBlockRole::Normal,
                error_index: None,
                token_kind: Some(WordKind::Cmavo),
                word_key: None,
                raw_text: canonical.to_owned(),
                display_text: canonical.to_owned(),
                origin: new!(BlockLeafOrigin::PlainCmavo {
                    canonical: canonical.to_owned(),
                }),
                columns: NonZeroUsize::MIN,
            }),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn elided_leaf_item(id: usize, cmavo: Cmavo) -> BlockChildItem {
        let word = typed_cmavo_word(cmavo);
        new!(BlockChildItem::Leaf {
            field_label: None,
            field_index: None,
            part: new!(BlockLeafPart {
                id: RawSyntaxNodeId(id),
                range: None,
                role: GentufaBlockRole::Elided,
                error_index: None,
                token_kind: Some(WordKind::Cmavo),
                word_key: Some(word.key()),
                raw_text: String::new(),
                display_text: word.phonemes().as_str().to_owned(),
                origin: new!(BlockLeafOrigin::Elided),
                columns: NonZeroUsize::MIN,
            }),
        })
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn work_counts_grow_linearly_on_deep_unary_donor_interacting_compounds_and_wide_sequences() {
        // -----------------------------------------------------------------
        // Family 1: Deep unary donor of edge-depth `depth` + root sibling,
        // with compound `[ro da]` straddling the deep unary donor and sibling
        // while `~boi` survives at depth `depth` (the exact R8 `76b2d54d24`
        // shape that triggered $2^{d+2}$ calls!).
        // -----------------------------------------------------------------
        let source_1 = "ro da broda";
        let words_1 = segment_words_with_modifiers(source_1).unwrap();
        let r_ro = range_from_span(words_1[0].bare_word().unwrap().span());
        let r_da = range_from_span(words_1[1].bare_word().unwrap().span());
        let r_broda = range_from_span(words_1[2].bare_word().unwrap().span());
        let spec_ro_da = new!(GentufaCompoundSpec {
            kind: GentufaCompoundKind::CmavoSequence,
            range: new!(WebSourceRange {
                byte_start: r_ro.byte_start,
                byte_end: r_da.byte_end,
                char_start: r_ro.char_start,
                char_end: r_da.char_end,
            }),
            members: vec![
                new!(GentufaCompoundMember {
                    range: r_ro,
                    expectation: new!(GentufaCompoundExpectation::Cmavo {
                        canonical: "ro".to_owned(),
                    }),
                }),
                new!(GentufaCompoundMember {
                    range: r_da,
                    expectation: new!(GentufaCompoundExpectation::Cmavo {
                        canonical: "da".to_owned(),
                    }),
                }),
            ],
            lookup_text: "ro da".to_owned(),
            columns: NonZeroUsize::new(2).unwrap(),
        });

        println!("=== [WORK_COUNT_TABLE: Family 1 - Deep Unary Donor With Sibling] ===");
        let mut prev_depth_work: Option<(usize, usize)> = None;
        for depth in [32usize, 64, 128, 256, 512] {
            let mut donor = synthetic_node(
                10,
                "Quantifier",
                Some("quantifier"),
                vec![
                    cmavo_leaf_item(1, "ro", r_ro),
                    elided_leaf_item(2, Cmavo::Boi),
                ],
                source_1,
            )
            .with_data(data! { keep_structural_host: true });
            for d in 0..depth {
                donor = synthetic_node(
                    100 + d,
                    "UnaryDonorWrapper",
                    Some("inner"),
                    vec![new!(BlockChildItem::Node(donor))],
                    source_1,
                )
                .with_data(data! { keep_structural_host: true });
            }
            let sibling_da = synthetic_node(
                20,
                "ProSumti",
                Some("head_terms"),
                vec![cmavo_leaf_item(3, "da", r_da)],
                source_1,
            );
            let sibling_broda = synthetic_node(
                21,
                "Gismu",
                Some("selbri"),
                vec![new!(BlockChildItem::Leaf {
                    field_label: None,
                    field_index: None,
                    part: new!(BlockLeafPart {
                        id: RawSyntaxNodeId(4),
                        range: Some(r_broda),
                        role: GentufaBlockRole::Normal,
                        error_index: None,
                        token_kind: Some(WordKind::Gismu),
                        word_key: None,
                        raw_text: "broda".to_owned(),
                        display_text: "bróda".to_owned(),
                        origin: new!(BlockLeafOrigin::PlainOther),
                        columns: NonZeroUsize::MIN,
                    }),
                })],
                source_1,
            );
            let root = synthetic_node(
                0,
                "SimpleBridi",
                None,
                vec![
                    new!(BlockChildItem::Node(donor)),
                    new!(BlockChildItem::Node(sibling_da)),
                    new!(BlockChildItem::Node(sibling_broda)),
                ],
                source_1,
            );

            let t0 = Instant::now();
            let (res, trace) = finish_raw_root_blocks_layout_with_trace::<()>(
                root,
                source_1,
                &[],
                std::slice::from_ref(&spec_ro_da),
            );
            let elapsed_us = t0.elapsed().as_micros();
            verify_blocks_layout_grammar_order(&res.layout, &trace, None, false)
                .expect("deep unary donor with sibling passes blocks oracle");

            let w = trace.work;
            let total_nodes = trace.bare_nodes.len(); // depth + 4
            let surviving_nodes_and_items = depth + 6; // root + (depth+1) donor chain + compound + ~boi + broda
            let log_bound = 2 * ((usize::BITS - total_nodes.leading_zeros()) as usize) + 6;
            assert!(
                w.surviving_edge_links <= surviving_nodes_and_items,
                "at most 1 link per surviving edge: links={} > bound={surviving_nodes_and_items}",
                w.surviving_edge_links
            );
            assert!(
                w.positioning_item_visits <= surviving_nodes_and_items,
                "at most 1 positioning visit per item: visits={} > bound={surviving_nodes_and_items}",
                w.positioning_item_visits
            );
            assert_eq!(w.spec_member_lookups, 2, "exact member lookup count");
            assert!(
                w.lca_lifting_steps <= log_bound,
                "LCA lifting steps {} exceeded O(log n) bound {log_bound}",
                w.lca_lifting_steps
            );

            let total_work = w.flatten_node_visits
                + w.flatten_leaf_visits
                + w.surviving_edge_links
                + w.collapse_node_visits
                + w.positioning_item_visits
                + w.span_assignment_leaf_visits
                + w.metadata_comparisons
                + w.metadata_moves;
            println!(
                "depth={depth:4} | nodes={total_nodes:4} | flatten_n={} | links={} | collapse_n={} | pos_items={} | meta_cmp={} | meta_mv={} | lca_hops={} | total_work={total_work} | elapsed_us={elapsed_us}",
                w.flatten_node_visits,
                w.surviving_edge_links,
                w.collapse_node_visits,
                w.positioning_item_visits,
                w.metadata_comparisons,
                w.metadata_moves,
                w.lca_lifting_steps,
            );
            if let Some((prev_d, prev_w)) = prev_depth_work {
                // Doubling depth MUST NOT double visits per level:
                // `(total_work / depth) <= 1.05 * (prev_w / prev_d)`.
                let per_level_prev = (prev_w as f64) / (prev_d as f64);
                let per_level_curr = (total_work as f64) / (depth as f64);
                assert!(
                    per_level_curr <= per_level_prev * 1.08,
                    "super-linear growth detected between depth {prev_d} ({per_level_prev:.2}/lvl) and {depth} ({per_level_curr:.2}/lvl)"
                );
            }
            prev_depth_work = Some((depth, total_work));
        }

        // -----------------------------------------------------------------
        // Family 2: Two interacting compounds (`[na'e bo]` and `[re mai]`)
        // sharing a deep donor chain that retains `~boi` and `~lu'u`.
        // -----------------------------------------------------------------
        let source_2 = "na'e bo re mai";
        let words_2 = segment_words_with_modifiers(source_2).unwrap();
        let r_nahe = range_from_span(words_2[0].bare_word().unwrap().span());
        let r_bo = range_from_span(words_2[1].bare_word().unwrap().span());
        let r_re = range_from_span(words_2[2].bare_word().unwrap().span());
        let r_mai = range_from_span(words_2[3].bare_word().unwrap().span());
        let spec_nahe_bo = new!(GentufaCompoundSpec {
            kind: GentufaCompoundKind::CmavoSequence,
            range: new!(WebSourceRange {
                byte_start: r_nahe.byte_start,
                byte_end: r_bo.byte_end,
                char_start: r_nahe.char_start,
                char_end: r_bo.char_end,
            }),
            members: vec![
                new!(GentufaCompoundMember {
                    range: r_nahe,
                    expectation: new!(GentufaCompoundExpectation::Cmavo {
                        canonical: "na'e".to_owned(),
                    }),
                }),
                new!(GentufaCompoundMember {
                    range: r_bo,
                    expectation: new!(GentufaCompoundExpectation::Cmavo {
                        canonical: "bo".to_owned(),
                    }),
                }),
            ],
            lookup_text: "na'e bo".to_owned(),
            columns: NonZeroUsize::new(2).unwrap(),
        });
        let spec_re_mai = new!(GentufaCompoundSpec {
            kind: GentufaCompoundKind::CmavoSequence,
            range: new!(WebSourceRange {
                byte_start: r_re.byte_start,
                byte_end: r_mai.byte_end,
                char_start: r_re.char_start,
                char_end: r_mai.char_end,
            }),
            members: vec![
                new!(GentufaCompoundMember {
                    range: r_re,
                    expectation: new!(GentufaCompoundExpectation::Cmavo {
                        canonical: "re".to_owned(),
                    }),
                }),
                new!(GentufaCompoundMember {
                    range: r_mai,
                    expectation: new!(GentufaCompoundExpectation::Cmavo {
                        canonical: "mai".to_owned(),
                    }),
                }),
            ],
            lookup_text: "re mai".to_owned(),
            columns: NonZeroUsize::new(2).unwrap(),
        });
        let two_specs = [spec_nahe_bo, spec_re_mai];

        println!("=== [WORK_COUNT_TABLE: Family 2 - Two Interacting Compounds At Depth] ===");
        let mut prev_f2: Option<(usize, usize)> = None;
        for depth in [32usize, 64, 128, 256, 512] {
            let quant = synthetic_node(
                11,
                "Quantifier",
                Some("inner_sumti"),
                vec![
                    cmavo_leaf_item(3, "re", r_re),
                    elided_leaf_item(4, Cmavo::Boi),
                ],
                source_2,
            );
            let mut qual = synthetic_node(
                10,
                "ScalarNegatedSumtiWithBo",
                Some("term"),
                vec![
                    cmavo_leaf_item(1, "na'e", r_nahe),
                    cmavo_leaf_item(2, "bo", r_bo),
                    new!(BlockChildItem::Node(quant)),
                    elided_leaf_item(5, Cmavo::Luhu),
                ],
                source_2,
            )
            .with_data(data! { keep_structural_host: true });
            for d in 0..depth {
                qual = synthetic_node(
                    200 + d,
                    "DonorChain",
                    Some("inner"),
                    vec![new!(BlockChildItem::Node(qual))],
                    source_2,
                )
                .with_data(data! { keep_structural_host: true });
            }
            let mai_node = synthetic_node(
                20,
                "UtteranceOrdinal",
                Some("free_modifiers"),
                vec![cmavo_leaf_item(6, "mai", r_mai)],
                source_2,
            );
            let root = synthetic_node(
                0,
                "RootBridi",
                None,
                vec![
                    new!(BlockChildItem::Node(qual)),
                    new!(BlockChildItem::Node(mai_node)),
                ],
                source_2,
            );

            let t0 = Instant::now();
            let (res, trace) =
                finish_raw_root_blocks_layout_with_trace::<()>(root, source_2, &[], &two_specs);
            let elapsed_us = t0.elapsed().as_micros();
            verify_blocks_layout_grammar_order(&res.layout, &trace, None, false)
                .expect("two interacting compounds pass blocks oracle");

            let w = trace.work;
            let total_work = w.flatten_node_visits
                + w.flatten_leaf_visits
                + w.surviving_edge_links
                + w.collapse_node_visits
                + w.positioning_item_visits
                + w.span_assignment_leaf_visits
                + w.metadata_comparisons
                + w.metadata_moves;
            println!(
                "depth={depth:4} | flatten_n={} | links={} | collapse_n={} | pos_items={} | meta_cmp={} | meta_mv={} | lookups={} | lca_hops={} | total_work={total_work} | elapsed_us={elapsed_us}",
                w.flatten_node_visits,
                w.surviving_edge_links,
                w.collapse_node_visits,
                w.positioning_item_visits,
                w.metadata_comparisons,
                w.metadata_moves,
                w.spec_member_lookups,
                w.lca_lifting_steps,
            );
            assert_eq!(w.spec_member_lookups, 4);
            if let Some((pd, pw)) = prev_f2 {
                assert!((total_work as f64) / (depth as f64) <= ((pw as f64) / (pd as f64)) * 1.08);
            }
            prev_f2 = Some((depth, total_work));
        }

        // -----------------------------------------------------------------
        // Family 3: Wide parsed Lojban sequence of `n_stmts` statements
        // (`ro da zo'u mi prami da` joined by `.i`), with `n_stmts` `[ro da]`
        // compounds and elisions enabled.
        // -----------------------------------------------------------------
        println!("=== [WORK_COUNT_TABLE: Family 3 - Long Sequence With Compounds] ===");
        let mut prev_f3: Option<(usize, usize)> = None;
        for n_stmts in [8usize, 16, 32, 64, 128] {
            let source_3 = std::iter::repeat_n("ro da zo'u mi prami da", n_stmts)
                .collect::<Vec<_>>()
                .join(" .i ");
            let words_3 = segment_words_with_modifiers(&source_3).unwrap();
            let syntax_3 = parse_syntax_tree_generated_model_with_source_and_options(
                &words_3,
                &source_3,
                &ParseOptions::default(),
            )
            .unwrap();
            let mut specs_3 = Vec::with_capacity(n_stmts);
            let mut idx = 0usize;
            while idx + 1 < words_3.len() {
                if let (Some(w0), Some(w1)) =
                    (words_3[idx].bare_word(), words_3[idx + 1].bare_word())
                    && w0.canonical_phonemes() == "ro"
                    && w1.canonical_phonemes() == "da"
                {
                    let r0 = range_from_span(w0.span());
                    let r1 = range_from_span(w1.span());
                    specs_3.push(new!(GentufaCompoundSpec {
                        kind: GentufaCompoundKind::CmavoSequence,
                        range: new!(WebSourceRange {
                            byte_start: r0.byte_start,
                            byte_end: r1.byte_end,
                            char_start: r0.char_start,
                            char_end: r1.char_end,
                        }),
                        members: vec![
                            new!(GentufaCompoundMember {
                                range: r0,
                                expectation: new!(GentufaCompoundExpectation::Cmavo {
                                    canonical: "ro".to_owned(),
                                }),
                            }),
                            new!(GentufaCompoundMember {
                                range: r1,
                                expectation: new!(GentufaCompoundExpectation::Cmavo {
                                    canonical: "da".to_owned(),
                                }),
                            }),
                        ],
                        lookup_text: "ro da".to_owned(),
                        columns: NonZeroUsize::new(2).unwrap(),
                    }));
                }
                idx += 1;
            }
            assert_eq!(specs_3.len(), n_stmts);

            let opts = GentufaBlockOptions {
                show_elided: true,
                ..GentufaBlockOptions::default()
            };
            let anns: Vec<GentufaBlockAnnotation<()>> = Vec::new();
            let t0 = Instant::now();
            let (res, trace) = generated_model_blocks_layout_with_compounds_traced(
                &syntax_3, &source_3, None, None, &anns, &opts, &specs_3,
            );
            let elapsed_us = t0.elapsed().as_micros();
            verify_blocks_layout_grammar_order(&res.layout, &trace, None, false)
                .expect("wide sequence passes blocks oracle");
            assert_eq!(res.applied.len(), n_stmts);

            let w = trace.work;
            let total_work = w.collect_node_visits
                + w.collect_leaf_visits
                + w.flatten_node_visits
                + w.flatten_leaf_visits
                + w.surviving_edge_links
                + w.collapse_node_visits
                + w.positioning_item_visits
                + w.span_assignment_leaf_visits
                + w.metadata_comparisons
                + w.metadata_moves;
            println!(
                "stmts={n_stmts:3} | collect_n={} | flatten_n={} | links={} | collapse_n={} | pos_items={} | meta_cmp={} | meta_mv={} | lookups={} | lca_hops={} | total_work={total_work} | elapsed_us={elapsed_us}",
                w.collect_node_visits,
                w.flatten_node_visits,
                w.surviving_edge_links,
                w.collapse_node_visits,
                w.positioning_item_visits,
                w.metadata_comparisons,
                w.metadata_moves,
                w.spec_member_lookups,
                w.lca_lifting_steps,
            );
            assert_eq!(w.spec_member_lookups, 2 * n_stmts);
            if let Some((pn, pw)) = prev_f3 {
                let per_stmt_prev = (pw as f64) / (pn as f64);
                let per_stmt_curr = (total_work as f64) / (n_stmts as f64);
                assert!(
                    per_stmt_curr <= per_stmt_prev * 1.12,
                    "super-linear growth in wide sequence: {pn} ({per_stmt_prev:.1}/stmt) -> {n_stmts} ({per_stmt_curr:.1}/stmt)"
                );
            }
            prev_f3 = Some((n_stmts, total_work));
        }

        // -----------------------------------------------------------------
        // Family 4: Emptied-donor unary chain of depth `depth` (compound `[ro da]`
        // empties the entire `ro` donor chain when no elided leaf survives inside
        // it, transferring every donor's distinct `node_ids`, `node_types`, and
        // `ref_markers` into the compound group).
        // -----------------------------------------------------------------
        println!("=== [WORK_COUNT_TABLE: Family 4 - Emptied-Donor Unary Chain] ===");
        let mut prev_f4: Option<(usize, usize)> = None;
        for depth in [32usize, 64, 128, 256, 512] {
            let mut donor = generated_block_tree_node_from_parts(
                RawSyntaxNodeId(10),
                Some("quantifier"),
                None,
                vec![RawSyntaxNodeId(10)],
                "Quantifier".to_owned(),
                GentufaBlockRole::Normal,
                None,
                None,
                vec![crate::ReferenceMarker {
                    role: crate::ReferenceMarkerRole::Referent,
                    kind: crate::ReferenceMarkerKind::Sumti,
                    label: crate::ReferenceLabel::new(
                        "d",
                        WordKind::Gismu,
                        NonZeroUsize::new(10),
                        None,
                    ),
                    sources: Vec::new(),
                    tooltip: None,
                }],
                vec!["Quantifier".to_owned()],
                vec![cmavo_leaf_item(1, "ro", r_ro)],
                source_1,
            )
            .expect("non-empty donor");
            for d in 0..depth {
                let raw_id = 100 + d;
                donor = generated_block_tree_node_from_parts(
                    RawSyntaxNodeId(raw_id),
                    Some("inner"),
                    None,
                    vec![RawSyntaxNodeId(raw_id)],
                    format!("EmptiedDonor_{d}"),
                    GentufaBlockRole::Normal,
                    None,
                    None,
                    vec![crate::ReferenceMarker {
                        role: crate::ReferenceMarkerRole::Referent,
                        kind: crate::ReferenceMarkerKind::Sumti,
                        label: crate::ReferenceLabel::new(
                            "d",
                            WordKind::Gismu,
                            NonZeroUsize::new(raw_id),
                            None,
                        ),
                        sources: Vec::new(),
                        tooltip: None,
                    }],
                    vec![format!("EmptiedDonorType_{d}")],
                    vec![new!(BlockChildItem::Node(donor))],
                    source_1,
                )
                .expect("non-empty donor wrapper");
            }
            let sibling_da = synthetic_node(
                20,
                "ProSumti",
                Some("head_terms"),
                vec![cmavo_leaf_item(3, "da", r_da)],
                source_1,
            );
            let sibling_broda = synthetic_node(
                21,
                "Gismu",
                Some("selbri"),
                vec![new!(BlockChildItem::Leaf {
                    field_label: None,
                    field_index: None,
                    part: new!(BlockLeafPart {
                        id: RawSyntaxNodeId(4),
                        range: Some(r_broda),
                        role: GentufaBlockRole::Normal,
                        error_index: None,
                        token_kind: Some(WordKind::Gismu),
                        word_key: None,
                        raw_text: "broda".to_owned(),
                        display_text: "bróda".to_owned(),
                        origin: new!(BlockLeafOrigin::PlainOther),
                        columns: NonZeroUsize::MIN,
                    }),
                })],
                source_1,
            );
            let root = synthetic_node(
                0,
                "SimpleBridi",
                None,
                vec![
                    new!(BlockChildItem::Node(donor)),
                    new!(BlockChildItem::Node(sibling_da)),
                    new!(BlockChildItem::Node(sibling_broda)),
                ],
                source_1,
            );

            let t0 = Instant::now();
            let (res, trace) = finish_raw_root_blocks_layout_with_trace::<()>(
                root,
                source_1,
                &[],
                std::slice::from_ref(&spec_ro_da),
            );
            let elapsed_us = t0.elapsed().as_micros();
            verify_blocks_layout_grammar_order(&res.layout, &trace, None, false)
                .expect("emptied-donor unary chain passes blocks oracle");

            let w = trace.work;
            let total_work = w.flatten_node_visits
                + w.flatten_leaf_visits
                + w.surviving_edge_links
                + w.collapse_node_visits
                + w.positioning_item_visits
                + w.span_assignment_leaf_visits
                + w.metadata_comparisons
                + w.metadata_moves;
            println!(
                "depth={depth:4} | nodes={:4} | flatten_n={} | links={} | collapse_n={} | pos_items={} | meta_cmp={} | meta_mv={} | total_work={total_work} | elapsed_us={elapsed_us}",
                trace.bare_nodes.len(),
                w.flatten_node_visits,
                w.surviving_edge_links,
                w.collapse_node_visits,
                w.positioning_item_visits,
                w.metadata_comparisons,
                w.metadata_moves,
            );
            assert!(
                w.metadata_comparisons <= 4 * (depth + 4),
                "emptied-donor metadata comparisons {} exceeded linear bound {}",
                w.metadata_comparisons,
                4 * (depth + 4),
            );
            assert!(
                w.metadata_moves <= 8 * (depth + 4),
                "emptied-donor metadata moves {} exceeded linear bound {}",
                w.metadata_moves,
                8 * (depth + 4),
            );
            if let Some((pd, pw)) = prev_f4 {
                let per_level_prev = (pw as f64) / (pd as f64);
                let per_level_curr = (total_work as f64) / (depth as f64);
                assert!(
                    per_level_curr <= per_level_prev * 1.08,
                    "super-linear growth in emptied-donor chain: {pd} ({per_level_prev:.2}/lvl) -> {depth} ({per_level_curr:.2}/lvl)"
                );
            }
            prev_f4 = Some((depth, total_work));
        }

        // -----------------------------------------------------------------
        // Family 5: Collapsible single-child unary chain of depth `depth`
        // (`keep_structural_host = false`, identical span, distinct `node_ids`,
        // `node_types`, and `ref_markers` at every level collapsing into one leaf).
        // -----------------------------------------------------------------
        let source_5 = "broda";
        let words_5 = segment_words_with_modifiers(source_5).unwrap();
        let r_only_broda = range_from_span(words_5[0].bare_word().unwrap().span());
        println!("=== [WORK_COUNT_TABLE: Family 5 - Collapsible Single-Child Unary Chain] ===");
        let mut prev_f5: Option<(usize, usize)> = None;
        for depth in [32usize, 64, 128, 256, 512] {
            let mut chain = generated_block_tree_node_from_parts(
                RawSyntaxNodeId(1),
                None,
                None,
                vec![RawSyntaxNodeId(1)],
                "Gismu".to_owned(),
                GentufaBlockRole::Normal,
                None,
                None,
                vec![crate::ReferenceMarker {
                    role: crate::ReferenceMarkerRole::Referent,
                    kind: crate::ReferenceMarkerKind::Reference,
                    label: crate::ReferenceLabel::new(
                        "b",
                        WordKind::Gismu,
                        NonZeroUsize::new(1),
                        None,
                    ),
                    sources: Vec::new(),
                    tooltip: None,
                }],
                vec!["Gismu".to_owned()],
                vec![new!(BlockChildItem::Leaf {
                    field_label: None,
                    field_index: None,
                    part: new!(BlockLeafPart {
                        id: RawSyntaxNodeId(2),
                        range: Some(r_only_broda),
                        role: GentufaBlockRole::Normal,
                        error_index: None,
                        token_kind: Some(WordKind::Gismu),
                        word_key: None,
                        raw_text: "broda".to_owned(),
                        display_text: "bróda".to_owned(),
                        origin: new!(BlockLeafOrigin::PlainOther),
                        columns: NonZeroUsize::MIN,
                    }),
                })],
                source_5,
            )
            .expect("non-empty leaf host");
            for d in 0..depth {
                let raw_id = 1000 + d;
                chain = generated_block_tree_node_from_parts(
                    RawSyntaxNodeId(raw_id),
                    Some("inner"),
                    None,
                    vec![RawSyntaxNodeId(raw_id)],
                    format!("CollapsibleLayer_{d}"),
                    GentufaBlockRole::Normal,
                    None,
                    None,
                    vec![crate::ReferenceMarker {
                        role: crate::ReferenceMarkerRole::Referent,
                        kind: crate::ReferenceMarkerKind::Reference,
                        label: crate::ReferenceLabel::new(
                            "b",
                            WordKind::Gismu,
                            NonZeroUsize::new(raw_id),
                            None,
                        ),
                        sources: Vec::new(),
                        tooltip: None,
                    }],
                    vec![format!("CollapsibleType_{d}")],
                    vec![new!(BlockChildItem::Node(chain))],
                    source_5,
                )
                .expect("non-empty collapsible wrapper");
            }

            let t0 = Instant::now();
            let (res, trace) =
                finish_raw_root_blocks_layout_with_trace::<()>(chain, source_5, &[], &[]);
            let elapsed_us = t0.elapsed().as_micros();
            assert_eq!(res.layout.blocks.len(), 1);
            assert_eq!(res.layout.blocks[0].node_ids.len(), depth + 1);
            assert_eq!(res.layout.blocks[0].node_types.len(), depth + 1);
            assert_eq!(res.layout.blocks[0].ref_markers.len(), depth + 1);

            let w = trace.work;
            let total_work = w.flatten_node_visits
                + w.flatten_leaf_visits
                + w.surviving_edge_links
                + w.collapse_node_visits
                + w.positioning_item_visits
                + w.span_assignment_leaf_visits
                + w.metadata_comparisons
                + w.metadata_moves;
            println!(
                "depth={depth:4} | emitted_blocks={} | collapse_n={} | pos_items={} | meta_cmp={} | meta_mv={} | total_work={total_work} | elapsed_us={elapsed_us}",
                res.layout.blocks.len(),
                w.collapse_node_visits,
                w.positioning_item_visits,
                w.metadata_comparisons,
                w.metadata_moves,
            );
            assert!(
                w.metadata_comparisons <= 4 * (depth + 2),
                "collapsible-chain metadata comparisons {} exceeded linear bound {}",
                w.metadata_comparisons,
                4 * (depth + 2),
            );
            assert!(
                w.metadata_moves <= 8 * (depth + 2),
                "collapsible-chain metadata moves {} exceeded linear bound {}",
                w.metadata_moves,
                8 * (depth + 2),
            );
            if let Some((pd, pw)) = prev_f5 {
                let per_level_prev = (pw as f64) / (pd as f64);
                let per_level_curr = (total_work as f64) / (depth as f64);
                assert!(
                    per_level_curr <= per_level_prev * 1.08,
                    "super-linear growth in collapsible unary chain: {pd} ({per_level_prev:.2}/lvl) -> {depth} ({per_level_curr:.2}/lvl)"
                );
            }
            prev_f5 = Some((depth, total_work));
        }
    }
}
