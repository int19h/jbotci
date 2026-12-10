//! Typed compound projection over the collected block tree, before collapse and positioning.

use std::collections::{BTreeMap, HashMap};

use super::*;

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub enum GentufaCompoundKind {
    CmavoSequence,
    Zei,
}

#[invariant(::Cmavo { canonical } => !canonical.is_empty())]
#[invariant(::ZeiMember => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GentufaCompoundExpectation {
    Cmavo { canonical: String },
    ZeiMember,
}

#[invariant(range.byte_start < range.byte_end && range.char_start < range.char_end)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GentufaCompoundMember {
    pub range: WebSourceRange,
    pub expectation: GentufaCompoundExpectation,
}

#[invariant(members.len() >= 2 && columns.get() >= 2 && !lookup_text.is_empty())]
#[invariant(range.byte_start == members[0].range.byte_start && range.byte_end == members[members.len() - 1].range.byte_end)]
#[invariant(range.char_start == members[0].range.char_start && range.char_end == members[members.len() - 1].range.char_end)]
#[expensive_invariant(members.windows(2).all(|pair| pair[0].range.byte_end <= pair[1].range.byte_start))]
#[expensive_invariant(members.iter().all(|member| matches!((kind, member.expectation.as_data()),
    (GentufaCompoundKind::CmavoSequence, data!(GentufaCompoundExpectation::Cmavo { .. })) |
    (GentufaCompoundKind::Zei, data!(GentufaCompoundExpectation::ZeiMember)))))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GentufaCompoundSpec {
    pub kind: GentufaCompoundKind,
    pub range: WebSourceRange,
    pub members: Vec<GentufaCompoundMember>,
    pub lookup_text: String,
    pub columns: NonZeroUsize,
}

#[invariant(!block_id.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedGentufaCompound {
    pub block_id: String,
    pub spec: GentufaCompoundSpec,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum GentufaCompoundNonApplicationReason {
    MissingOrAmbiguousMember,
    RecoveryOrVerbatim,
    OriginMismatch,
    NonConsecutiveMembers,
    IncompleteZei,
    WidthMismatch,
    OverlappingMembers,
    SourceRangeMismatch,
}

#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GentufaCompoundNonApplication {
    pub spec_index: usize,
    pub reason: GentufaCompoundNonApplicationReason,
}

#[expensive_invariant(applied.iter().all(|item| layout.blocks.iter().filter(|block| block.block_id == item.block_id && block.compound_kind == Some(item.spec.kind) && block.col_span == item.spec.columns.get()).count() == 1))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GentufaCompoundLayout<Tooltip = ()> {
    pub layout: GentufaBlocksLayout<Tooltip>,
    pub applied: Vec<AppliedGentufaCompound>,
    pub unapplied: Vec<GentufaCompoundNonApplication>,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum CompositeKind {
    Zei,
    Bu,
    Quote,
}

#[invariant(::PlainCmavo { canonical } => !canonical.is_empty())]
#[invariant(::PlainOther => true)]
#[invariant(::CompositeMember { .. } => true)]
#[invariant(::Verbatim => true)]
#[invariant(::Elided => true)]
#[invariant(::Error => true)]
#[invariant(::Compound { .. } => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum BlockLeafOrigin {
    PlainCmavo {
        canonical: String,
    },
    PlainOther,
    CompositeMember {
        group: RawSyntaxNodeId,
        kind: CompositeKind,
    },
    Verbatim,
    Elided,
    Error,
    Compound {
        kind: GentufaCompoundKind,
    },
}

#[requires(true)]
#[ensures(true)]
pub(super) fn part_compound_kind(part: &BlockLeafPart) -> Option<GentufaCompoundKind> {
    match part.origin.as_data() {
        data!(BlockLeafOrigin::Compound { kind }) => Some(*kind),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn node_compound_kind(node: &BlockTreeNode) -> Option<GentufaCompoundKind> {
    if let [item] = node.items.as_slice()
        && let data!(BlockChildItem::Leaf { part, .. }) = item.as_data()
    {
        part_compound_kind(part)
    } else {
        None
    }
}

/// Private trace metadata for one applied compound group, exposed only through `fixture_test_support`.
#[cfg(any(test, feature = "fixture-test-support"))]
#[invariant(!compound_block_id.is_empty() && member_part_ids.len() >= 2)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppliedCompoundTrace {
    pub compound_block_id: String,
    pub compound_part_id: RawSyntaxNodeId,
    pub spec_index: usize,
    pub anchor_raw_id: RawSyntaxNodeId,
    pub inherited_field_label: Option<&'static str>,
    pub inherited_field_index: Option<usize>,
    pub member_part_ids: Vec<RawSyntaxNodeId>,
}

#[invariant(*index < (u32::MAX as usize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FlatNodeId {
    index: usize,
}

impl FlatNodeId {
    #[requires(index < (u32::MAX as usize))]
    #[ensures(ret.index == index)]
    fn new(index: usize) -> Self {
        new!(FlatNodeId { index })
    }
}

#[invariant(::Node(child) => child.index > 0)]
#[invariant(::Compound(group_idx) => *group_idx < (u32::MAX as usize))]
#[invariant(::Leaf(stream_idx) => *stream_idx < (u32::MAX as usize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum FlatRebuiltItem {
    Node(FlatNodeId),
    Compound(usize),
    Leaf(usize),
}

#[invariant(!node_ids.is_empty() && !label.is_empty())]
struct FlatNodeRecord {
    parent: Option<FlatNodeId>,
    depth: usize,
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
    computed_gloss: Option<String>,
    keep_structural_host: bool,
    direct_children: Vec<FlatNodeId>,
    rebuilt_items: Vec<FlatRebuiltItem>,
}

#[invariant(field_label.is_none_or(|name| !name.is_empty()))]
struct FlatLeafOccurrence {
    owner: FlatNodeId,
    field_label: Option<&'static str>,
    field_index: Option<usize>,
    part: BlockLeafPart,
}

/// Binary lifting table over `FlatNodeRecord`s for $O(\log(n + 1))$ LCA and direct-branch queries.
#[invariant(*node_count > 0 && *log_stride > 0 && up.len() == *node_count * *log_stride)]
struct BinaryLiftingTable {
    node_count: usize,
    log_stride: usize,
    up: Vec<FlatNodeId>,
}

impl BinaryLiftingTable {
    #[requires(!nodes.is_empty())]
    #[ensures(ret.node_count == nodes.len())]
    fn build(nodes: &[FlatNodeRecord]) -> Self {
        let node_count = nodes.len();
        let log_stride = ((usize::BITS - node_count.leading_zeros()).max(1)) as usize;
        let root_id = FlatNodeId::new(0);
        let mut up = vec![root_id; node_count * log_stride];
        for (idx, rec) in nodes.iter().enumerate() {
            up[idx * log_stride] = rec.parent.unwrap_or(root_id);
        }
        for k in 1..log_stride {
            for idx in 0..node_count {
                let mid = up[idx * log_stride + (k - 1)];
                up[idx * log_stride + k] = up[mid.index * log_stride + (k - 1)];
            }
        }
        new!(BinaryLiftingTable {
            node_count,
            log_stride,
            up,
        })
    }

    #[requires(node.index < self.node_count)]
    #[ensures(ret.0.index < self.node_count)]
    fn lift(&self, mut node: FlatNodeId, mut steps: usize) -> (FlatNodeId, usize) {
        let mut hops = 0usize;
        let mut bit = 0usize;
        while steps > 0 && bit < self.log_stride {
            if (steps & 1) != 0 {
                node = self.up[node.index * self.log_stride + bit];
                hops += 1;
            }
            steps >>= 1;
            bit += 1;
        }
        (node, hops)
    }

    #[requires(u.index < self.node_count && v.index < self.node_count)]
    #[requires(nodes.len() == self.node_count)]
    #[ensures(ret.0.index < self.node_count)]
    fn lca(
        &self,
        nodes: &[FlatNodeRecord],
        mut u: FlatNodeId,
        mut v: FlatNodeId,
    ) -> (FlatNodeId, usize) {
        let mut hops = 0usize;
        let du = nodes[u.index].depth;
        let dv = nodes[v.index].depth;
        if du > dv {
            let (lifted, h) = self.lift(u, du - dv);
            u = lifted;
            hops += h;
        } else if dv > du {
            let (lifted, h) = self.lift(v, dv - du);
            v = lifted;
            hops += h;
        }
        if u == v {
            return (u, hops);
        }
        for k in (0..self.log_stride).rev() {
            let up_u = self.up[u.index * self.log_stride + k];
            let up_v = self.up[v.index * self.log_stride + k];
            hops += 1;
            if up_u != up_v {
                u = up_u;
                v = up_v;
            }
        }
        (self.up[u.index * self.log_stride], hops + 1)
    }

    #[requires(ancestor.index < self.node_count && descendant.index < self.node_count)]
    #[requires(nodes.len() == self.node_count && nodes[ancestor.index].depth < nodes[descendant.index].depth)]
    #[ensures(ret.0.index < self.node_count && nodes[ret.0.index].parent == Some(ancestor))]
    fn direct_branch_below(
        &self,
        nodes: &[FlatNodeRecord],
        ancestor: FlatNodeId,
        descendant: FlatNodeId,
    ) -> (FlatNodeId, usize) {
        let diff = nodes[descendant.index].depth - nodes[ancestor.index].depth - 1;
        self.lift(descendant, diff)
    }
}

#[invariant(true)]
struct PreparedCompound<'a> {
    spec: &'a GentufaCompoundSpec,
    #[cfg(any(test, feature = "fixture-test-support"))]
    spec_index: usize,
    anchor: FlatNodeId,
    anchor_depth: usize,
    inherited_field_label: Option<&'static str>,
    inherited_field_index: Option<usize>,
    id: RawSyntaxNodeId,
    member_stream_indices: Vec<usize>,
    node_ids: MetadataBag<RawSyntaxNodeId>,
    node_types: MetadataBag<String>,
    ref_markers: MetadataBag<ReferenceMarker>,
}

/// Summary of which compound groups consumed leaves inside a node's subtree.
/// For any emptied node `u`, every touching group's insertion anchor is a strict ancestor of `u`
/// along the unique root-to-`u` path, so `anchor_depth` uniquely identifies the shallowest anchor.
#[invariant(::Single { group_idx } => *group_idx < (u32::MAX as usize))]
#[invariant(::Multiple { shallowest_anchor, .. } => shallowest_anchor.index < (u32::MAX as usize))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum DonorTouch {
    Single {
        group_idx: usize,
    },
    Multiple {
        min_anchor_depth: usize,
        shallowest_anchor: FlatNodeId,
    },
}

#[requires(true)]
#[ensures(true)]
fn merge_donor_touch(
    left: Option<DonorTouch>,
    right: Option<DonorTouch>,
    groups: &[PreparedCompound<'_>],
) -> Option<DonorTouch> {
    match (left, right) {
        (None, other) => other,
        (some, None) => some,
        (Some(l), Some(r)) => Some(match (l.as_data(), r.as_data()) {
            (
                data!(DonorTouch::Single { group_idx: a }),
                data!(DonorTouch::Single { group_idx: b }),
            ) => {
                if *a == *b {
                    l
                } else {
                    let ga = &groups[*a];
                    let gb = &groups[*b];
                    if ga.anchor_depth <= gb.anchor_depth {
                        new!(DonorTouch::Multiple {
                            min_anchor_depth: ga.anchor_depth,
                            shallowest_anchor: ga.anchor,
                        })
                    } else {
                        new!(DonorTouch::Multiple {
                            min_anchor_depth: gb.anchor_depth,
                            shallowest_anchor: gb.anchor,
                        })
                    }
                }
            }
            (
                data!(DonorTouch::Single { group_idx: g }),
                data!(DonorTouch::Multiple {
                    min_anchor_depth,
                    shallowest_anchor,
                }),
            )
            | (
                data!(DonorTouch::Multiple {
                    min_anchor_depth,
                    shallowest_anchor,
                }),
                data!(DonorTouch::Single { group_idx: g }),
            ) => {
                let gg = &groups[*g];
                if gg.anchor_depth < *min_anchor_depth {
                    new!(DonorTouch::Multiple {
                        min_anchor_depth: gg.anchor_depth,
                        shallowest_anchor: gg.anchor,
                    })
                } else {
                    new!(DonorTouch::Multiple {
                        min_anchor_depth: *min_anchor_depth,
                        shallowest_anchor: *shallowest_anchor,
                    })
                }
            }
            (
                data!(DonorTouch::Multiple {
                    min_anchor_depth: da,
                    shallowest_anchor: aa,
                }),
                data!(DonorTouch::Multiple {
                    min_anchor_depth: db,
                    shallowest_anchor: ab,
                }),
            ) => {
                if *da <= *db {
                    new!(DonorTouch::Multiple {
                        min_anchor_depth: *da,
                        shallowest_anchor: *aa,
                    })
                } else {
                    new!(DonorTouch::Multiple {
                        min_anchor_depth: *db,
                        shallowest_anchor: *ab,
                    })
                }
            }
        }),
    }
}

#[invariant(::Node { depth, parent, .. } => (*depth == 0) == parent.is_none())]
#[invariant(::Leaf { field_label, .. } => field_label.is_none_or(|name| !name.is_empty()))]
enum PendingFlatten {
    Node {
        parent: Option<FlatNodeId>,
        depth: usize,
        node: BlockTreeNode,
    },
    Leaf {
        owner: FlatNodeId,
        field_label: Option<&'static str>,
        field_index: Option<usize>,
        part: BlockLeafPart,
    },
}

#[requires(true)]
#[ensures(!nodes.is_empty())]
fn flatten_collected_tree(
    root: BlockTreeNode,
    nodes: &mut Vec<FlatNodeRecord>,
    stream: &mut Vec<FlatLeafOccurrence>,
    work_node_visits: &mut usize,
    work_leaf_visits: &mut usize,
) {
    // Iterative preorder flatten using an explicit heap stack so deep trees (2,048+ layers)
    // never consume browser or native call stack frames.
    let mut stack = vec![new!(PendingFlatten::Node {
        parent: None,
        depth: 0,
        node: root,
    })];

    while let Some(item) = stack.pop() {
        match item.into_data() {
            data!(PendingFlatten::Node {
                parent,
                depth,
                node,
            }) => {
                *work_node_visits += 1;
                let flat_id = FlatNodeId::new(nodes.len());
                if let Some(p) = parent {
                    let mut p_data =
                        std::mem::replace(&mut nodes[p.index], placeholder_flat_node()).into_data();
                    p_data.direct_children.push(flat_id);
                    nodes[p.index] = FlatNodeRecord::from_data(p_data);
                }
                let node_data = node.into_data();
                let items = node_data.items;
                nodes.push(new!(FlatNodeRecord {
                    parent,
                    depth,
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
                    computed_gloss: node_data.computed_gloss,
                    keep_structural_host: node_data.keep_structural_host,
                    direct_children: Vec::new(),
                    rebuilt_items: Vec::new(),
                }));
                for child_item in items.into_iter().rev() {
                    match child_item.into_data() {
                        data!(BlockChildItem::Node(child_node)) => {
                            stack.push(new!(PendingFlatten::Node {
                                parent: Some(flat_id),
                                depth: depth + 1,
                                node: child_node,
                            }));
                        }
                        data!(BlockChildItem::Leaf {
                            field_label,
                            field_index,
                            part,
                        }) => {
                            stack.push(new!(PendingFlatten::Leaf {
                                owner: flat_id,
                                field_label,
                                field_index,
                                part,
                            }));
                        }
                    }
                }
            }
            data!(PendingFlatten::Leaf {
                owner,
                field_label,
                field_index,
                part,
            }) => {
                *work_leaf_visits += 1;
                stream.push(new!(FlatLeafOccurrence {
                    owner,
                    field_label,
                    field_index,
                    part,
                }));
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn placeholder_flat_node() -> FlatNodeRecord {
    new!(FlatNodeRecord {
        parent: None,
        depth: 0,
        id: RawSyntaxNodeId(0),
        field_label: None,
        field_index: None,
        node_ids: MetadataBag::single(RawSyntaxNodeId(0)),
        label: "_".to_owned(),
        role: GentufaBlockRole::Normal,
        error_index: None,
        token_kind: None,
        ref_markers: MetadataBag::empty(),
        node_types: MetadataBag::empty(),
        computed_gloss: None,
        keep_structural_host: false,
        direct_children: Vec::new(),
        rebuilt_items: Vec::new(),
    })
}

#[requires(true)]
#[ensures(ret.1.len() + ret.2.len() == specs.len())]
pub(super) fn rewrite_compounds(
    root: BlockTreeNode,
    source: &str,
    specs: &[GentufaCompoundSpec],
    #[cfg(any(test, feature = "fixture-test-support"))] mut trace_out: Option<
        &mut Vec<AppliedCompoundTrace>,
    >,
    #[cfg(any(test, feature = "fixture-test-support"))] mut work_out: Option<
        &mut BlocksWorkCountsData,
    >,
) -> (
    BlockTreeNode,
    Vec<AppliedGentufaCompound>,
    Vec<GentufaCompoundNonApplication>,
) {
    let mut nodes = Vec::new();
    let mut stream = Vec::new();
    let mut flatten_node_visits = 0usize;
    let mut flatten_leaf_visits = 0usize;
    flatten_collected_tree(
        root,
        &mut nodes,
        &mut stream,
        &mut flatten_node_visits,
        &mut flatten_leaf_visits,
    );

    // Index non-elided stream occurrences in exact grammar visit order (no source sort).
    let mut normal_stream_indices = Vec::with_capacity(stream.len());
    let mut by_range: BTreeMap<(usize, usize), Vec<usize>> = BTreeMap::new();
    let mut zei_group_lengths = HashMap::<RawSyntaxNodeId, usize>::new();
    for (stream_idx, leaf) in stream.iter().enumerate() {
        if leaf.part.role.is_elided() {
            continue;
        }
        let Some(range) = leaf.part.range else {
            continue;
        };
        let normal_idx = normal_stream_indices.len();
        normal_stream_indices.push(stream_idx);
        by_range
            .entry((range.byte_start, range.byte_end))
            .or_default()
            .push(normal_idx);
        if let data!(BlockLeafOrigin::CompositeMember {
            group,
            kind: CompositeKind::Zei,
        }) = leaf.part.origin.as_data()
        {
            *zei_group_lengths.entry(*group).or_default() += 1;
        }
    }

    let lifting = BinaryLiftingTable::build(&nodes);
    let mut lca_lifting_steps = 0usize;
    let mut spec_member_lookups = 0usize;

    let mut claimed_part_ids = HashMap::<RawSyntaxNodeId, usize>::new();
    let mut groups: Vec<PreparedCompound<'_>> = Vec::new();
    let mut applied = Vec::new();
    let mut unapplied = Vec::new();

    for (spec_index, spec) in specs.iter().enumerate() {
        match prepare_compound(
            spec,
            source,
            &stream,
            &normal_stream_indices,
            &by_range,
            &zei_group_lengths,
            &claimed_part_ids,
            &mut spec_member_lookups,
        ) {
            Ok(normal_indices) => {
                let member_stream_indices: Vec<usize> = normal_indices
                    .into_iter()
                    .map(|ni| normal_stream_indices[ni])
                    .collect();
                let first_leaf = &stream[member_stream_indices[0]];
                let mut anchor = first_leaf.owner;
                for &si in &member_stream_indices[1..] {
                    let (next_anchor, h1) = lifting.lca(&nodes, anchor, stream[si].owner);
                    anchor = next_anchor;
                    lca_lifting_steps += h1;
                }
                let (inherited_field_label, inherited_field_index) = if first_leaf.owner == anchor {
                    (first_leaf.field_label, first_leaf.field_index)
                } else {
                    let (branch, h2) =
                        lifting.direct_branch_below(&nodes, anchor, first_leaf.owner);
                    lca_lifting_steps += h2;
                    (
                        nodes[branch.index].field_label,
                        nodes[branch.index].field_index,
                    )
                };
                let group_idx = groups.len();
                for &si in &member_stream_indices {
                    claimed_part_ids.insert(stream[si].part.id, group_idx);
                }
                let compound_id = first_leaf.part.id;
                let anchor_depth = nodes[anchor.index].depth;
                groups.push(PreparedCompound {
                    spec,
                    #[cfg(any(test, feature = "fixture-test-support"))]
                    spec_index,
                    anchor,
                    anchor_depth,
                    inherited_field_label,
                    inherited_field_index,
                    id: compound_id,
                    member_stream_indices,
                    node_ids: MetadataBag::single(compound_id),
                    node_types: MetadataBag::empty(),
                    ref_markers: MetadataBag::empty(),
                });
                applied.push(new!(AppliedGentufaCompound {
                    block_id: block_id_for(compound_id),
                    spec: spec.clone(),
                }));
            }
            Err(reason) => unapplied.push(GentufaCompoundNonApplication { spec_index, reason }),
        }
    }

    drop(by_range);

    // Step 3: Determine donor survival & emptied-donor metadata transfer in one bottom-up pass.
    // `stream_claim[si]` is `Some((group_idx, is_first_member))` for claimed members.
    let mut stream_claim: Vec<Option<(usize, bool)>> = vec![None; stream.len()];
    for (group_idx, group) in groups.iter().enumerate() {
        for (pos, &si) in group.member_stream_indices.iter().enumerate() {
            stream_claim[si] = Some((group_idx, pos == 0));
        }
    }

    let mut survives = vec![false; nodes.len()];
    let mut touches: Vec<Option<DonorTouch>> = vec![None; nodes.len()];
    for (si, leaf) in stream.iter().enumerate() {
        match stream_claim[si] {
            None => {
                survives[leaf.owner.index] = true;
            }
            Some((group_idx, _)) => {
                touches[leaf.owner.index] = merge_donor_touch(
                    touches[leaf.owner.index],
                    Some(new!(DonorTouch::Single { group_idx })),
                    &groups,
                );
            }
        }
    }
    for group in &groups {
        survives[group.anchor.index] = true;
    }
    for (idx, rec) in nodes.iter().enumerate() {
        if rec.keep_structural_host {
            survives[idx] = true;
        }
    }

    // Bottom-up propagation in reverse preorder (`nodes.len() - 1` down to `0`).
    // To preserve left-to-right donor metadata order when children empty into a group or shared host,
    // first propagate `survives` & `touches` from children to parents, then process emptied children in forward order.
    for idx in (0..nodes.len()).rev() {
        let mut s = survives[idx];
        let mut t = touches[idx];
        for &child_id in &nodes[idx].direct_children {
            s |= survives[child_id.index];
            t = merge_donor_touch(t, touches[child_id.index], &groups);
        }
        survives[idx] = s;
        touches[idx] = t;
    }

    // Left-to-right postorder donor metadata transfer for emptied nodes (`!survives[idx]`).
    let mut postorder = Vec::with_capacity(nodes.len());
    {
        let mut stack = vec![(FlatNodeId::new(0), false)];
        while let Some((nid, expanded)) = stack.pop() {
            if expanded {
                postorder.push(nid);
            } else {
                stack.push((nid, true));
                for &cid in nodes[nid.index].direct_children.iter().rev() {
                    stack.push((cid, false));
                }
            }
        }
    }

    let mut metadata_comparisons = 0usize;
    let mut metadata_moves = 0usize;
    let mut shared_donors: HashMap<
        FlatNodeId,
        Vec<(
            MetadataBag<RawSyntaxNodeId>,
            MetadataBag<String>,
            MetadataBag<ReferenceMarker>,
        )>,
    > = HashMap::new();
    for nid in &postorder {
        if survives[nid.index] {
            if let Some(donors) = shared_donors.remove(nid) {
                let mut rec_data =
                    std::mem::replace(&mut nodes[nid.index], placeholder_flat_node()).into_data();
                for (d_ids, d_types, d_refs) in donors {
                    rec_data.node_ids.append(d_ids, &mut metadata_moves);
                    rec_data.node_types.append(d_types, &mut metadata_moves);
                    rec_data.ref_markers.append(d_refs, &mut metadata_moves);
                }
                rec_data.keep_structural_host = true;
                nodes[nid.index] = FlatNodeRecord::from_data(rec_data);
            }
            continue;
        }
        if let Some(touch) = touches[nid.index] {
            let mut rec_data =
                std::mem::replace(&mut nodes[nid.index], placeholder_flat_node()).into_data();
            let donor_ids =
                std::mem::replace(&mut rec_data.node_ids, MetadataBag::single(rec_data.id));
            let donor_types = std::mem::replace(&mut rec_data.node_types, MetadataBag::empty());
            let donor_refs = std::mem::replace(&mut rec_data.ref_markers, MetadataBag::empty());
            nodes[nid.index] = FlatNodeRecord::from_data(rec_data);
            match touch.as_data() {
                data!(DonorTouch::Single { group_idx }) => {
                    let group = &mut groups[*group_idx];
                    group.node_ids.append(donor_ids, &mut metadata_moves);
                    group.node_types.append(donor_types, &mut metadata_moves);
                    group.ref_markers.append(donor_refs, &mut metadata_moves);
                }
                data!(DonorTouch::Multiple {
                    shallowest_anchor,
                    ..
                }) => {
                    shared_donors.entry(*shallowest_anchor).or_default().push((
                        donor_ids,
                        donor_types,
                        donor_refs,
                    ));
                }
            }
        }
    }
    let _ = &mut metadata_comparisons;
    assert!(
        shared_donors.is_empty(),
        "every shared donor reached its surviving insertion ancestor"
    );

    #[cfg(any(test, feature = "fixture-test-support"))]
    if let Some(ref mut trace_vec) = trace_out {
        for group in &groups {
            trace_vec.push(new!(AppliedCompoundTrace {
                compound_block_id: block_id_for(group.id),
                compound_part_id: group.id,
                spec_index: group.spec_index,
                anchor_raw_id: nodes[group.anchor.index].id,
                inherited_field_label: group.inherited_field_label,
                inherited_field_index: group.inherited_field_index,
                member_part_ids: group
                    .member_stream_indices
                    .iter()
                    .map(|&si| stream[si].part.id)
                    .collect(),
            }));
        }
    }

    // Step 4: Single stream scan (`design.md:148`).
    // Seed the root as encountered. At a first member, encounter its compound at its anchor.
    // At later members, do nothing. At a surviving leaf, encounter that leaf at its owner.
    let mut encountered = vec![false; nodes.len()];
    encountered[0] = true;
    let mut chain_stack: Vec<FlatNodeId> = Vec::new();
    let mut surviving_edge_links = 0usize;

    for si in 0..stream.len() {
        match stream_claim[si] {
            Some((group_idx, true)) => {
                let anchor = groups[group_idx].anchor;
                link_unencountered_ancestors(
                    anchor,
                    &mut encountered,
                    &mut nodes,
                    &mut chain_stack,
                    &mut surviving_edge_links,
                );
                let mut anchor_data =
                    std::mem::replace(&mut nodes[anchor.index], placeholder_flat_node())
                        .into_data();
                anchor_data
                    .rebuilt_items
                    .push(new!(FlatRebuiltItem::Compound(group_idx)));
                nodes[anchor.index] = FlatNodeRecord::from_data(anchor_data);
                surviving_edge_links += 1;
            }
            Some((_, false)) => {}
            None => {
                let owner = stream[si].owner;
                link_unencountered_ancestors(
                    owner,
                    &mut encountered,
                    &mut nodes,
                    &mut chain_stack,
                    &mut surviving_edge_links,
                );
                let mut owner_data =
                    std::mem::replace(&mut nodes[owner.index], placeholder_flat_node()).into_data();
                owner_data
                    .rebuilt_items
                    .push(new!(FlatRebuiltItem::Leaf(si)));
                nodes[owner.index] = FlatNodeRecord::from_data(owner_data);
                surviving_edge_links += 1;
            }
        }
    }

    // Ensure any surviving structural-host-only branch (if any had zero leaves/compounds beneath it)
    // is also linked in original child order.
    for idx in 1..nodes.len() {
        if survives[idx] && !encountered[idx] {
            link_unencountered_ancestors(
                FlatNodeId::new(idx),
                &mut encountered,
                &mut nodes,
                &mut chain_stack,
                &mut surviving_edge_links,
            );
        }
    }

    // Build materialized `BlockTreeNode`s for each applied compound group.
    let mut built_compounds: Vec<Option<BlockTreeNode>> = groups
        .into_iter()
        .map(|mut group| {
            let display_text = group
                .member_stream_indices
                .iter()
                .map(|&si| stream[si].part.display_text.as_str())
                .collect::<Vec<_>>()
                .join(" ");
            let token_kind =
                (group.spec.kind == GentufaCompoundKind::CmavoSequence).then_some(WordKind::Cmavo);
            let part = new!(BlockLeafPart {
                id: group.id,
                range: Some(group.spec.range),
                role: GentufaBlockRole::Normal,
                error_index: None,
                token_kind,
                word_key: None,
                raw_text: source_text_for_range(source, Some(group.spec.range)),
                display_text,
                origin: new!(BlockLeafOrigin::Compound {
                    kind: group.spec.kind,
                }),
                columns: group.spec.columns,
            });
            let item = new!(BlockChildItem::Leaf {
                field_label: None,
                field_index: None,
                part,
            });
            Some(
                generated_block_tree_node_from_bags(
                    group.id,
                    group.inherited_field_label,
                    group.inherited_field_index,
                    std::mem::take(&mut group.node_ids),
                    "Compound".to_owned(),
                    GentufaBlockRole::Normal,
                    None,
                    token_kind,
                    std::mem::take(&mut group.ref_markers),
                    std::mem::take(&mut group.node_types),
                    vec![item],
                    source,
                    None,
                )
                .expect("compound has positive source coverage"),
            )
        })
        .collect();

    let mut stream_slots: Vec<Option<FlatLeafOccurrence>> = stream.into_iter().map(Some).collect();
    let mut built_nodes: Vec<Option<BlockTreeNode>> = (0..nodes.len()).map(|_| None).collect();

    // Bottom-up iterative reconstruction in postorder.
    for nid in postorder {
        if !encountered[nid.index] {
            continue;
        }
        let rec_data =
            std::mem::replace(&mut nodes[nid.index], placeholder_flat_node()).into_data();
        let mut items = Vec::with_capacity(rec_data.rebuilt_items.len());
        for rebuilt in rec_data.rebuilt_items {
            match rebuilt.into_data() {
                data!(FlatRebuiltItem::Node(child_id)) => {
                    let child_node = built_nodes[child_id.index]
                        .take()
                        .expect("postorder builds child before parent");
                    items.push(new!(BlockChildItem::Node(child_node)));
                }
                data!(FlatRebuiltItem::Compound(group_idx)) => {
                    let comp_node = built_compounds[group_idx]
                        .take()
                        .expect("each compound inserted once");
                    items.push(new!(BlockChildItem::Node(comp_node)));
                }
                data!(FlatRebuiltItem::Leaf(si)) => {
                    let leaf_occ = stream_slots[si]
                        .take()
                        .expect("each surviving leaf inserted once")
                        .into_data();
                    items.push(new!(BlockChildItem::Leaf {
                        field_label: leaf_occ.field_label,
                        field_index: leaf_occ.field_index,
                        part: leaf_occ.part,
                    }));
                }
            }
        }
        let span = generated_block_source_range(&items);
        let summary = generated_block_leaf_summary(&items);
        let leaf_word = summary.leaf_word.map(str::to_owned);
        let leaf_token_kind = summary.token_kind;
        let rebuilt_node = new!(BlockTreeNode {
            keep_structural_host: rec_data.keep_structural_host,
            id: rec_data.id,
            field_label: rec_data.field_label,
            field_index: rec_data.field_index,
            node_ids: rec_data.node_ids,
            label: rec_data.label,
            role: rec_data.role,
            error_index: rec_data.error_index,
            token_kind: leaf_token_kind.or(rec_data.token_kind),
            ref_markers: rec_data.ref_markers,
            span,
            items,
            node_types: rec_data.node_types,
            ancestors: Vec::new(),
            depth: 0,
            raw_text: source_text_for_range(source, span),
            leaf_word,
            computed_gloss: rec_data.computed_gloss,
        });
        built_nodes[nid.index] = Some(rebuilt_node);
    }

    let _ = (
        flatten_node_visits,
        flatten_leaf_visits,
        lca_lifting_steps,
        spec_member_lookups,
        surviving_edge_links,
        metadata_comparisons,
        metadata_moves,
        built_compounds.len(),
    );
    #[cfg(not(any(test, feature = "fixture-test-support")))]
    let _ = unapplied.len();
    #[cfg(any(test, feature = "fixture-test-support"))]
    if let Some(work) = work_out.as_mut() {
        work.flatten_node_visits += flatten_node_visits;
        work.flatten_leaf_visits += flatten_leaf_visits;
        work.lca_lifting_steps += lca_lifting_steps;
        work.spec_member_lookups += spec_member_lookups;
        work.surviving_edge_links += surviving_edge_links;
        work.metadata_comparisons += metadata_comparisons;
        work.metadata_moves += metadata_moves;
    }

    let rebuilt_root = built_nodes[0]
        .take()
        .expect("root is an insertion anchor or retains non-members");
    (rebuilt_root, applied, unapplied)
}

#[requires(target.index < encountered.len() && encountered.len() == nodes.len() && encountered[0])]
#[ensures(encountered[target.index] && stack.is_empty())]
fn link_unencountered_ancestors(
    mut target: FlatNodeId,
    encountered: &mut [bool],
    nodes: &mut [FlatNodeRecord],
    stack: &mut Vec<FlatNodeId>,
    surviving_edge_links: &mut usize,
) {
    stack.clear();
    while !encountered[target.index] {
        stack.push(target);
        target = nodes[target.index]
            .parent
            .expect("root 0 is pre-seeded as encountered");
    }
    while let Some(child_id) = stack.pop() {
        encountered[child_id.index] = true;
        let parent_id = nodes[child_id.index]
            .parent
            .expect("non-root child has parent");
        let mut parent_data =
            std::mem::replace(&mut nodes[parent_id.index], placeholder_flat_node()).into_data();
        parent_data
            .rebuilt_items
            .push(new!(FlatRebuiltItem::Node(child_id)));
        nodes[parent_id.index] = FlatNodeRecord::from_data(parent_data);
        *surviving_edge_links += 1;
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|indices| indices.len() == spec.members.len()) || ret.is_err())]
#[allow(clippy::too_many_arguments)]
fn prepare_compound(
    spec: &GentufaCompoundSpec,
    source: &str,
    stream: &[FlatLeafOccurrence],
    normal_stream_indices: &[usize],
    by_range: &BTreeMap<(usize, usize), Vec<usize>>,
    zei_group_lengths: &HashMap<RawSyntaxNodeId, usize>,
    owners: &HashMap<RawSyntaxNodeId, usize>,
    spec_member_lookups: &mut usize,
) -> Result<Vec<usize>, GentufaCompoundNonApplicationReason> {
    use GentufaCompoundNonApplicationReason as Reason;
    if source
        .get(spec.range.byte_start..spec.range.byte_end)
        .is_none()
    {
        return Err(Reason::SourceRangeMismatch);
    }
    let mut indices = Vec::with_capacity(spec.members.len());
    let mut zei_group = None;
    for member in &spec.members {
        *spec_member_lookups += 1;
        let Some(indices_at_range) =
            by_range.get(&(member.range.byte_start, member.range.byte_end))
        else {
            return Err(Reason::MissingOrAmbiguousMember);
        };
        let [normal_idx] = indices_at_range.as_slice() else {
            return Err(Reason::MissingOrAmbiguousMember);
        };
        let part = &stream[normal_stream_indices[*normal_idx]].part;
        if part.range != Some(member.range) {
            return Err(Reason::SourceRangeMismatch);
        }
        if !part.role.is_normal()
            || matches!(part.origin.as_data(), data!(BlockLeafOrigin::Verbatim))
        {
            return Err(Reason::RecoveryOrVerbatim);
        }
        if owners.contains_key(&part.id) {
            return Err(Reason::OverlappingMembers);
        }
        match (member.expectation.as_data(), part.origin.as_data()) {
            (
                data!(GentufaCompoundExpectation::Cmavo {
                    canonical: expected,
                }),
                data!(BlockLeafOrigin::PlainCmavo { canonical }),
            ) if expected == canonical => {}
            (
                data!(GentufaCompoundExpectation::ZeiMember),
                data!(BlockLeafOrigin::CompositeMember {
                    group,
                    kind: CompositeKind::Zei,
                }),
            ) => {
                if zei_group.is_some_and(|previous| previous != *group) {
                    return Err(Reason::IncompleteZei);
                }
                zei_group = Some(*group);
            }
            _ => return Err(Reason::OriginMismatch),
        }
        if indices
            .last()
            .is_some_and(|previous| *previous + 1 != *normal_idx)
        {
            return Err(Reason::NonConsecutiveMembers);
        }
        indices.push(*normal_idx);
    }
    if let Some(group) = zei_group
        && zei_group_lengths.get(&group) != Some(&indices.len())
    {
        return Err(Reason::IncompleteZei);
    }
    if indices
        .iter()
        .map(|&ni| stream[normal_stream_indices[ni]].part.columns.get())
        .sum::<usize>()
        != spec.columns.get()
    {
        return Err(Reason::WidthMismatch);
    }
    Ok(indices)
}

#[cfg(test)]
mod tests {
    use std::collections::HashSet;

    use super::*;

    #[invariant(projected.applied.len() == 1 && projected.applied[0].spec == *spec)]
    struct CompoundFixture {
        bare: GentufaBlocksLayout,
        projected: GentufaCompoundLayout,
        spec: GentufaCompoundSpec,
    }

    #[requires(count >= 2)]
    #[ensures(true)]
    fn fixture(
        source: &str,
        kind: GentufaCompoundKind,
        count: usize,
        show_elided: bool,
    ) -> CompoundFixture {
        let words = segment_words_with_modifiers(source).unwrap();
        let syntax = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &jbotci_syntax::ParseOptions::default(),
        )
        .unwrap();
        let mut spans = Vec::new();
        if kind == GentufaCompoundKind::Zei {
            words[0].source_spans_into(&mut spans);
        } else {
            spans.extend(
                words[..count]
                    .iter()
                    .map(|word| word.bare_word().unwrap().span()),
            );
        }
        let range = range_from_spans(spans.iter().copied()).unwrap();
        let members = spans
            .iter()
            .enumerate()
            .map(|(index, span)| {
                new!(GentufaCompoundMember {
                    range: range_from_span(span),
                    expectation: if kind == GentufaCompoundKind::Zei {
                        new!(GentufaCompoundExpectation::ZeiMember)
                    } else {
                        new!(GentufaCompoundExpectation::Cmavo {
                            canonical: words[index].bare_word().unwrap().canonical_phonemes()
                        })
                    },
                })
            })
            .collect();
        let spec = new!(GentufaCompoundSpec {
            kind,
            range,
            members,
            lookup_text: "test attestation".to_owned(),
            columns: NonZeroUsize::new(count).unwrap()
        });
        let options = GentufaBlockOptions {
            show_elided,
            ..GentufaBlockOptions::default()
        };
        let bare = generated_model_blocks_layout_with_references::<()>(
            &syntax,
            source,
            None,
            None,
            &[],
            &options,
        );
        let projected = generated_model_blocks_layout_with_compounds(
            &syntax,
            source,
            None,
            None,
            &[],
            &options,
            std::slice::from_ref(&spec),
        );
        new!(CompoundFixture {
            bare,
            projected,
            spec,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_grid(layout: &GentufaBlocksLayout) {
        for row in 0..layout.max_row {
            for col in 0..layout.max_col {
                let covering = layout
                    .blocks
                    .iter()
                    .filter(|block| {
                        block.row <= row
                            && row < block.row + block.row_span
                            && block.col <= col
                            && col < block.col + block.col_span
                    })
                    .count();
                assert_eq!(
                    covering, 1,
                    "cell ({row}, {col}) must be covered exactly once: {layout:#?}"
                );
            }
        }
        for block in layout.blocks.iter().filter(|block| block.is_leaf) {
            assert_eq!(block.row + block.row_span, layout.max_row);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn pre_collapse_groups_keep_columns_across_depths_and_transparent_elision() {
        for (source, kind, count, label) in [
            (
                "la pa da cu klama",
                GentufaCompoundKind::CmavoSequence,
                3,
                "la pa da",
            ),
            (
                "bapuba klama",
                GentufaCompoundKind::CmavoSequence,
                2,
                "ba pu",
            ),
            (
                "batke zei uidje",
                GentufaCompoundKind::Zei,
                3,
                "batke zei uidje",
            ),
            (
                "batke zei uidje zei klama",
                GentufaCompoundKind::Zei,
                5,
                "batke zei uidje zei klama",
            ),
            (
                "denpa bu zei sance",
                GentufaCompoundKind::Zei,
                4,
                "denpa bu zei sance",
            ),
        ] {
            for show_elided in [false, true] {
                let fixture = fixture(source, kind, count, show_elided).into_data();
                assert!(
                    fixture.projected.unapplied.is_empty(),
                    "{source}: {:?}",
                    fixture.projected.unapplied
                );
                assert_eq!(fixture.projected.applied.len(), 1);
                let layout = &fixture.projected.layout;
                assert_eq!(layout.max_col, fixture.bare.max_col);
                let compounds: Vec<_> = layout
                    .blocks
                    .iter()
                    .filter(|block| block.compound_kind.is_some())
                    .collect();
                assert_eq!(compounds.len(), 1);
                let mut original_members: Vec<_> = fixture
                    .bare
                    .blocks
                    .iter()
                    .filter(|block| {
                        block.is_leaf
                            && block.role.is_normal()
                            && block.span.is_some_and(|range| {
                                fixture
                                    .spec
                                    .members
                                    .iter()
                                    .any(|member| member.range == range)
                            })
                    })
                    .collect();
                original_members.sort_by_key(|block| block.col);
                assert_eq!(
                    compounds[0].display_text,
                    original_members
                        .iter()
                        .map(|block| block.display_text.as_str())
                        .collect::<Vec<_>>()
                        .join(" ")
                );
                assert_eq!(
                    jbotci_morphology::canonicalize_text(&compounds[0].display_text),
                    label
                );
                assert_eq!(compounds[0].span, Some(fixture.spec.range));
                assert_eq!(compounds[0].col_span, count);
                assert!(compounds[0].is_leaf);
                assert_eq!(
                    compounds[0].token_kind,
                    (kind == GentufaCompoundKind::CmavoSequence).then_some(WordKind::Cmavo)
                );
                assert_grid(layout);
                if source.starts_with("la") && show_elided {
                    let mut leaves: Vec<_> =
                        layout.blocks.iter().filter(|block| block.is_leaf).collect();
                    leaves.sort_by_key(|block| block.col);
                    // The renderer adds the star from the typed Elided role.
                    assert_eq!(
                        leaves[..3]
                            .iter()
                            .map(|block| block.display_text.as_str())
                            .collect::<Vec<_>>(),
                        ["la pa da", "boi", "ku"]
                    );
                    assert!(leaves[1].role.is_elided() && leaves[2].role.is_elided());
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_specs_leave_the_ordinary_projection_identical() {
        let source = "ba pu klama";
        let fixture = fixture(source, GentufaCompoundKind::CmavoSequence, 2, false).into_data();
        let words = segment_words_with_modifiers(source).unwrap();
        let syntax = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &jbotci_syntax::ParseOptions::default(),
        )
        .unwrap();
        let invalid = fixture
            .spec
            .with_data(data! {columns: NonZeroUsize::new(3).unwrap()});
        let result = generated_model_blocks_layout_with_compounds(
            &syntax,
            source,
            None,
            None,
            &[],
            &GentufaBlockOptions::default(),
            &[invalid],
        );
        assert_eq!(result.layout, fixture.bare);
        assert!(result.applied.is_empty());
        assert_eq!(
            result.unapplied[0].reason,
            GentufaCompoundNonApplicationReason::WidthMismatch
        );
        let empty = generated_model_blocks_layout_with_compounds(
            &syntax,
            source,
            None,
            None,
            &[],
            &GentufaBlockOptions::default(),
            &[],
        );
        assert_eq!(empty.layout, fixture.bare);
    }

    #[requires(words.len() >= 2)]
    #[ensures(ret.members.len() == words.len())]
    fn cmavo_spec(words: &[WordLike]) -> GentufaCompoundSpec {
        let members = words
            .iter()
            .map(|word| {
                let word = word.bare_word().expect("plain fixture cmavo");
                new!(GentufaCompoundMember {
                    range: range_from_span(word.span()),
                    expectation: new!(GentufaCompoundExpectation::Cmavo {
                        canonical: word.canonical_phonemes()
                    })
                })
            })
            .collect::<Vec<_>>();
        let first = members.first().unwrap().range;
        let last = members.last().unwrap().range;
        new!(GentufaCompoundSpec {
            kind: GentufaCompoundKind::CmavoSequence,
            range: new!(WebSourceRange {
                byte_start: first.byte_start,
                byte_end: last.byte_end,
                char_start: first.char_start,
                char_end: last.char_end
            }),
            members,
            lookup_text: "test attestation".to_owned(),
            columns: NonZeroUsize::new(words.len()).unwrap(),
        })
    }

    #[requires(!children.is_empty() || !parts.is_empty())]
    #[ensures(ret.id == RawSyntaxNodeId(id))]
    fn deep_fixture_node(
        id: usize,
        children: Vec<BlockTreeNode>,
        parts: Vec<BlockLeafPart>,
        source: &str,
    ) -> BlockTreeNode {
        let mut items = Vec::with_capacity(parts.len() + children.len());
        for part in parts {
            items.push(new!(BlockChildItem::Leaf {
                field_label: None,
                field_index: None,
                part,
            }));
        }
        for child in children {
            items.push(new!(BlockChildItem::Node(child)));
        }
        generated_block_tree_node_from_parts(
            RawSyntaxNodeId(id),
            None,
            None,
            vec![RawSyntaxNodeId(id)],
            "Fixture".to_owned(),
            GentufaBlockRole::Normal,
            None,
            None,
            Vec::new(),
            vec!["Fixture".to_owned()],
            items,
            source,
            None,
        )
        .expect("fixture has source coverage")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_compound_rewrite_preserves_order_and_structural_hosts() {
        const DEPTH: usize = 2048;
        let source = "ba pu ca";
        let words = segment_words_with_modifiers(source).unwrap();
        let spec = cmavo_spec(&words[..2]);
        let mut parts = words.iter().enumerate().map(|(index, word)| {
            let word = word.bare_word().unwrap();
            new!(BlockLeafPart {
                id: RawSyntaxNodeId(index),
                range: Some(range_from_span(word.span())),
                role: GentufaBlockRole::Normal,
                error_index: None,
                token_kind: Some(WordKind::Cmavo),
                word_key: None,
                raw_text: word.canonical_phonemes(),
                display_text: word.canonical_phonemes(),
                origin: new!(BlockLeafOrigin::PlainCmavo {
                    canonical: word.canonical_phonemes()
                }),
                columns: NonZeroUsize::new(1).unwrap(),
            })
        });
        let own_part = parts.next().unwrap();
        let donor = deep_fixture_node(11, Vec::new(), vec![parts.next().unwrap()], source);
        let survivor = deep_fixture_node(12, Vec::new(), vec![parts.next().unwrap()], source);
        let mut root = deep_fixture_node(10, vec![donor, survivor], vec![own_part], source)
            .with_data(data! { keep_structural_host: true });
        for depth in 0..DEPTH {
            root = deep_fixture_node(20 + depth, vec![root], Vec::new(), source)
                .with_data(data! { keep_structural_host: true });
        }

        let (mut root, applied, unapplied) = rewrite_compounds(root, source, &[spec], None, None);
        assert!(unapplied.is_empty());
        assert_eq!(applied.len(), 1);
        // Consume the chain iteratively too: recursive Drop must not disguise
        // whether the traversal itself handles a deeply collected block tree.
        for depth in (0..DEPTH).rev() {
            let mut node = root.into_data();
            assert_eq!(node.id, RawSyntaxNodeId(20 + depth));
            assert!(node.keep_structural_host);
            assert_eq!(node.items.len(), 1);
            let data!(BlockChildItem::Node(child)) = node.items.pop().unwrap().into_data() else {
                panic!("expected single child node");
            };
            root = child;
        }
        let node = root.into_data();
        assert_eq!(node.id, RawSyntaxNodeId(10));
        assert!(node.keep_structural_host);
        assert_eq!(node.items.len(), 2);
        let data!(BlockChildItem::Node(compound)) = node.items[0].as_data() else {
            panic!("expected compound at first-member slot 0");
        };
        assert_eq!(
            node_compound_kind(compound),
            Some(GentufaCompoundKind::CmavoSequence)
        );
        let data!(BlockChildItem::Leaf {
            part: comp_part,
            ..
        }) = compound.items[0].as_data()
        else {
            panic!("expected compound leaf");
        };
        assert_eq!(comp_part.display_text, "ba pu");
        assert!(compound.node_ids.contains(&RawSyntaxNodeId(11)));
        let data!(BlockChildItem::Node(survivor_node)) = node.items[1].as_data() else {
            panic!("expected survivor at slot 1");
        };
        assert_eq!(survivor_node.id, RawSyntaxNodeId(12));
        let data!(BlockChildItem::Leaf {
            part: surv_part,
            ..
        }) = survivor_node.items[0].as_data()
        else {
            panic!("expected survivor leaf");
        };
        assert_eq!(surv_part.display_text, "ca");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn straddling_compound_preserves_the_donor_nodes_remaining_word() {
        let source = "mi re pa moi";
        let words = segment_words_with_modifiers(source).unwrap();
        let syntax = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &jbotci_syntax::ParseOptions::default(),
        )
        .unwrap();
        let spec = cmavo_spec(&words[2..]);
        for show_elided in [false, true] {
            let options = GentufaBlockOptions {
                show_elided,
                ..GentufaBlockOptions::default()
            };
            let bare = generated_model_blocks_layout_with_references::<()>(
                &syntax,
                source,
                None,
                None,
                &[],
                &options,
            );
            let projected = generated_model_blocks_layout_with_compounds::<()>(
                &syntax,
                source,
                None,
                None,
                &[],
                &options,
                std::slice::from_ref(&spec),
            );
            assert!(projected.unapplied.is_empty());
            assert_eq!(projected.applied.len(), 1);
            assert_eq!(projected.layout.max_col, bare.max_col);
            let retained = projected
                .layout
                .blocks
                .iter()
                .filter(|block| block.is_leaf && block.raw_text == "re")
                .collect::<Vec<_>>();
            assert_eq!(retained.len(), 1, "the donor must keep its remaining word");
            assert_eq!(retained[0].display_text, "re");
            assert_eq!(retained[0].token_kind, Some(WordKind::Cmavo));
            assert_eq!(retained[0].compound_kind, None);
            assert_eq!(retained[0].col_span, 1);
            assert_eq!(
                retained[0].span,
                Some(range_from_span(words[1].bare_word().unwrap().span()))
            );
            assert_grid(&projected.layout);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_members_are_rejected_without_changing_the_recovered_projection() {
        let source = "mi ku i do";
        let words = segment_words_with_modifiers(source).unwrap();
        let recovered = jbotci_syntax::parse_syntax_tree_recovered_with_source_and_options(
            &words,
            source,
            &jbotci_syntax::ParseOptions::default(),
        )
        .expect("an uninterrupted recovered parse returns a tree");
        assert_eq!(recovered.errors.len(), 1);
        let options = GentufaBlockOptions::default();
        let bare = recovered_generated_model_blocks_layout::<()>(
            recovered.parse_tree.as_ref(),
            source,
            recovered.errors.len(),
            &[],
            &options,
        );
        let result = recovered_generated_model_blocks_layout_with_compounds::<()>(
            recovered.parse_tree.as_ref(),
            source,
            recovered.errors.len(),
            &[],
            &options,
            &[cmavo_spec(&words[..2])],
        );
        assert_eq!(result.layout, bare);
        assert!(result.applied.is_empty());
        assert_eq!(
            result.unapplied[0].reason,
            GentufaCompoundNonApplicationReason::RecoveryOrVerbatim
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn partial_zei_and_nonconsecutive_cmavo_specs_cannot_absorb_other_terminals() {
        for (source, kind, count) in [
            ("batke zei uidje zei klama", GentufaCompoundKind::Zei, 5),
            ("ba pu ba klama", GentufaCompoundKind::CmavoSequence, 3),
        ] {
            let fixture = fixture(source, kind, count, false).into_data();
            let words = segment_words_with_modifiers(source).unwrap();
            let syntax = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                &words,
                source,
                &jbotci_syntax::ParseOptions::default(),
            )
            .unwrap();
            let mut spec = fixture.spec.into_data();
            let expected = if kind == GentufaCompoundKind::Zei {
                spec.members.truncate(3);
                let end = spec.members.last().unwrap().range;
                spec.range = spec
                    .range
                    .with_data(data! {byte_end: end.byte_end, char_end: end.char_end});
                GentufaCompoundNonApplicationReason::IncompleteZei
            } else {
                spec.members.remove(1);
                GentufaCompoundNonApplicationReason::NonConsecutiveMembers
            };
            spec.columns = NonZeroUsize::new(spec.members.len()).unwrap();
            let result = generated_model_blocks_layout_with_compounds::<()>(
                &syntax,
                source,
                None,
                None,
                &[],
                &GentufaBlockOptions::default(),
                &[GentufaCompoundSpec::from_data(spec)],
            );
            assert_eq!(result.layout, fixture.bare);
            assert!(result.applied.is_empty());
            assert_eq!(result.unapplied[0].reason, expected);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn disjoint_groups_preserve_all_structural_identities() {
        for (source, split, end) in [
            ("pu ba pu ba klama", 2, 4),
            ("la pa da ca klama", 2, 4),
            ("la pa da la re de cu klama", 2, 6),
        ] {
            for show_elided in [false, true] {
                let words = segment_words_with_modifiers(source).unwrap();
                let syntax =
                    jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                        &words,
                        source,
                        &jbotci_syntax::ParseOptions::default(),
                    )
                    .unwrap();
                let options = GentufaBlockOptions {
                    show_elided,
                    ..GentufaBlockOptions::default()
                };
                let bare = generated_model_blocks_layout_with_references::<()>(
                    &syntax,
                    source,
                    None,
                    None,
                    &[],
                    &options,
                );
                let result = generated_model_blocks_layout_with_compounds::<()>(
                    &syntax,
                    source,
                    None,
                    None,
                    &[],
                    &options,
                    &[cmavo_spec(&words[..split]), cmavo_spec(&words[split..end])],
                );
                assert!(
                    result.unapplied.is_empty(),
                    "{source}: {:?}",
                    result.unapplied
                );
                assert_eq!(result.applied.len(), 2);
                assert_eq!(
                    result.layout.max_col, bare.max_col,
                    "source width for {source}"
                );
                assert_grid(&result.layout);
                let before = bare
                    .blocks
                    .iter()
                    .flat_map(|block| &block.node_ids)
                    .collect::<HashSet<_>>();
                let after = result
                    .layout
                    .blocks
                    .iter()
                    .flat_map(|block| &block.node_ids)
                    .collect::<HashSet<_>>();
                assert!(
                    before.is_subset(&after),
                    "lost identities for {source}: {:?}",
                    before.difference(&after).collect::<Vec<_>>()
                );
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn mark_shared_donors(
        node: BlockTreeNode,
        range: WebSourceRange,
        markers: &mut Vec<ReferenceMarker>,
    ) -> BlockTreeNode {
        let mut node = node.into_data();
        if node.span == Some(range) {
            let marker = ReferenceMarker {
                role: ReferenceMarkerRole::Referent,
                kind: ReferenceMarkerKind::Reference,
                label: ReferenceLabel::new("shared", NonZeroUsize::new(node.id.0 + 1), None),
                source: Some(new!(ReferenceMarkerSource::DiscourseEdge {
                    edge: node.id.0,
                    source_node: node.id.0,
                    target_node: node.id.0 + 1,
                    display_word: "shared".to_owned(),
                    lookup_word: "shared".to_owned()
                })),
                tooltip: None,
            };
            markers.push(marker.clone());
            node.ref_markers.push(marker);
        }
        node.items = node
            .items
            .into_iter()
            .map(|item| match item.into_data() {
                data!(BlockChildItem::Node(child)) => {
                    new!(BlockChildItem::Node(mark_shared_donors(
                        child, range, markers
                    )))
                }
                data!(BlockChildItem::Leaf {
                    field_label,
                    field_index,
                    part,
                }) => new!(BlockChildItem::Leaf {
                    field_label,
                    field_index,
                    part,
                }),
            })
            .collect();
        BlockTreeNode::from_data(node)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn jointly_emptied_paths_keep_one_shared_structural_reference_host() {
        let source = "la pa da ca klama";
        let words = segment_words_with_modifiers(source).unwrap();
        let syntax = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
            &words,
            source,
            &jbotci_syntax::ParseOptions::default(),
        )
        .unwrap();
        let shared_range = cmavo_spec(&words[1..3]).range;
        for show_elided in [false, true] {
            let options = GentufaBlockOptions {
                show_elided,
                ..GentufaBlockOptions::default()
            };
            let bare = generated_model_blocks_layout_with_references::<()>(
                &syntax,
                source,
                None,
                None,
                &[],
                &options,
            );
            let mut collector = GeneratedBlockCollector::<false>::new(source, &options, None, None);
            syntax.visit_in_order(&mut collector);
            let mut markers = Vec::new();
            collector.root = Some(mark_shared_donors(
                collector.root.take().unwrap(),
                shared_range,
                &mut markers,
            ));
            assert!(!markers.is_empty());
            let result = finish_blocks_layout::<(), false>(
                collector,
                &[],
                &[cmavo_spec(&words[..2]), cmavo_spec(&words[2..4])],
            );
            assert!(result.unapplied.is_empty());
            assert_eq!(result.layout.max_col, bare.max_col);
            assert_grid(&result.layout);
            let mut shared_host = None;
            for marker in &markers {
                let hosts = result
                    .layout
                    .blocks
                    .iter()
                    .filter(|block| block.ref_markers.contains(marker))
                    .collect::<Vec<_>>();
                assert_eq!(hosts.len(), 1);
                let host = hosts[0];
                assert!(host.compound_kind.is_none());
                if !show_elided {
                    assert!(!host.is_leaf);
                    assert_eq!(host.col_span, bare.max_col);
                    if let Some(previous) = shared_host {
                        assert_eq!(host.block_id, previous);
                    }
                    shared_host = Some(host.block_id.clone());
                    let data!(ReferenceMarkerSource::DiscourseEdge { source_node, .. }) =
                        marker.source.as_ref().unwrap().as_data()
                    else {
                        unreachable!()
                    };
                    assert_eq!(
                        result
                            .layout
                            .blocks
                            .iter()
                            .filter(|block| block.node_ids.contains(source_node))
                            .count(),
                        1
                    );
                }
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn mark_donors(
        node: BlockTreeNode,
        moved: &mut Vec<ReferenceMarker>,
        retained: &mut Vec<ReferenceMarker>,
    ) -> BlockTreeNode {
        let mut node = node.into_data();
        let role = node.items.iter().find_map(|item| match item.as_data() {
            data!(BlockChildItem::Leaf { part, .. }) => match part.origin.as_data() {
                data!(BlockLeafOrigin::PlainCmavo { canonical }) if canonical == "pa" => {
                    Some(ReferenceMarkerRole::Reference)
                }
                data!(BlockLeafOrigin::PlainCmavo { canonical }) if canonical == "da" => {
                    Some(ReferenceMarkerRole::Referent)
                }
                _ => None,
            },
            _ => None,
        });
        let retains_elided = node.items.iter().any(|item| {
            matches!(
                item.as_data(),
                data!(BlockChildItem::Leaf { part, .. }) if part.role.is_elided()
            )
        });
        if role.is_some() || retains_elided {
            let marker = ReferenceMarker {
                role: role.unwrap_or(ReferenceMarkerRole::Reference),
                kind: ReferenceMarkerKind::Reference,
                label: ReferenceLabel::new("test", NonZeroUsize::new(node.id.0 + 1), None),
                source: Some(new!(ReferenceMarkerSource::DiscourseEdge {
                    edge: node.id.0,
                    source_node: node.id.0,
                    target_node: node.id.0 + 1,
                    display_word: "test".to_owned(),
                    lookup_word: "test".to_owned()
                })),
                tooltip: None,
            };
            if role.is_some() {
                moved.push(marker.clone());
            } else {
                retained.push(marker.clone());
            }
            node.ref_markers.push(marker);
        }
        node.items = node
            .items
            .into_iter()
            .map(|item| match item.into_data() {
                data!(BlockChildItem::Node(child)) => {
                    new!(BlockChildItem::Node(mark_donors(child, moved, retained)))
                }
                data!(BlockChildItem::Leaf {
                    field_label,
                    field_index,
                    part,
                }) => new!(BlockChildItem::Leaf {
                    field_label,
                    field_index,
                    part,
                }),
            })
            .collect();
        BlockTreeNode::from_data(node)
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn member_markers_move_once_and_elided_ancestors_keep_their_own_markers() {
        let source = "la pa da cu klama";
        for show_elided in [false, true] {
            let fixture =
                fixture(source, GentufaCompoundKind::CmavoSequence, 3, show_elided).into_data();
            let words = segment_words_with_modifiers(source).unwrap();
            let syntax = jbotci_syntax::parse_syntax_tree_generated_model_with_source_and_options(
                &words,
                source,
                &jbotci_syntax::ParseOptions::default(),
            )
            .unwrap();
            let options = GentufaBlockOptions {
                show_elided,
                ..GentufaBlockOptions::default()
            };
            let mut collector = GeneratedBlockCollector::<false>::new(source, &options, None, None);
            syntax.visit_in_order(&mut collector);
            let mut moved = Vec::new();
            let mut retained = Vec::new();
            collector.root = Some(mark_donors(
                collector.root.take().unwrap(),
                &mut moved,
                &mut retained,
            ));
            assert_eq!(moved.len(), 2);
            assert_eq!(retained.is_empty(), !show_elided);
            let result = finish_blocks_layout(
                collector,
                &Vec::<GentufaBlockAnnotation>::new(),
                &[fixture.spec],
            );
            assert!(result.unapplied.is_empty());
            let compound = result
                .layout
                .blocks
                .iter()
                .find(|block| block.compound_kind.is_some())
                .unwrap();
            for marker in moved {
                assert!(compound.ref_markers.contains(&marker));
                assert_eq!(
                    result
                        .layout
                        .blocks
                        .iter()
                        .filter(|block| block.ref_markers.contains(&marker))
                        .count(),
                    1
                );
            }
            for marker in retained {
                assert!(!compound.ref_markers.contains(&marker));
                assert_eq!(
                    result
                        .layout
                        .blocks
                        .iter()
                        .filter(|block| block.ref_markers.contains(&marker))
                        .count(),
                    1
                );
            }
        }
    }
}
