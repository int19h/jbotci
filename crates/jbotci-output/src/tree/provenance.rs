//! Optional grammar provenance and writer-site emission trace for tree rendering.

use std::num::NonZeroU32;

#[allow(unused_imports)]
use bityzba::{data, ensures, invariant, new, requires};
use jbotci_morphology::Cmavo;

/// 1-based handle into [`TreeProvenanceTable::nodes`].
#[invariant(raw.get() > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProvenanceNodeId {
    pub raw: NonZeroU32,
}

impl ProvenanceNodeId {
    #[requires(index < u32::MAX as usize)]
    #[ensures(ret.index() == index)]
    pub fn from_index(index: usize) -> Self {
        let raw = NonZeroU32::new((index as u32) + 1).expect("checked < u32::MAX");
        new!(ProvenanceNodeId { raw })
    }

    #[requires(true)]
    #[ensures(ret == (self.raw.get() as usize) - 1)]
    pub fn index(self) -> usize {
        (self.raw.get() as usize) - 1
    }
}

/// 1-based handle into [`TreeProvenanceTable::items`].
#[invariant(raw.get() > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProvenanceItemId {
    pub raw: NonZeroU32,
}

impl ProvenanceItemId {
    #[requires(index < u32::MAX as usize)]
    #[ensures(ret.index() == index)]
    pub fn from_index(index: usize) -> Self {
        let raw = NonZeroU32::new((index as u32) + 1).expect("checked < u32::MAX");
        new!(ProvenanceItemId { raw })
    }

    #[requires(true)]
    #[ensures(ret == (self.raw.get() as usize) - 1)]
    pub fn index(self) -> usize {
        (self.raw.get() as usize) - 1
    }
}

/// 1-based handle into [`TreeProvenanceTable::leaves`].
#[invariant(raw.get() > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ProvenanceLeafId {
    pub raw: NonZeroU32,
}

impl ProvenanceLeafId {
    #[requires(index < u32::MAX as usize)]
    #[ensures(ret.index() == index)]
    pub fn from_index(index: usize) -> Self {
        let raw = NonZeroU32::new((index as u32) + 1).expect("checked < u32::MAX");
        new!(ProvenanceLeafId { raw })
    }

    #[requires(true)]
    #[ensures(ret == (self.raw.get() as usize) - 1)]
    pub fn index(self) -> usize {
        (self.raw.get() as usize) - 1
    }
}

/// Grammar or lexical node category in [`TreeProvenanceTable`].
#[invariant(::Syntax => !raw_constructor.is_empty() && !display_constructor.is_empty())]
#[invariant(::Lexical => !constructor.is_empty())]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvenanceNodeKind {
    Syntax {
        raw_constructor: &'static str,
        display_constructor: &'static str,
    },
    Lexical {
        constructor: &'static str,
    },
}

/// Grammar or lexical slot owning a child node, entry, or leaf.
#[invariant(::SyntaxFieldPrefix => !raw_constructor.is_empty() && field_name.is_none_or(|name| !name.is_empty()))]
#[invariant(::SyntaxFieldPayload => !raw_constructor.is_empty() && field_name.is_none_or(|name| !name.is_empty()))]
#[invariant(::SyntaxFieldElided => !raw_constructor.is_empty() && field_name.is_none_or(|name| !name.is_empty()))]
#[invariant(::SyntaxFreeModifiers => !raw_constructor.is_empty() && field_name.is_none_or(|name| !name.is_empty()))]
#[invariant(::SyntaxNodeTrailing => !raw_constructor.is_empty())]
#[invariant(::LexicalField => !constructor.is_empty() && field_name.is_none_or(|name| !name.is_empty()))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvenanceSlot {
    SyntaxFieldPrefix {
        owner_node: ProvenanceNodeId,
        raw_constructor: &'static str,
        field_index: usize,
        field_name: Option<&'static str>,
        primary: bool,
        prefix_index: usize,
    },
    SyntaxFieldPayload {
        owner_node: ProvenanceNodeId,
        raw_constructor: &'static str,
        field_index: usize,
        field_name: Option<&'static str>,
        primary: bool,
        sequence_index: Option<usize>,
    },
    SyntaxFieldElided {
        owner_node: ProvenanceNodeId,
        raw_constructor: &'static str,
        field_index: usize,
        field_name: Option<&'static str>,
        primary: bool,
    },
    SyntaxFreeModifiers {
        owner_node: ProvenanceNodeId,
        raw_constructor: &'static str,
        field_index: usize,
        field_name: Option<&'static str>,
        primary: bool,
        sequence_index: Option<usize>,
        modifier_index: Option<usize>,
    },
    SyntaxNodeTrailing {
        owner_node: ProvenanceNodeId,
        raw_constructor: &'static str,
        trailing_index: usize,
    },
    LexicalField {
        owner_node: ProvenanceNodeId,
        constructor: &'static str,
        field_index: usize,
        field_name: Option<&'static str>,
        primary: bool,
        sequence_index: Option<usize>,
    },
}

impl ProvenanceSlot {
    #[requires(true)]
    #[ensures(true)]
    pub fn owner_node(&self) -> ProvenanceNodeId {
        match self.as_data() {
            data!(ProvenanceSlot::SyntaxFieldPrefix { owner_node, .. })
            | data!(ProvenanceSlot::SyntaxFieldPayload { owner_node, .. })
            | data!(ProvenanceSlot::SyntaxFieldElided { owner_node, .. })
            | data!(ProvenanceSlot::SyntaxFreeModifiers { owner_node, .. })
            | data!(ProvenanceSlot::SyntaxNodeTrailing { owner_node, .. })
            | data!(ProvenanceSlot::LexicalField { owner_node, .. }) => *owner_node,
        }
    }

    /// Monotonic grammar order key within one owning node:
    /// `(0, field_index, field_phase, element_index, sub_index)` for fields and
    /// `(1, trailing_index, 0, 0, 0)` for node-trailing items.
    #[cfg(any(test, feature = "fixture-test-support"))]
    #[requires(true)]
    #[ensures(ret.0 <= 1)]
    pub fn intra_node_order_key(&self) -> (u8, usize, u8, usize, usize) {
        match self.as_data() {
            data!(ProvenanceSlot::SyntaxFieldPrefix {
                field_index,
                prefix_index,
                ..
            }) => (0, *field_index, 0, 0, *prefix_index),
            data!(ProvenanceSlot::SyntaxFieldPayload {
                field_index,
                sequence_index,
                ..
            }) => (0, *field_index, 1, sequence_index.unwrap_or(0), 0),
            data!(ProvenanceSlot::SyntaxFieldElided { field_index, .. }) => {
                (0, *field_index, 1, 0, 0)
            }
            data!(ProvenanceSlot::SyntaxFreeModifiers {
                field_index,
                sequence_index,
                modifier_index,
                ..
            }) => (
                0,
                *field_index,
                1,
                sequence_index.unwrap_or(usize::MAX),
                1 + modifier_index.unwrap_or(0),
            ),
            data!(ProvenanceSlot::SyntaxNodeTrailing { trailing_index, .. }) => {
                (1, *trailing_index, 0, 0, 0)
            }
            data!(ProvenanceSlot::LexicalField {
                field_index,
                sequence_index,
                ..
            }) => (0, *field_index, 1, sequence_index.unwrap_or(0), 0),
        }
    }
}

/// One node record in [`TreeProvenanceTable`].
#[invariant(parent.is_some() == enclosing_slot.is_some())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceNodeRecord {
    pub id: ProvenanceNodeId,
    pub parent: Option<ProvenanceNodeId>,
    pub enclosing_slot: Option<ProvenanceSlot>,
    pub kind: ProvenanceNodeKind,
}

/// Ordered collapse chain of slots from a surviving parent node down to a rendered entry.
#[invariant(!steps.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceItemRecord {
    pub id: ProvenanceItemId,
    pub steps: Vec<ProvenanceSlot>,
}

/// Error origin category for a recovery error leaf.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProvenanceErrorOrigin {
    FieldPrefix,
    Payload,
    NodeTrailing,
}

/// Intrinsic leaf payload recorded before display-tree collapsing.
#[invariant(::Word => !constructor.is_empty() && !phonemes.is_empty() && intrinsic_span.is_none_or(|(s, e)| s <= e))]
#[invariant(::Verbatim => intrinsic_span.is_none_or(|(s, e)| s <= e))]
#[invariant(::Elided => !rendered_phonemes.is_empty())]
#[invariant(::Error => intrinsic_span.is_some_and(|(s, e)| s <= e))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ProvenanceLeafKind {
    Word {
        constructor: &'static str,
        phonemes: String,
        intrinsic_span: Option<(usize, usize)>,
    },
    Verbatim {
        text: String,
        intrinsic_span: Option<(usize, usize)>,
    },
    Elided {
        cmavo: Cmavo,
        rendered_phonemes: String,
    },
    Error {
        error_index: usize,
        origin: ProvenanceErrorOrigin,
        text: String,
        intrinsic_span: Option<(usize, usize)>,
    },
}

/// One leaf occurrence record in [`TreeProvenanceTable`].
#[invariant(id.raw.get() > 0)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProvenanceLeafRecord {
    pub id: ProvenanceLeafId,
    pub enclosing_slot: ProvenanceSlot,
    pub kind: ProvenanceLeafKind,
}

/// Arena storing node, entry-collapse, and leaf provenance for one rendered tree.
#[invariant(nodes.len() < u32::MAX as usize && items.len() < u32::MAX as usize && leaves.len() < u32::MAX as usize)]
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct TreeProvenanceTable {
    pub nodes: Vec<ProvenanceNodeRecord>,
    pub items: Vec<ProvenanceItemRecord>,
    pub leaves: Vec<ProvenanceLeafRecord>,
}

impl TreeProvenanceTable {
    #[cfg(any(test, feature = "fixture-test-support"))]
    #[requires(true)]
    #[ensures(ret.nodes.is_empty() && ret.items.is_empty() && ret.leaves.is_empty())]
    pub fn new() -> Self {
        new!(TreeProvenanceTable {
            nodes: Vec::new(),
            items: Vec::new(),
            leaves: Vec::new(),
        })
    }

    #[requires(parent.is_some() == enclosing_slot.is_some())]
    #[requires(self.nodes.len() + 1 < u32::MAX as usize)]
    #[ensures(self.nodes.len() == old(self.nodes.len()) + 1)]
    pub fn push_node(
        &mut self,
        parent: Option<ProvenanceNodeId>,
        enclosing_slot: Option<ProvenanceSlot>,
        kind: ProvenanceNodeKind,
    ) -> ProvenanceNodeId {
        let id = ProvenanceNodeId::from_index(self.nodes.len());
        let mut data = std::mem::take(self).into_data();
        data.nodes.push(new!(ProvenanceNodeRecord {
            id,
            parent,
            enclosing_slot,
            kind,
        }));
        *self = Self::from_data(data);
        id
    }

    #[requires(self.items.len() + 1 < u32::MAX as usize)]
    #[ensures(self.items.len() == old(self.items.len()) + 1)]
    pub fn push_item(&mut self, slot: ProvenanceSlot) -> ProvenanceItemId {
        let id = ProvenanceItemId::from_index(self.items.len());
        let mut data = std::mem::take(self).into_data();
        data.items.push(new!(ProvenanceItemRecord {
            id,
            steps: vec![slot],
        }));
        *self = Self::from_data(data);
        id
    }

    #[requires(!steps.is_empty())]
    #[requires(self.items.len() + 1 < u32::MAX as usize)]
    #[ensures(self.items.len() == old(self.items.len()) + 1)]
    pub fn push_item_steps(&mut self, steps: Vec<ProvenanceSlot>) -> ProvenanceItemId {
        let id = ProvenanceItemId::from_index(self.items.len());
        let mut data = std::mem::take(self).into_data();
        data.items.push(new!(ProvenanceItemRecord { id, steps }));
        *self = Self::from_data(data);
        id
    }

    #[requires(self.items.len() + 1 < u32::MAX as usize)]
    #[ensures(true)]
    pub fn merge_collapsed_items(
        &mut self,
        outer: Option<ProvenanceItemId>,
        inner: Option<ProvenanceItemId>,
    ) -> Option<ProvenanceItemId> {
        match (outer, inner) {
            (Some(outer_id), Some(inner_id)) => {
                let mut steps = self.item(outer_id).steps.clone();
                steps.extend(self.item(inner_id).steps.iter().copied());
                Some(self.push_item_steps(steps))
            }
            (Some(id), None) | (None, Some(id)) => Some(id),
            (None, None) => None,
        }
    }

    #[requires(self.leaves.len() + 1 < u32::MAX as usize)]
    #[ensures(self.leaves.len() == old(self.leaves.len()) + 1)]
    pub fn push_leaf(
        &mut self,
        enclosing_slot: ProvenanceSlot,
        kind: ProvenanceLeafKind,
    ) -> ProvenanceLeafId {
        let id = ProvenanceLeafId::from_index(self.leaves.len());
        let mut data = std::mem::take(self).into_data();
        data.leaves.push(new!(ProvenanceLeafRecord {
            id,
            enclosing_slot,
            kind,
        }));
        *self = Self::from_data(data);
        id
    }

    #[cfg(any(test, feature = "fixture-test-support"))]
    #[requires(id.index() < self.nodes.len())]
    #[ensures(ret.id == id)]
    pub fn node(&self, id: ProvenanceNodeId) -> &ProvenanceNodeRecord {
        &self.nodes[id.index()]
    }

    #[requires(id.index() < self.items.len())]
    #[ensures(ret.id == id)]
    pub fn item(&self, id: ProvenanceItemId) -> &ProvenanceItemRecord {
        &self.items[id.index()]
    }

    #[cfg(any(test, feature = "fixture-test-support"))]
    #[requires(id.index() < self.leaves.len())]
    #[ensures(ret.id == id)]
    pub fn leaf(&self, id: ProvenanceLeafId) -> &ProvenanceLeafRecord {
        &self.leaves[id.index()]
    }
}

/// Leaf category observed at [`super::TreeRenderer`] emission time.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum WriterLeafRole {
    NormalWord,
    ElidedWord,
    Verbatim,
    Error,
}

/// Event observed directly at the final text writer in the exact call that writes bytes.
#[invariant(::EnterNode => !constructor.is_empty() && span.is_none_or(|(s, e)| s <= e))]
#[invariant(::ExitNode => end_byte >= start_byte)]
#[invariant(::EnterEntry => label.is_none_or(|name| !name.is_empty()) && *depth < (u32::MAX as usize))]
#[invariant(::ExitEntry => end_byte >= start_byte)]
#[invariant(::EnterCollection => *depth < (u32::MAX as usize))]
#[invariant(::ExitCollection => end_byte >= start_byte)]
#[invariant(::Leaf => !constructor.is_empty() && end_byte > start_byte && span.is_none_or(|(s, e)| s <= e))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum WriterTraceEvent {
    EnterNode {
        byte_offset: usize,
        depth: usize,
        constructor: &'static str,
        span: Option<(usize, usize)>,
        provenance_node: Option<ProvenanceNodeId>,
    },
    ExitNode {
        start_byte: usize,
        end_byte: usize,
        depth: usize,
    },
    EnterEntry {
        byte_offset: usize,
        depth: usize,
        label: Option<&'static str>,
        provenance_item: Option<ProvenanceItemId>,
    },
    ExitEntry {
        start_byte: usize,
        end_byte: usize,
        depth: usize,
    },
    EnterCollection {
        byte_offset: usize,
        depth: usize,
    },
    ExitCollection {
        start_byte: usize,
        end_byte: usize,
        depth: usize,
    },
    Leaf {
        start_byte: usize,
        end_byte: usize,
        depth: usize,
        role: WriterLeafRole,
        constructor: &'static str,
        spelling: String,
        span: Option<(usize, usize)>,
        provenance_leaf: Option<ProvenanceLeafId>,
    },
}
