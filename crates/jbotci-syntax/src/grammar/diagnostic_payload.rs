use std::{
    cell::RefCell,
    fmt,
    hash::{Hash, Hasher},
    rc::{Rc, Weak},
    sync::Arc,
};

#[allow(unused_imports)]
use bityzba::{ensures, expensive_ensures, expensive_requires, invariant, new, requires};
use rustc_hash::FxHashMap;

use crate::{
    SyntaxConstructContext, SyntaxExpectationReason, SyntaxExpectationReasonData,
    SyntaxExpectedToken, SyntaxExpectedTokenData,
};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GroupId(usize);

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct GroupSequenceId(usize);

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ContextPathId(usize);

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ContextPathSetId(usize);

#[invariant(!tokens.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct ExpectedTokenGroup {
    pub(super) tokens: Arc<[SyntaxExpectedToken]>,
    pub(super) reason: Option<SyntaxExpectationReason>,
}

impl ExpectedTokenGroup {
    #[requires(!tokens.is_empty())]
    #[ensures(!ret.tokens.is_empty())]
    pub(super) fn new(tokens: Arc<[SyntaxExpectedToken]>) -> Self {
        new!(ExpectedTokenGroup {
            tokens,
            reason: None,
        })
    }

    #[requires(!tokens.is_empty())]
    #[ensures(!ret.tokens.is_empty())]
    pub(super) fn from_vec(tokens: Vec<SyntaxExpectedToken>) -> Self {
        Self::new(Arc::from(tokens))
    }

    #[requires(!tokens.is_empty())]
    #[ensures(!ret.tokens.is_empty())]
    pub(super) fn with_optional_reason(
        tokens: Arc<[SyntaxExpectedToken]>,
        reason: Option<SyntaxExpectationReason>,
    ) -> Self {
        new!(ExpectedTokenGroup { tokens, reason })
    }
}

#[invariant(true)]
#[derive(Debug)]
struct ContextPathNode {
    previous: Option<ContextPathId>,
    innermost: ContextPathId,
    context: SyntaxConstructContext,
}

#[invariant(true)]
#[derive(Debug)]
struct PayloadInterner {
    groups: Vec<ExpectedTokenGroup>,
    group_ids: FxHashMap<ExpectedTokenGroup, GroupId>,
    group_sequences: Vec<Rc<[GroupId]>>,
    group_sequence_ids: FxHashMap<Vec<GroupId>, GroupSequenceId>,
    context_paths: Vec<Option<ContextPathNode>>,
    context_path_ids: FxHashMap<(Option<ContextPathId>, SyntaxConstructContext), ContextPathId>,
    context_path_sets: Vec<Rc<[ContextPathId]>>,
    context_path_set_ids: FxHashMap<Vec<ContextPathId>, ContextPathSetId>,
}

impl Default for PayloadInterner {
    #[requires(true)]
    #[ensures(ret.context_paths.len() == 1 && ret.context_path_sets.len() == 1 && ret.group_sequences.len() == 1)]
    fn default() -> Self {
        Self {
            groups: Vec::new(),
            group_ids: FxHashMap::default(),
            group_sequences: vec![Rc::from(Vec::<GroupId>::new())],
            group_sequence_ids: [(Vec::new(), GroupSequenceId(0))].into_iter().collect(),
            context_paths: vec![None],
            context_path_ids: FxHashMap::default(),
            context_path_sets: vec![Rc::from(Vec::<ContextPathId>::new())],
            context_path_set_ids: [(Vec::new(), ContextPathSetId(0))].into_iter().collect(),
        }
    }
}

impl PayloadInterner {
    #[requires(true)]
    #[ensures(ret.0 < self.groups.len())]
    fn intern_group(&mut self, group: ExpectedTokenGroup) -> GroupId {
        if let Some(id) = self.group_ids.get(&group) {
            return *id;
        }
        let id = GroupId(self.groups.len());
        self.groups.push(group.clone());
        self.group_ids.insert(group, id);
        id
    }

    #[requires(true)]
    #[ensures(ret.0 < self.group_sequences.len())]
    fn intern_group_sequence(&mut self, groups: Vec<GroupId>) -> GroupSequenceId {
        if let Some(id) = self.group_sequence_ids.get(&groups) {
            return *id;
        }
        let id = GroupSequenceId(self.group_sequences.len());
        self.group_sequence_ids.insert(groups.clone(), id);
        self.group_sequences.push(Rc::from(groups));
        id
    }

    #[requires(previous.is_none_or(|previous| previous.0 < self.context_paths.len()))]
    #[ensures(ret.0 < self.context_paths.len())]
    fn intern_context_path(
        &mut self,
        previous: Option<ContextPathId>,
        context: SyntaxConstructContext,
    ) -> ContextPathId {
        let key = (previous, context);
        if let Some(id) = self.context_path_ids.get(&key) {
            return *id;
        }
        let id = ContextPathId(self.context_paths.len());
        let innermost = match key.0 {
            Some(previous) if previous != ContextPathId(0) => {
                self.context_paths[previous.0]
                    .as_ref()
                    .expect("an interned path has an innermost segment")
                    .innermost
            }
            _ => id,
        };
        self.context_paths.push(Some(ContextPathNode {
            previous: key.0,
            innermost,
            context: key.1.clone(),
        }));
        self.context_path_ids.insert(key, id);
        id
    }

    #[expensive_requires(paths.iter().all(|path| path.0 < self.context_paths.len()))]
    #[ensures(ret.0 < self.context_path_sets.len())]
    fn intern_context_path_set(&mut self, paths: Vec<ContextPathId>) -> ContextPathSetId {
        if let Some(id) = self.context_path_set_ids.get(&paths) {
            return *id;
        }
        let id = ContextPathSetId(self.context_path_sets.len());
        self.context_path_set_ids.insert(paths.clone(), id);
        self.context_path_sets.push(Rc::from(paths));
        id
    }

    #[requires(true)]
    #[ensures(true)]
    fn group_sequence(&self, id: GroupSequenceId) -> Rc<[GroupId]> {
        Rc::clone(&self.group_sequences[id.0])
    }

    #[requires(true)]
    #[ensures(true)]
    fn context_path_set(&self, id: ContextPathSetId) -> Rc<[ContextPathId]> {
        Rc::clone(&self.context_path_sets[id.0])
    }

    #[requires(true)]
    #[ensures(true)]
    fn append_context_to_path(
        &mut self,
        path: ContextPathId,
        context: &SyntaxConstructContext,
    ) -> ContextPathId {
        self.intern_context_path(Some(path), context.clone())
    }

    #[requires(path.0 < self.context_paths.len())]
    #[ensures(true)]
    fn materialize_context_path(&self, path: ContextPathId) -> Vec<SyntaxConstructContext> {
        let mut contexts = Vec::new();
        let mut current = Some(path);
        while let Some(id) = current {
            let Some(node) = &self.context_paths[id.0] else {
                break;
            };
            contexts.push(node.context.clone());
            current = node.previous;
        }
        contexts.reverse();
        contexts
    }
}

/// One generation of interned payloads on this thread.
///
/// Every live payload holds its generation, so the interner and every id in it
/// live exactly as long as the last payload that uses them. The interner then
/// drops with the generation and frees every byte that the parse interned. A
/// thread therefore keeps no interned bytes once its parse results are gone.
/// The server relies on this: it charges each allocation to the request that
/// made it, and a finished request must own no live bytes (#1335).
#[invariant(true)]
#[derive(Debug)]
struct PayloadGeneration {
    interner: RefCell<PayloadInterner>,
}

impl Drop for PayloadGeneration {
    /// Clear this thread's weak reference to the generation. A weak reference
    /// keeps the `Rc` allocation itself alive after its value drops, so a
    /// stale reference keeps that allocation after the last payload drops.
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        // `try_with`: a generation can drop while the thread is exiting, after
        // the thread-local slot is gone. Nothing is left to clear then.
        let _ = PAYLOAD_GENERATION.try_with(|slot| {
            let mut slot = slot.borrow_mut();
            if std::ptr::eq(slot.as_ptr(), self) {
                *slot = Weak::new();
            }
        });
    }
}

thread_local! {
    /// The live generation of this thread, if any payload holds one. The weak
    /// reference does not keep the generation alive, and the generation clears
    /// it when it drops.
    static PAYLOAD_GENERATION: RefCell<Weak<PayloadGeneration>> =
        const { RefCell::new(Weak::new()) };
}

/// The live generation of this thread, or a new one when no payload is live.
/// Payloads are not `Send`, so all live payloads of a thread share one
/// generation, and their ids index the same interner.
#[requires(true)]
#[ensures(PAYLOAD_GENERATION.with_borrow(|weak| weak.upgrade().is_some_and(|live| Rc::ptr_eq(&live, &ret))))]
fn payload_generation() -> Rc<PayloadGeneration> {
    PAYLOAD_GENERATION.with_borrow_mut(|weak| {
        weak.upgrade().unwrap_or_else(|| {
            let generation = Rc::new(PayloadGeneration {
                interner: RefCell::new(PayloadInterner::default()),
            });
            *weak = Rc::downgrade(&generation);
            generation
        })
    })
}

#[invariant(true)]
#[derive(Clone)]
pub(super) struct ExpectationGroups {
    id: GroupSequenceId,
    generation: Rc<PayloadGeneration>,
}

impl fmt::Debug for ExpectationGroups {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let groups = self.to_vec();
        let values = (!groups.is_empty()).then_some(groups);
        formatter
            .debug_struct("SharedVec")
            .field("values", &values)
            .finish()
    }
}

impl PartialEq for ExpectationGroups {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for ExpectationGroups {}

impl Hash for ExpectationGroups {
    #[requires(true)]
    #[ensures(true)]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl ExpectationGroups {
    /// Read the interner that this value's id indexes.
    #[requires(true)]
    #[ensures(true)]
    fn with_interner<R>(&self, read: impl FnOnce(&PayloadInterner) -> R) -> R {
        read(&self.generation.interner.borrow())
    }

    #[requires(true)]
    #[ensures(ret.is_empty())]
    pub(super) fn empty() -> Self {
        Self {
            id: GroupSequenceId(0),
            generation: payload_generation(),
        }
    }

    #[expensive_requires(groups.iter().all(|group| !group.tokens.is_empty()))]
    #[ensures(ret.len() == old(groups.len()))]
    pub(super) fn from_vec(groups: Vec<ExpectedTokenGroup>) -> Self {
        if groups.is_empty() {
            return Self::empty();
        }
        let generation = payload_generation();
        let id = {
            let mut interner = generation.interner.borrow_mut();
            let groups = groups
                .into_iter()
                .map(|group| interner.intern_group(group))
                .collect();
            interner.intern_group_sequence(groups)
        };
        Self { id, generation }
    }

    #[requires(true)]
    #[ensures(ret == self.interned_len())]
    pub(super) fn len(&self) -> usize {
        self.interned_len()
    }

    #[requires(true)]
    #[ensures(true)]
    fn interned_len(&self) -> usize {
        self.with_interner(|interner| interner.group_sequence(self.id).len())
    }

    #[requires(true)]
    #[ensures(ret == (self.len() == 0))]
    pub(super) fn is_empty(&self) -> bool {
        self.interned_len() == 0
    }

    #[requires(true)]
    #[expensive_ensures(ret.iter().all(|group| !group.tokens.is_empty()))]
    pub(super) fn to_vec(&self) -> Vec<ExpectedTokenGroup> {
        #[cfg(any(test, feature = "parser_work_counters"))]
        super::note_recovery_materialization(self.len(), 0);
        self.with_interner(|interner| {
            interner
                .group_sequence(self.id)
                .iter()
                .map(|id| interner.groups[id.0].clone())
                .collect()
        })
    }

    #[requires(!group.tokens.is_empty())]
    #[ensures(self.len() == old(self.len()) + 1)]
    pub(super) fn push(&mut self, group: ExpectedTokenGroup) {
        let interner = &mut *self.generation.interner.borrow_mut();
        let mut groups = interner.group_sequence(self.id).to_vec();
        groups.push(interner.intern_group(group));
        self.id = interner.intern_group_sequence(groups);
    }

    #[requires(!construct.is_empty())]
    #[ensures(self.len() == old(self.len()))]
    pub(super) fn label_with(&mut self, construct: &str) {
        let interner = &mut *self.generation.interner.borrow_mut();
        let groups = interner
            .group_sequence(self.id)
            .iter()
            .map(|id| {
                #[cfg(any(test, feature = "parser_work_counters"))]
                super::note_trial_payload_group_clone();
                let group = interner.groups[id.0].clone();
                if group.reason.is_some() {
                    *id
                } else {
                    interner.intern_group(group.with_data(bityzba::data! {
                        reason: Some(start_nested_reason(construct)),
                    }))
                }
            })
            .collect();
        self.id = interner.intern_group_sequence(groups);
    }

    #[requires(!construct.is_empty())]
    #[ensures(self.len() == old(self.len()))]
    pub(super) fn apply_context(&mut self, construct: &str) {
        let interner = &mut *self.generation.interner.borrow_mut();
        let groups = interner
            .group_sequence(self.id)
            .iter()
            .map(|id| {
                #[cfg(any(test, feature = "parser_work_counters"))]
                super::note_trial_payload_group_clone();
                let group = interner.groups[id.0].clone();
                interner.intern_group(apply_context_to_group(group, construct))
            })
            .collect();
        self.id = interner.intern_group_sequence(groups);
    }

    #[requires(Rc::ptr_eq(&self.generation, &source.generation))]
    #[ensures(true)]
    pub(super) fn append_unique(&mut self, source: Self) {
        let interner = &mut *self.generation.interner.borrow_mut();
        let mut target = interner.group_sequence(self.id).to_vec();
        for id in interner.group_sequence(source.id).iter() {
            if !target.contains(id) {
                target.push(*id);
            }
        }
        self.id = interner.intern_group_sequence(target);
    }
}

impl Default for ExpectationGroups {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    fn default() -> Self {
        Self::empty()
    }
}

#[invariant(true)]
#[derive(Clone)]
pub(super) struct ContextPaths {
    id: ContextPathSetId,
    generation: Rc<PayloadGeneration>,
}

impl fmt::Debug for ContextPaths {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let paths = self.to_vec();
        let values = (!paths.is_empty()).then_some(paths);
        formatter
            .debug_struct("SharedVec")
            .field("values", &values)
            .finish()
    }
}

impl PartialEq for ContextPaths {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        self.id == other.id
    }
}

impl Eq for ContextPaths {}

impl Hash for ContextPaths {
    #[requires(true)]
    #[ensures(true)]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.id.hash(state);
    }
}

impl ContextPaths {
    /// Read the interner that this value's id indexes.
    #[requires(true)]
    #[ensures(true)]
    fn with_interner<R>(&self, read: impl FnOnce(&PayloadInterner) -> R) -> R {
        read(&self.generation.interner.borrow())
    }

    #[requires(true)]
    #[ensures(ret.is_empty())]
    pub(super) fn empty() -> Self {
        Self {
            id: ContextPathSetId(0),
            generation: payload_generation(),
        }
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn from_paths(paths: Vec<Vec<SyntaxConstructContext>>) -> Self {
        let generation = payload_generation();
        let id = {
            let mut interner = generation.interner.borrow_mut();
            let paths = paths
                .into_iter()
                .map(|path| {
                    let mut id = ContextPathId(0);
                    for context in path {
                        id = interner.append_context_to_path(id, &context);
                    }
                    id
                })
                .collect();
            interner.intern_context_path_set(paths)
        };
        Self { id, generation }
    }

    #[requires(true)]
    #[ensures(ret == self.with_interner(|interner| interner.context_path_set(self.id).is_empty()))]
    pub(super) fn is_empty(&self) -> bool {
        self.with_interner(|interner| interner.context_path_set(self.id).is_empty())
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn to_vec(&self) -> Vec<Vec<SyntaxConstructContext>> {
        let paths = self.with_interner(|interner| {
            interner
                .context_path_set(self.id)
                .iter()
                .map(|path| interner.materialize_context_path(*path))
                .collect::<Vec<_>>()
        });
        #[cfg(any(test, feature = "parser_work_counters"))]
        super::note_recovery_materialization(0, paths.iter().map(Vec::len).sum::<usize>());
        paths
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|context| !context.construct.is_empty()))]
    pub(super) fn select_current_context(&self) -> Option<SyntaxConstructContext> {
        self.with_interner(|interner| {
            let paths = interner.context_path_set(self.id);
            #[cfg(test)]
            if std::env::var_os("JBOTCI_DEBUG_RECOVERY").is_some() {
                eprintln!("select current from path set {:?}", paths);
            }
            let Some(selected) = paths
                .first()
                .and_then(|path| innermost_context(interner, *path))
            else {
                return select_outer_common_context(interner, self.id, false);
            };
            if crate::syntax_construct_is_root(&selected.construct) {
                drop(paths);
                return select_outer_common_context(interner, self.id, false);
            }
            if paths.iter().all(|path| {
                innermost_context(interner, *path).is_some_and(|context| context == selected)
            }) {
                return Some(selected.clone());
            }
            drop(paths);
            select_outer_common_context(interner, self.id, false)
        })
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|context| !context.construct.is_empty()))]
    pub(super) fn select_outer_common_context_including_roots(
        &self,
    ) -> Option<SyntaxConstructContext> {
        self.with_interner(|interner| select_outer_common_context(interner, self.id, true))
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn merged_context_names(&self) -> Vec<String> {
        self.with_interner(|interner| {
            let paths = interner.context_path_set(self.id);
            let mut names = Vec::new();
            for path in paths.iter() {
                for id in context_path_ids(interner, *path).into_iter().rev() {
                    let Some(node) = &interner.context_paths[id.0] else {
                        continue;
                    };
                    if !names.contains(&node.context.construct) {
                        names.push(node.context.construct.clone());
                    }
                }
            }
            names
        })
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|construct| !construct.is_empty()))]
    pub(super) fn immediate_child_under_current(
        &self,
        current: &str,
        descendant: &str,
    ) -> Option<String> {
        if current == descendant {
            return None;
        }
        self.with_interner(|interner| {
            immediate_child_from_context_paths(interner, self.id, current, descendant)
        })
        .or_else(|| crate::syntax_immediate_child_under(current, descendant))
        .or_else(|| {
            current
                .starts_with("forethought ")
                .then(|| crate::syntax_construct_parent(current))
                .flatten()
                .and_then(|parent| crate::syntax_immediate_child_under(parent, descendant))
        })
    }

    #[requires(true)]
    #[ensures(ret.len() <= limit)]
    pub(super) fn select_report_contexts(&self, limit: usize) -> Vec<SyntaxConstructContext> {
        if limit == 0 || self.is_empty() {
            return Vec::new();
        }
        self.with_interner(|interner| {
            if let Some(current) = self.select_current_context()
                && let Some(path) = report_path_from_current_context(interner, self.id, &current)
            {
                return normalize_report_contexts(path, limit);
            }
            let prefix_len = common_innermost_prefix_len(interner, self.id);
            let selected = if prefix_len > 0 {
                let paths = interner.context_path_set(self.id);
                materialize_context_prefix(interner, paths[0], prefix_len)
            } else {
                let (path, suffix_len) =
                    common_outer_suffix(interner, self.id).unwrap_or((ContextPathId(0), 0));
                materialize_context_suffix(interner, path, suffix_len)
            };
            normalize_report_contexts(selected, limit)
        })
    }

    #[requires(!context.construct.is_empty())]
    #[ensures(true)]
    pub(super) fn push_context(&mut self, context: SyntaxConstructContext) {
        let interner = &mut *self.generation.interner.borrow_mut();
        let mut paths = interner.context_path_set(self.id).to_vec();
        if paths.is_empty() {
            paths.push(ContextPathId(0));
        }
        for path in &mut paths {
            *path = interner.append_context_to_path(*path, &context);
        }
        self.id = interner.intern_context_path_set(paths);
    }

    #[requires(Rc::ptr_eq(&self.generation, &source.generation))]
    #[ensures(true)]
    pub(super) fn append_unique(&mut self, source: Self) {
        let interner = &mut *self.generation.interner.borrow_mut();
        let source = interner.context_path_set(source.id);
        let mut target = interner.context_path_set(self.id).to_vec();
        if source.is_empty() {
            if !target.is_empty() && !target.contains(&ContextPathId(0)) {
                target.push(ContextPathId(0));
            }
        } else {
            if target.is_empty() {
                target.push(ContextPathId(0));
            }
            for path in source.iter() {
                if !target.contains(path) {
                    target.push(*path);
                }
            }
        }
        self.id = interner.intern_context_path_set(target);
    }
}

impl Default for ContextPaths {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    fn default() -> Self {
        Self::empty()
    }
}

#[requires(path.0 < interner.context_paths.len())]
#[ensures(true)]
fn innermost_path_id(interner: &PayloadInterner, path: ContextPathId) -> ContextPathId {
    interner.context_paths[path.0]
        .as_ref()
        .map_or(ContextPathId(0), |node| node.innermost)
}

#[requires(path.0 < interner.context_paths.len())]
#[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
fn innermost_context(
    interner: &PayloadInterner,
    path: ContextPathId,
) -> Option<&SyntaxConstructContext> {
    interner.context_paths[innermost_path_id(interner, path).0]
        .as_ref()
        .map(|node| &node.context)
}

#[requires(path.0 < interner.context_paths.len())]
#[expensive_ensures(ret.len() == context_path_len(interner, path))]
fn context_path_ids(interner: &PayloadInterner, path: ContextPathId) -> Vec<ContextPathId> {
    let mut ids = Vec::new();
    let mut current = Some(path);
    while let Some(id) = current {
        if id == ContextPathId(0) {
            break;
        }
        ids.push(id);
        current = interner.context_paths[id.0]
            .as_ref()
            .and_then(|node| node.previous);
    }
    ids
}

#[requires(true)]
#[expensive_ensures(ret <= interner.context_path_set(id).iter().map(|path| context_path_len(interner, *path)).min().unwrap_or(0))]
fn common_innermost_prefix_len(interner: &PayloadInterner, id: ContextPathSetId) -> usize {
    let paths = interner.context_path_set(id);
    if paths.is_empty() {
        return 0;
    }
    let paths = paths
        .iter()
        .map(|path| context_path_ids(interner, *path))
        .collect::<Vec<_>>();
    let shortest_path_len = paths.iter().map(Vec::len).min().unwrap_or(0);
    let mut len = 0;
    for index in 0..shortest_path_len {
        let candidate = &paths[0][paths[0].len() - 1 - index];
        if paths
            .iter()
            .all(|path| path.get(path.len() - 1 - index) == Some(candidate))
        {
            len += 1;
        } else {
            break;
        }
    }
    len
}

#[requires(path.0 < interner.context_paths.len())]
#[ensures(path != ContextPathId(0) -> ret > 0)]
fn context_path_len(interner: &PayloadInterner, path: ContextPathId) -> usize {
    let mut len = 0;
    let mut current = Some(path);
    while let Some(id) = current {
        let Some(node) = &interner.context_paths[id.0] else {
            break;
        };
        len += 1;
        current = node.previous;
    }
    len
}

#[requires(true)]
#[ensures(true)]
fn common_outer_suffix(
    interner: &PayloadInterner,
    id: ContextPathSetId,
) -> Option<(ContextPathId, usize)> {
    let paths = interner.context_path_set(id);
    if paths.is_empty() {
        return None;
    }
    let mut current = paths.to_vec();
    let mut common = None;
    let mut common_len = 0;
    let mut depth = 0;
    loop {
        let first = current[0];
        let first_context = interner.context_paths[first.0]
            .as_ref()
            .map(|node| &node.context);
        if first == ContextPathId(0)
            || !current.iter().all(|path| {
                interner.context_paths[path.0]
                    .as_ref()
                    .is_some_and(|node| Some(&node.context) == first_context)
            })
        {
            break;
        }
        common = Some(paths[0]);
        common_len = depth + 1;
        #[cfg(test)]
        if std::env::var_os("JBOTCI_DEBUG_RECOVERY").is_some() {
            let constructs = current
                .iter()
                .map(|path| {
                    interner.context_paths[path.0]
                        .as_ref()
                        .map(|node| node.context.construct.as_str())
                })
                .collect::<Vec<_>>();
            eprintln!("suffix depth {depth}: {constructs:?}, common {common:?}/{common_len}");
        }
        if current.contains(&ContextPathId(0)) {
            break;
        }
        for path in &mut current {
            *path = interner.context_paths[path.0]
                .as_ref()
                .and_then(|node| node.previous)
                .expect("a nonempty context path has a previous segment");
        }
        depth += 1;
    }
    #[cfg(test)]
    if std::env::var_os("JBOTCI_DEBUG_RECOVERY").is_some() {
        eprintln!("common suffix result {common:?}, length {common_len}");
    }
    common.map(|path| (path, common_len))
}

#[expensive_requires(suffix_len <= context_path_len(interner, path))]
#[ensures(ret.len() == suffix_len)]
fn materialize_context_suffix(
    interner: &PayloadInterner,
    path: ContextPathId,
    suffix_len: usize,
) -> Vec<SyntaxConstructContext> {
    let path_len = context_path_len(interner, path);
    interner
        .materialize_context_path(path)
        .into_iter()
        .skip(path_len - suffix_len)
        .collect()
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
fn context_at_inner_offset(
    interner: &PayloadInterner,
    path: ContextPathId,
    offset: usize,
) -> Option<&SyntaxConstructContext> {
    let path_len = context_path_len(interner, path);
    if offset >= path_len {
        return None;
    }
    let mut current = Some(path);
    for _ in 0..(path_len - 1 - offset) {
        current = current
            .and_then(|id| interner.context_paths[id.0].as_ref())
            .and_then(|node| node.previous);
    }
    current
        .and_then(|id| interner.context_paths[id.0].as_ref())
        .map(|node| &node.context)
}

#[requires(true)]
#[ensures(ret.len() <= limit)]
pub(super) fn normalize_report_contexts(
    contexts: Vec<SyntaxConstructContext>,
    limit: usize,
) -> Vec<SyntaxConstructContext> {
    contexts
        .into_iter()
        .filter(|context| !crate::syntax_construct_is_root(&context.construct))
        .fold(Vec::new(), |mut contexts, context| {
            if !contexts.contains(&context) && contexts.len() < limit {
                contexts.push(context);
            }
            contexts
        })
}

#[requires(true)]
#[ensures(true)]
fn report_path_from_current_context(
    interner: &PayloadInterner,
    id: ContextPathSetId,
    current_context: &SyntaxConstructContext,
) -> Option<Vec<SyntaxConstructContext>> {
    let paths = interner.context_path_set(id);
    let mut selected = None::<(usize, ContextPathId)>;
    for path in paths.iter() {
        let found = find_context_in_path(interner, *path, current_context, false)
            .or_else(|| find_context_in_path(interner, *path, current_context, true));
        let Some((index, _)) = found else {
            continue;
        };
        let suffix_len = context_path_len(interner, *path) - index;
        if selected
            .as_ref()
            .is_none_or(|(previous_len, _)| suffix_len > *previous_len)
        {
            selected = Some((suffix_len, *path));
        }
    }
    selected.map(|(suffix_len, path)| materialize_context_suffix(interner, path, suffix_len))
}

#[requires(true)]
#[expensive_ensures(ret.is_none_or(|(index, path)| index < context_path_len(interner, path) && interner.context_paths[path.0].as_ref().is_some_and(|node| if construct_only { node.context.construct == current_context.construct } else { node.context == *current_context })))]
fn find_context_in_path(
    interner: &PayloadInterner,
    path: ContextPathId,
    current_context: &SyntaxConstructContext,
    construct_only: bool,
) -> Option<(usize, ContextPathId)> {
    for (index, id) in context_path_ids(interner, path)
        .into_iter()
        .rev()
        .enumerate()
    {
        let Some(node) = &interner.context_paths[id.0] else {
            continue;
        };
        let matches = if construct_only {
            node.context.construct == current_context.construct
        } else {
            node.context == *current_context
        };
        if matches {
            return Some((index, id));
        }
    }
    None
}

#[expensive_requires(prefix_len <= context_path_len(interner, path))]
#[ensures(ret.len() == prefix_len)]
fn materialize_context_prefix(
    interner: &PayloadInterner,
    path: ContextPathId,
    prefix_len: usize,
) -> Vec<SyntaxConstructContext> {
    let path_len = context_path_len(interner, path);
    let mut contexts = Vec::with_capacity(prefix_len);
    let mut current = Some(path);
    for _ in 0..(path_len - prefix_len) {
        current = current
            .and_then(|id| interner.context_paths[id.0].as_ref())
            .and_then(|node| node.previous);
    }
    while let Some(id) = current {
        if contexts.len() == prefix_len {
            break;
        }
        let Some(node) = &interner.context_paths[id.0] else {
            break;
        };
        contexts.push(node.context.clone());
        current = node.previous;
    }
    contexts.reverse();
    contexts
}

#[requires(true)]
#[ensures(ret.iter().all(|context| !context.construct.is_empty()))]
fn select_outer_common_context(
    interner: &PayloadInterner,
    id: ContextPathSetId,
    include_roots: bool,
) -> Option<SyntaxConstructContext> {
    let (path, suffix_len) = common_outer_suffix(interner, id)?;
    let path_len = context_path_len(interner, path);
    #[cfg(test)]
    if std::env::var_os("JBOTCI_DEBUG_RECOVERY").is_some() {
        eprintln!("outer suffix {path:?}, length {suffix_len}, full length {path_len}");
    }
    context_at_inner_offset(interner, path, path_len - suffix_len)
        .cloned()
        .filter(|context| include_roots || !crate::syntax_construct_is_root(&context.construct))
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|construct| !construct.is_empty()))]
fn immediate_child_from_context_paths(
    interner: &PayloadInterner,
    id: ContextPathSetId,
    current: &str,
    descendant: &str,
) -> Option<String> {
    let paths = interner.context_path_set(id);
    for path in paths.iter() {
        let mut current_index = None;
        let mut descendant_index = None;
        let mut outer_construct = None;
        let mut previous_construct = None;
        for (index, path_id) in context_path_ids(interner, *path)
            .into_iter()
            .rev()
            .enumerate()
        {
            let Some(node) = &interner.context_paths[path_id.0] else {
                continue;
            };
            if current_index.is_none() && node.context.construct == current {
                current_index = Some(index);
                outer_construct = previous_construct.clone();
            }
            if descendant_index.is_none() && node.context.construct == descendant {
                descendant_index = Some(index);
            }
            previous_construct = Some(node.context.construct.clone());
        }
        if let (Some(current_index), Some(descendant_index)) = (current_index, descendant_index)
            && descendant_index < current_index
            && current_index > 0
        {
            return outer_construct;
        }
    }
    None
}

#[requires(!construct.is_empty())]
#[ensures(!ret.construct().is_empty())]
fn start_nested_reason(construct: &str) -> SyntaxExpectationReason {
    new!(SyntaxExpectationReason::StartNested {
        construct: construct.to_owned(),
    })
}

#[requires(!context.is_empty())]
#[ensures(!ret.tokens.is_empty())]
fn apply_context_to_group(mut group: ExpectedTokenGroup, context: &str) -> ExpectedTokenGroup {
    let reason = match &group.reason {
        Some(reason) => match reason.as_data() {
            bityzba::data!(SyntaxExpectationReason::EndThenStart { starts, ends })
                if !ends.iter().any(|end| end == context) =>
            {
                let mut ends = ends.clone();
                ends.push(context.to_owned());
                Some(new!(SyntaxExpectationReason::EndThenStart {
                    starts: starts.clone(),
                    ends,
                }))
            }
            _ => None,
        },
        None if group.tokens.iter().any(is_end_of_input_token) => {
            Some(new!(SyntaxExpectationReason::EndThenStart {
                starts: "end of input".to_owned(),
                ends: vec![context.to_owned()],
            }))
        }
        None => Some(new!(SyntaxExpectationReason::ContinueCurrent {
            construct: context.to_owned(),
        })),
    };
    if let Some(reason) = reason {
        group = group.with_data(bityzba::data! {
            reason: Some(reason),
        });
    }
    group
}

#[requires(true)]
#[ensures(true)]
fn is_end_of_input_token(token: &SyntaxExpectedToken) -> bool {
    matches!(
        token.as_data(),
        bityzba::data!(SyntaxExpectedToken::EndOfInput)
    )
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    use super::*;

    #[requires(!text.is_empty())]
    #[ensures(true)]
    fn group(text: &str) -> ExpectedTokenGroup {
        ExpectedTokenGroup::from_vec(vec![new!(SyntaxExpectedToken::Named(text.to_owned()))])
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn equal_group_sequences_have_equal_ids_and_keep_first_order() {
        let a = || ExpectationGroups::from_vec(vec![group("lo")]);
        let b = || ExpectationGroups::from_vec(vec![group("broda")]);
        let mut left = a();
        left.append_unique(b());
        left.append_unique(b());
        let mut right = a();
        right.append_unique(b());

        assert_eq!(left, right);
        assert_eq!(left.len(), 2);
        assert_eq!(
            left.to_vec()[0].tokens[0],
            new!(SyntaxExpectedToken::Named("lo".to_owned()))
        );
        assert_eq!(
            left.to_vec()[1].tokens[0],
            new!(SyntaxExpectedToken::Named("broda".to_owned()))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn context_identity_retains_span_and_path_order() {
        let context = |construct: &str, start| {
            SyntaxConstructContext::new(construct.to_owned(), start, start + 1)
        };
        let mut first = ContextPaths::empty();
        first.push_context(context("sumti", 0));
        first.push_context(context("text", 0));
        let mut second = ContextPaths::empty();
        second.push_context(context("sumti", 0));
        second.push_context(context("text", 0));
        let mut different_span = ContextPaths::empty();
        different_span.push_context(context("sumti", 1));
        different_span.push_context(context("text", 0));

        assert_eq!(first, second);
        assert_ne!(first, different_span);
        assert_eq!(
            first.to_vec()[0]
                .iter()
                .map(|context| context.construct.as_str())
                .collect::<Vec<_>>(),
            ["sumti", "text"]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn merged_empty_payloads_keep_their_canonical_identity() {
        let mut groups = ExpectationGroups::empty();
        groups.append_unique(ExpectationGroups::empty());
        assert_eq!(groups, ExpectationGroups::empty());

        let mut paths = ContextPaths::empty();
        paths.append_unique(ContextPaths::empty());
        assert_eq!(paths, ContextPaths::empty());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mapped_groups_keep_existing_duplicates_and_exact_reasons() {
        let mut groups = ExpectationGroups::from_vec(vec![group("lo"), group("lo")]);
        groups.apply_context("sumti");
        let projected = groups.to_vec();

        assert_eq!(projected.len(), 2);
        assert_eq!(projected[0].reason, projected[1].reason);
        assert!(matches!(
            projected[0]
                .reason
                .as_ref()
                .map(SyntaxExpectationReason::as_data),
            Some(bityzba::data!(SyntaxExpectationReason::ContinueCurrent { construct }))
                if construct == "sumti"
        ));
    }
}

#[cfg(test)]
mod lifetime_tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn interner_drops_with_the_last_live_payload() {
        let groups = ExpectationGroups::from_vec(vec![ExpectedTokenGroup::from_vec(vec![new!(
            SyntaxExpectedToken::Named("lo".to_owned())
        )])]);
        let mut paths = ContextPaths::empty();
        paths.push_context(SyntaxConstructContext::new("sumti".to_owned(), 0, 0));
        assert!(Rc::ptr_eq(&groups.generation, &paths.generation));
        assert!(groups.with_interner(|payloads| !payloads.groups.is_empty()));
        let generation = Rc::downgrade(&groups.generation);
        drop(groups);
        assert!(
            generation.upgrade().is_some(),
            "the paths keep the interner"
        );
        drop(paths);

        assert!(
            generation.upgrade().is_none(),
            "no payload keeps the interner"
        );
        assert!(
            PAYLOAD_GENERATION.with_borrow(|weak| weak.ptr_eq(&Weak::new())),
            "the thread keeps no weak reference that holds the old allocation"
        );
        drop(generation);
        let fresh = ExpectationGroups::empty();
        assert!(fresh.with_interner(|payloads| {
            payloads.groups.is_empty()
                && payloads.group_sequences.len() == 1
                && payloads.context_paths.len() == 1
                && payloads.context_path_sets.len() == 1
        }));
    }
}
