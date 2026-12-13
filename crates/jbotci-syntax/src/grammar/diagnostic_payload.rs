use std::{
    cell::RefCell,
    fmt,
    hash::{Hash, Hasher},
    rc::{Rc, Weak},
    sync::Arc,
};

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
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
    context: SyntaxConstructContext,
}

#[invariant(true)]
#[derive(Debug, Default)]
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

impl PayloadInterner {
    #[requires(true)]
    #[ensures(ret.context_paths.len() == 1 && ret.context_path_sets.len() == 1 && ret.group_sequences.len() == 1)]
    fn with_empty_context_path(mut self) -> Self {
        self.context_paths.push(None);
        self.context_path_sets
            .push(Rc::from(Vec::<ContextPathId>::new()));
        self.group_sequences.push(Rc::from(Vec::<GroupId>::new()));
        self
    }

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
        self.context_paths.push(Some(ContextPathNode {
            previous: key.0,
            context: key.1.clone(),
        }));
        self.context_path_ids.insert(key, id);
        id
    }

    #[requires(paths.iter().all(|path| path.0 < self.context_paths.len()))]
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

thread_local! {
    static PAYLOADS: RefCell<PayloadInterner> = RefCell::new(PayloadInterner::default().with_empty_context_path());
    static PAYLOAD_OWNER: RefCell<Weak<PayloadOwner>> = const { RefCell::new(Weak::new()) };
}

#[invariant(true)]
#[derive(Debug)]
struct PayloadOwner;

impl Drop for PayloadOwner {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        PAYLOADS.with_borrow_mut(|payloads| {
            *payloads = PayloadInterner::default().with_empty_context_path();
        });
    }
}

#[requires(true)]
#[ensures(Rc::strong_count(&ret) > 0)]
fn payload_owner() -> Rc<PayloadOwner> {
    PAYLOAD_OWNER.with_borrow_mut(|weak| {
        weak.upgrade().unwrap_or_else(|| {
            let owner = Rc::new(PayloadOwner);
            *weak = Rc::downgrade(&owner);
            owner
        })
    })
}

#[invariant(true)]
#[derive(Clone)]
pub(super) struct ExpectationGroups {
    id: GroupSequenceId,
    _owner: Rc<PayloadOwner>,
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
    #[requires(true)]
    #[ensures(ret.is_empty())]
    pub(super) fn empty() -> Self {
        Self {
            id: GroupSequenceId(0),
            _owner: payload_owner(),
        }
    }

    #[requires(groups.iter().all(|group| !group.tokens.is_empty()))]
    #[ensures(ret.len() == old(groups.len()))]
    pub(super) fn from_vec(groups: Vec<ExpectedTokenGroup>) -> Self {
        if groups.is_empty() {
            return Self::empty();
        }
        PAYLOADS.with_borrow_mut(|interner| {
            let groups = groups
                .into_iter()
                .map(|group| interner.intern_group(group))
                .collect();
            Self {
                id: interner.intern_group_sequence(groups),
                _owner: payload_owner(),
            }
        })
    }

    #[requires(true)]
    #[ensures(ret == self.interned_len())]
    pub(super) fn len(&self) -> usize {
        self.interned_len()
    }

    #[requires(true)]
    #[ensures(true)]
    fn interned_len(&self) -> usize {
        PAYLOADS.with_borrow(|interner| interner.group_sequence(self.id).len())
    }

    #[requires(true)]
    #[ensures(ret == (self.len() == 0))]
    pub(super) fn is_empty(&self) -> bool {
        self.interned_len() == 0
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|group| !group.tokens.is_empty()))]
    pub(super) fn to_vec(&self) -> Vec<ExpectedTokenGroup> {
        #[cfg(any(test, feature = "parser_work_counters"))]
        super::note_recovery_materialization(self.len(), 0);
        PAYLOADS.with_borrow(|interner| {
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
        PAYLOADS.with_borrow_mut(|interner| {
            let mut groups = interner.group_sequence(self.id).to_vec();
            groups.push(interner.intern_group(group));
            self.id = interner.intern_group_sequence(groups);
        });
    }

    #[requires(!construct.is_empty())]
    #[ensures(self.len() == old(self.len()))]
    pub(super) fn label_with(&mut self, construct: &str) {
        PAYLOADS.with_borrow_mut(|interner| {
            let groups = interner
                .group_sequence(self.id)
                .iter()
                .map(|id| {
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
        });
    }

    #[requires(!construct.is_empty())]
    #[ensures(self.len() == old(self.len()))]
    pub(super) fn apply_context(&mut self, construct: &str) {
        PAYLOADS.with_borrow_mut(|interner| {
            let groups = interner
                .group_sequence(self.id)
                .iter()
                .map(|id| {
                    let group = interner.groups[id.0].clone();
                    interner.intern_group(apply_context_to_group(group, construct))
                })
                .collect();
            self.id = interner.intern_group_sequence(groups);
        });
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn append_unique(&mut self, source: Self) {
        PAYLOADS.with_borrow_mut(|interner| {
            let mut target = interner.group_sequence(self.id).to_vec();
            for id in interner.group_sequence(source.id).iter() {
                if !target.contains(id) {
                    target.push(*id);
                }
            }
            self.id = interner.intern_group_sequence(target);
        });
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
    _owner: Rc<PayloadOwner>,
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
    #[requires(true)]
    #[ensures(ret.is_empty())]
    pub(super) fn empty() -> Self {
        Self {
            id: ContextPathSetId(0),
            _owner: payload_owner(),
        }
    }

    #[requires(true)]
    #[ensures(ret == self.to_vec().is_empty())]
    pub(super) fn is_empty(&self) -> bool {
        self.id == ContextPathSetId(0)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn to_vec(&self) -> Vec<Vec<SyntaxConstructContext>> {
        let paths = PAYLOADS.with_borrow(|interner| {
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
    #[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
    pub(super) fn select_current_context(&self) -> Option<SyntaxConstructContext> {
        PAYLOADS.with_borrow(|interner| {
            let paths = interner.context_path_set(self.id);
            let selected = paths
                .first()
                .and_then(|path| innermost_context(interner, *path))?;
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
    #[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
    pub(super) fn select_outer_common_context_including_roots(
        &self,
    ) -> Option<SyntaxConstructContext> {
        PAYLOADS.with_borrow(|interner| select_outer_common_context(interner, self.id, true))
    }

    #[requires(!context.construct.is_empty())]
    #[ensures(true)]
    pub(super) fn push_context(&mut self, context: SyntaxConstructContext) {
        PAYLOADS.with_borrow_mut(|interner| {
            let mut paths = interner.context_path_set(self.id).to_vec();
            if paths.is_empty() {
                paths.push(ContextPathId(0));
            }
            for path in &mut paths {
                *path = interner.append_context_to_path(*path, &context);
            }
            self.id = interner.intern_context_path_set(paths);
        });
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn append_unique(&mut self, source: Self) {
        PAYLOADS.with_borrow_mut(|interner| {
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
        });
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
#[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
fn innermost_context(
    interner: &PayloadInterner,
    path: ContextPathId,
) -> Option<&SyntaxConstructContext> {
    let mut current = Some(path);
    let mut selected = None;
    while let Some(id) = current {
        let Some(node) = &interner.context_paths[id.0] else {
            break;
        };
        selected = Some(&node.context);
        current = node.previous;
    }
    selected
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
fn select_outer_common_context(
    interner: &PayloadInterner,
    id: ContextPathSetId,
    include_roots: bool,
) -> Option<SyntaxConstructContext> {
    let paths = interner.context_path_set(id);
    let paths = paths
        .iter()
        .map(|path| interner.materialize_context_path(*path))
        .collect::<Vec<_>>();
    let shortest_path_len = paths.iter().map(Vec::len).min()?;
    let mut selected = None;
    for outer_index in 0..shortest_path_len {
        let candidate = &paths[0][paths[0].len() - 1 - outer_index];
        if paths
            .iter()
            .all(|path| path.get(path.len() - 1 - outer_index) == Some(candidate))
        {
            selected = Some(candidate);
        } else {
            break;
        }
    }
    selected
        .cloned()
        .filter(|context| include_roots || !crate::syntax_construct_is_root(&context.construct))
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
    fn interner_resets_after_last_live_payload_drops() {
        let groups = ExpectationGroups::from_vec(vec![ExpectedTokenGroup::from_vec(vec![new!(
            SyntaxExpectedToken::Named("lo".to_owned())
        )])]);
        let mut paths = ContextPaths::empty();
        paths.push_context(SyntaxConstructContext::new("sumti".to_owned(), 0, 0));
        assert!(PAYLOADS.with_borrow(|payloads| payloads.groups.len() > 0));
        drop(groups);
        drop(paths);

        assert!(PAYLOADS.with_borrow(|payloads| {
            payloads.groups.is_empty()
                && payloads.group_sequences.len() == 1
                && payloads.context_paths.len() == 1
                && payloads.context_path_sets.len() == 1
        }));
    }
}
