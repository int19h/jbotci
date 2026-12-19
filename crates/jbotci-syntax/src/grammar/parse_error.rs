#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, invariant, new, requires};
use std::{
    borrow::Cow,
    cell::OnceCell,
    fmt,
    hash::{Hash, Hasher},
    ops::{Deref, DerefMut},
    rc::Rc,
    sync::Arc,
};

use rustc_hash::FxHasher;

use super::diagnostic_payload::{
    ContextPaths, ExpectationGroups, ExpectedTokenGroup, normalize_report_contexts,
};
use super::location::{FailureSite, TokenLocation};
use super::parser_core::{Error, LabelError, MaybeRef, RichPattern, RichReason};
use super::{Span, SyntaxContextFrame, SyntaxRuleFrame, Token};
use crate::{
    SyntaxConstructContext, SyntaxExpectation, SyntaxExpectationReason,
    SyntaxExpectationReasonData, SyntaxExpectedToken, SyntaxExpectedTokenData,
    syntax_construct_depth, syntax_construct_is_descendant_of,
    syntax_construct_is_diagnostic_context, syntax_construct_is_known,
};

type SyntaxRichReason<'tokens> = RichReason<'tokens, Token, Cow<'static, str>>;

/// A copy-on-write vector for non-deduplicable same-position branch bundles.
/// The empty bundle does not allocate. Expectation groups and context paths
/// use the interned persistent representations in `diagnostic_payload`.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub(super) struct SharedVec<T> {
    values: Option<Rc<Vec<T>>>,
}

impl<T> SharedVec<T> {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    fn empty() -> Self {
        Self { values: None }
    }

    #[requires(true)]
    #[ensures(true)]
    fn make_mut(&mut self) -> &mut Vec<T>
    where
        T: Clone,
    {
        Rc::make_mut(self.values.get_or_insert_with(|| Rc::new(Vec::new())))
    }

    #[requires(true)]
    #[ensures(ret.len() == old(self.len()))]
    fn into_vec(self) -> Vec<T>
    where
        T: Clone,
    {
        self.values
            .map(|values| Rc::try_unwrap(values).unwrap_or_else(|values| (*values).clone()))
            .unwrap_or_default()
    }
}

impl<T> Default for SharedVec<T> {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    fn default() -> Self {
        Self::empty()
    }
}

impl<T> Deref for SharedVec<T> {
    type Target = [T];

    #[requires(true)]
    #[ensures(true)]
    fn deref(&self) -> &Self::Target {
        self.values.as_deref().map_or(&[], Vec::as_slice)
    }
}

impl<'a, T> IntoIterator for &'a SharedVec<T> {
    type Item = &'a T;
    type IntoIter = std::slice::Iter<'a, T>;

    #[requires(true)]
    #[ensures(true)]
    fn into_iter(self) -> Self::IntoIter {
        self.iter()
    }
}

impl<'a, T: Clone> IntoIterator for &'a mut SharedVec<T> {
    type Item = &'a mut T;
    type IntoIter = std::slice::IterMut<'a, T>;

    #[requires(true)]
    #[ensures(true)]
    fn into_iter(self) -> Self::IntoIter {
        self.make_mut().iter_mut()
    }
}

/// A persistent stack used to snapshot the parser's active grammar path.
///
/// Parser failures are memoized at many nested rules. Sharing the stack tail
/// keeps each snapshot constant-size instead of copying the complete active
/// path into every failure memo.
#[invariant(true)]
pub(super) struct SharedStack<T> {
    head: Option<Rc<SharedStackNode<T>>>,
    len: usize,
    content_hash: Rc<OnceCell<u64>>,
}

#[invariant(*height > 0)]
#[invariant(parent.as_ref().is_none_or(|parent| parent.height + 1 == *height))]
pub(super) struct SharedStackNode<T> {
    value: T,
    parent: Option<Rc<SharedStackNode<T>>>,
    parent_hash: u64,
    height: usize,
}

impl<T> SharedStackNode<T> {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn value(&self) -> &T {
        &self.value
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn parent(&self) -> Option<&Rc<SharedStackNode<T>>> {
        self.parent.as_ref()
    }

    #[requires(true)]
    #[ensures(ret > 0)]
    pub(super) fn height(&self) -> usize {
        self.height
    }
}

#[invariant(true)]
struct SharedStackIter<'a, T> {
    next: Option<&'a SharedStackNode<T>>,
}

impl<'a, T> SharedStackIter<'a, T> {
    #[requires(true)]
    #[ensures(true)]
    fn new(stack: &'a SharedStack<T>) -> Self {
        Self {
            next: stack.head.as_deref(),
        }
    }
}

#[invariant(self.head.is_some() == (self.len > 0))]
impl<T> SharedStack<T> {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    pub(super) fn empty() -> Self {
        Self {
            head: None,
            len: 0,
            content_hash: Rc::new(OnceCell::new()),
        }
    }

    #[requires(true)]
    #[ensures(ret.len() == self.len() + 1)]
    pub(super) fn pushed(&self, value: T) -> Self
    where
        T: Hash,
    {
        let parent_hash = self.content_hash();
        let mut hasher = FxHasher::default();
        parent_hash.hash(&mut hasher);
        value.hash(&mut hasher);
        let content_hash = Rc::new(OnceCell::new());
        content_hash.set(hasher.finish()).expect("new stack hash");
        Self {
            head: Some(Rc::new(new!(SharedStackNode {
                value,
                parent: self.head.clone(),
                parent_hash,
                height: self.len + 1,
            }))),
            len: self.len + 1,
            content_hash,
        }
    }

    #[requires(!self.is_empty())]
    #[ensures(ret.len() + 1 == self.len())]
    pub(super) fn popped(&self) -> Self {
        if self.len == 1 {
            return Self::empty();
        }
        let head = self.head.as_ref().expect("shared stack is non-empty");
        let content_hash = Rc::new(OnceCell::new());
        content_hash
            .set(head.parent_hash)
            .expect("parent stack hash");
        Self {
            head: head.parent.clone(),
            len: self.len - 1,
            content_hash,
        }
    }

    #[requires(len <= self.len())]
    #[ensures(self.len() == len)]
    pub(super) fn truncate(&mut self, len: usize) {
        while self.len > len {
            *self = self.popped();
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn iter_inner_to_outer(&self) -> SharedStackIter<'_, T> {
        SharedStackIter::new(self)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn head(&self) -> Option<&Rc<SharedStackNode<T>>> {
        self.head.as_ref()
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// The values from the innermost to the outermost.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn inner_to_outer(&self) -> impl Iterator<Item = &T> {
        self.iter_inner_to_outer()
    }

    #[requires(true)]
    #[ensures(ret == (self.len() == 0))]
    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }

    #[requires(true)]
    #[ensures(true)]
    fn content_hash(&self) -> u64
    where
        T: Hash,
    {
        *self.content_hash.get_or_init(|| {
            let values = self.iter_inner_to_outer().collect::<Vec<_>>();
            let mut hasher = FxHasher::default();
            0usize.hash(&mut hasher);
            let mut content_hash = hasher.finish();
            for value in values.into_iter().rev() {
                let mut hasher = FxHasher::default();
                content_hash.hash(&mut hasher);
                value.hash(&mut hasher);
                content_hash = hasher.finish();
            }
            content_hash
        })
    }
}

impl<T> Default for SharedStack<T> {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    fn default() -> Self {
        Self::empty()
    }
}

impl<T> Clone for SharedStack<T> {
    #[requires(true)]
    #[ensures(true)]
    fn clone(&self) -> Self {
        Self {
            head: self.head.clone(),
            len: self.len,
            content_hash: Rc::clone(&self.content_hash),
        }
    }
}

impl<T: fmt::Debug> fmt::Debug for SharedStack<T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_list()
            .entries(self.iter_inner_to_outer())
            .finish()
    }
}

impl<T> Drop for SharedStack<T> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.len = 0;
        let mut pending = self.head.take().into_iter().collect::<Vec<_>>();
        while let Some(node) = pending.pop() {
            let Ok(node) = Rc::try_unwrap(node) else {
                continue;
            };
            pending.extend(node.into_data().parent);
        }
    }
}

impl<'a, T> Iterator for SharedStackIter<'a, T> {
    type Item = &'a T;

    #[requires(true)]
    #[ensures(true)]
    fn next(&mut self) -> Option<Self::Item> {
        let node = self.next?;
        self.next = node.parent.as_deref();
        Some(&node.value)
    }
}

impl<T: PartialEq + Hash> PartialEq for SharedStack<T> {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        if self.len != other.len {
            return false;
        }
        if self.head.as_ref().is_some_and(|head| {
            other
                .head
                .as_ref()
                .is_some_and(|other| Rc::ptr_eq(head, other))
        }) {
            return true;
        }
        self.iter_inner_to_outer().eq(other.iter_inner_to_outer())
    }
}

impl<T: Eq + Hash> Eq for SharedStack<T> {}

impl<T: Hash> Hash for SharedStack<T> {
    #[requires(true)]
    #[ensures(true)]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.content_hash().hash(state);
    }
}

/// A rule stack whose inner frames can move onto a different pure caller chain.
#[invariant(::Chain(_) => true)]
#[invariant(::Moved(path) => path.inner_frames > 0 && path.inner_frames <= path.inner.len() && path.len == path.inner_frames + path.caller.len())]
#[derive(Clone)]
pub(super) enum RulePath {
    Chain(SharedStack<SyntaxRuleFrame>),
    Moved(Rc<MovedRulePath>),
}

#[invariant(true)]
pub(super) struct MovedRulePath {
    pub(super) inner: RulePath,
    pub(super) inner_frames: usize,
    pub(super) caller: SharedStack<SyntaxRuleFrame>,
    pub(super) len: usize,
}

#[invariant(::Path(path, reach) => *reach <= path.len())]
#[invariant(::Chain(chain, reach) => *reach <= chain.len())]
enum RulePathIterItem<'a> {
    Path(&'a RulePath, usize),
    Chain(&'a SharedStack<SyntaxRuleFrame>, usize),
}

#[invariant(true)]
pub(super) struct RulePathIter<'a> {
    pending: Vec<RulePathIterItem<'a>>,
    current: Option<(SharedStackIter<'a, SyntaxRuleFrame>, usize)>,
}

impl RulePath {
    #[requires(true)]
    #[ensures(ret.len() == 0)]
    pub(super) fn empty() -> Self {
        new!(RulePath::Chain(SharedStack::empty()))
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn len(&self) -> usize {
        match self.as_data() {
            data!(RulePath::Chain(chain)) => chain.len(),
            data!(RulePath::Moved(path)) => path.len,
        }
    }

    /// Moves the outer `caller_len` frames onto `caller` without copying the inner frames.
    #[requires(true)]
    #[ensures(self.len() >= caller_len -> ret.len() == caller.len() + self.len() - caller_len)]
    #[ensures(self.len() < caller_len -> ret.len() == self.len())]
    pub(super) fn moved(&self, caller_len: usize, caller: &SharedStack<SyntaxRuleFrame>) -> Self {
        if self.len() < caller_len {
            return self.clone();
        }
        if self.len() == caller_len {
            return new!(RulePath::Chain(caller.clone()));
        }
        let inner_frames = self.len() - caller_len;
        new!(RulePath::Moved(Rc::new(MovedRulePath {
            inner: self.clone(),
            inner_frames,
            caller: caller.clone(),
            len: inner_frames + caller.len(),
        })))
    }

    /// Returns frames from innermost to outermost. Each nested move retains its outer limit.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn inner_to_outer(&self) -> RulePathIter<'_> {
        RulePathIter {
            pending: vec![new!(RulePathIterItem::Path(self, self.len()))],
            current: None,
        }
    }
}

#[cfg(test)]
impl RulePath {
    #[requires(true)]
    #[ensures(ret.len() == self.len() + 1)]
    fn pushed(&self, frame: SyntaxRuleFrame) -> Self {
        match self.as_data() {
            data!(RulePath::Chain(chain)) => new!(RulePath::Chain(chain.pushed(frame))),
            data!(RulePath::Moved(path)) => new!(RulePath::Moved(Rc::new(MovedRulePath {
                inner: path.inner.pushed(frame),
                inner_frames: path.inner_frames + 1,
                caller: path.caller.clone(),
                len: path.len + 1,
            }))),
        }
    }

    #[requires(!self.is_empty())]
    #[ensures(ret.len() + 1 == self.len())]
    fn popped(&self) -> Self {
        match self.as_data() {
            data!(RulePath::Chain(chain)) => new!(RulePath::Chain(chain.popped())),
            data!(RulePath::Moved(path)) if path.inner_frames == 1 => {
                new!(RulePath::Chain(path.caller.clone()))
            }
            data!(RulePath::Moved(path)) => new!(RulePath::Moved(Rc::new(MovedRulePath {
                inner: path.inner.popped(),
                inner_frames: path.inner_frames - 1,
                caller: path.caller.clone(),
                len: path.len - 1,
            }))),
        }
    }

    #[requires(true)]
    #[ensures(ret == (self.len() == 0))]
    fn is_empty(&self) -> bool {
        self.len() == 0
    }
}

impl fmt::Debug for RulePath {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut debug = formatter.debug_struct("RulePath");
        match self.as_data() {
            data!(RulePath::Chain(_)) => {
                debug.field("kind", &"Chain");
            }
            data!(RulePath::Moved(path)) => {
                debug
                    .field("kind", &"Moved")
                    .field("inner_frames", &path.inner_frames);
            }
        }
        debug.field("len", &self.len()).finish()
    }
}

impl Drop for MovedRulePath {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let mut pending = vec![std::mem::replace(&mut self.inner, RulePath::empty())];
        while let Some(path) = pending.pop() {
            let data!(RulePath::Moved(moved)) = path.into_data() else {
                continue;
            };
            if let Ok(mut moved) = Rc::try_unwrap(moved) {
                pending.push(std::mem::replace(&mut moved.inner, RulePath::empty()));
            }
        }
    }
}

impl<'a> Iterator for RulePathIter<'a> {
    type Item = &'a SyntaxRuleFrame;

    #[requires(true)]
    #[ensures(true)]
    fn next(&mut self) -> Option<Self::Item> {
        loop {
            if let Some((current, remaining)) = &mut self.current {
                if *remaining > 0 {
                    if let Some(frame) = current.next() {
                        *remaining -= 1;
                        return Some(frame);
                    }
                }
                self.current = None;
            }
            match self.pending.pop()?.into_data() {
                data!(RulePathIterItem::Chain(chain, reach)) => {
                    self.current = Some((chain.iter_inner_to_outer(), reach));
                }
                data!(RulePathIterItem::Path(path, reach)) => match path.as_data() {
                    data!(RulePath::Chain(chain)) => {
                        self.current = Some((chain.iter_inner_to_outer(), reach));
                    }
                    data!(RulePath::Moved(path)) => {
                        let inner_reach = reach.min(path.inner_frames);
                        let caller_reach = reach.saturating_sub(path.inner_frames);
                        if caller_reach > 0 {
                            self.pending
                                .push(new!(RulePathIterItem::Chain(&path.caller, caller_reach)));
                        }
                        if inner_reach > 0 {
                            self.pending
                                .push(new!(RulePathIterItem::Path(&path.inner, inner_reach)));
                        }
                    }
                },
            }
        }
    }
}

#[invariant(true)]
#[derive(Clone)]
pub(super) struct SyntaxParseError<'tokens> {
    pub(super) data: Rc<SyntaxParseErrorData<'tokens>>,
    pub(super) candidate_hash: Rc<OnceCell<Option<u64>>>,
}

#[invariant(true)]
#[derive(Debug, Clone)]
pub(super) struct SyntaxParseErrorData<'tokens> {
    pub(super) span: Span,
    /// The failure location and the end of the range attributed to it.
    pub(super) site: Option<FailureSite>,
    /// Whether the primary failure is a refusal: a negative probe (`not`) matched, so what
    /// was found is not allowed here. The refusal itself expects nothing, and the refused
    /// construct is not something to write. Its expectation groups are only those that
    /// other alternatives at the same position contributed through the union, and a label
    /// applies to them as to any group.
    pub(super) refusal: bool,
    pub(super) reason: SyntaxRichReason<'tokens>,
    pub(super) expected_groups: ExpectationGroups,
    pub(super) context_paths: ContextPaths,
    pub(super) found: Option<SyntaxFound>,
    pub(super) custom_kind: Option<SyntaxParseCustomKind>,
    pub(super) active_contexts: SharedStack<SyntaxContextFrame>,
    pub(super) active_rule_contexts: RulePath,
    pub(super) preferred_context_hint: Option<SyntaxConstructContext>,
    pub(super) same_position_branches: SharedVec<Arc<SyntaxParseError<'tokens>>>,
}

impl fmt::Debug for SyntaxParseError<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SyntaxParseError")
            .field("data", &self.data)
            .finish()
    }
}

impl<'tokens> Deref for SyntaxParseError<'tokens> {
    type Target = SyntaxParseErrorData<'tokens>;

    #[requires(true)]
    #[ensures(true)]
    fn deref(&self) -> &Self::Target {
        &self.data
    }
}

impl<'tokens> DerefMut for SyntaxParseError<'tokens> {
    #[requires(true)]
    #[ensures(true)]
    fn deref_mut(&mut self) -> &mut Self::Target {
        self.candidate_hash = Rc::new(OnceCell::new());
        Rc::make_mut(&mut self.data)
    }
}

#[invariant(::Token(token) => token.core_word().byte_range().is_some(), "found syntax token must cover source bytes")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum SyntaxFound {
    Token(Token),
    EndOfInput,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum SyntaxParseCustomKind {
    BridiTailKeContinuationConflict,
}

#[requires(true)]
#[ensures(matches!(ret, RichReason::Custom(ref message) if message == "unexpected input"))]
fn unexpected_input_error<'tokens>() -> SyntaxRichReason<'tokens> {
    RichReason::Custom(Cow::Borrowed("unexpected input"))
}

impl<'tokens> SyntaxParseError<'tokens> {
    #[requires(true)]
    #[ensures(Rc::strong_count(&ret.data) == 1)]
    fn from_data(data: SyntaxParseErrorData<'tokens>) -> Self {
        Self {
            data: Rc::new(data),
            candidate_hash: Rc::new(OnceCell::new()),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn into_data(self) -> SyntaxParseErrorData<'tokens> {
        Rc::try_unwrap(self.data).unwrap_or_else(|data| (*data).clone())
    }

    #[cfg(test)]
    #[requires(!message.is_empty())]
    #[ensures(ret.expected_groups.is_empty())]
    pub(super) fn custom(span: Span, message: String) -> Self {
        Self::from_data(SyntaxParseErrorData {
            span,
            site: None,
            refusal: false,
            reason: RichReason::Custom(Cow::Owned(message)),
            expected_groups: ExpectationGroups::empty(),
            context_paths: empty_context_paths(),
            found: None,
            custom_kind: None,
            active_contexts: SharedStack::empty(),
            active_rule_contexts: RulePath::empty(),
            preferred_context_hint: None,
            same_position_branches: SharedVec::empty(),
        })
    }

    #[cfg(test)]
    #[requires(!tokens.is_empty())]
    #[ensures(ret.expected_groups.len() == 1)]
    pub(super) fn expected(span: Span, tokens: Vec<SyntaxExpectedToken>) -> Self {
        Self::expected_shared(span, Arc::from(tokens))
    }

    #[cfg(test)]
    #[requires(!tokens.is_empty())]
    #[ensures(ret.expected_groups.len() == 1)]
    pub(super) fn expected_shared(span: Span, tokens: Arc<[SyntaxExpectedToken]>) -> Self {
        Self::from_data(SyntaxParseErrorData {
            span,
            site: None,
            refusal: false,
            reason: unexpected_input_error(),
            expected_groups: ExpectationGroups::from_vec(vec![ExpectedTokenGroup::new(tokens)]),
            context_paths: empty_context_paths(),
            found: None,
            custom_kind: None,
            active_contexts: SharedStack::empty(),
            active_rule_contexts: RulePath::empty(),
            preferred_context_hint: None,
            same_position_branches: SharedVec::empty(),
        })
    }

    /// An error that names what was found but expects nothing: a negative probe (`not`) that
    /// matched. Its parser was refused, and no token is the one to write instead, so the error
    /// has no expectation group.
    #[requires(true)]
    #[ensures(ret.expected_groups.is_empty())]
    pub(super) fn unexpected_found(span: Span, found: SyntaxFound) -> Self {
        Self::from_data(SyntaxParseErrorData {
            span,
            site: None,
            refusal: true,
            reason: unexpected_input_error(),
            expected_groups: ExpectationGroups::empty(),
            context_paths: empty_context_paths(),
            found: Some(found),
            custom_kind: None,
            active_contexts: SharedStack::empty(),
            active_rule_contexts: RulePath::empty(),
            preferred_context_hint: None,
            same_position_branches: SharedVec::empty(),
        })
    }

    #[requires(!tokens.is_empty())]
    #[ensures(ret.expected_groups.len() == 1)]
    pub(super) fn expected_found(
        span: Span,
        tokens: Vec<SyntaxExpectedToken>,
        found: SyntaxFound,
    ) -> Self {
        Self::expected_found_shared(span, Arc::from(tokens), found)
    }

    #[requires(!tokens.is_empty())]
    #[ensures(ret.expected_groups.len() == 1)]
    pub(super) fn expected_found_shared(
        span: Span,
        tokens: Arc<[SyntaxExpectedToken]>,
        found: SyntaxFound,
    ) -> Self {
        Self::from_data(SyntaxParseErrorData {
            span,
            site: None,
            refusal: false,
            reason: unexpected_input_error(),
            expected_groups: ExpectationGroups::from_vec(vec![ExpectedTokenGroup::new(tokens)]),
            context_paths: empty_context_paths(),
            found: Some(found),
            custom_kind: None,
            active_contexts: SharedStack::empty(),
            active_rule_contexts: RulePath::empty(),
            preferred_context_hint: None,
            same_position_branches: SharedVec::empty(),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn span(&self) -> &Span {
        &self.span
    }

    /// Whether the error expects anything. A matched negative probe expects nothing.
    #[requires(true)]
    #[ensures(ret == !self.expected_groups.is_empty())]
    pub(super) fn has_expectations(&self) -> bool {
        !self.expected_groups.is_empty()
    }

    #[requires(true)]
    #[ensures(ret == self.site.map(|site| site.at))]
    pub(super) fn position(&self) -> Option<TokenLocation> {
        self.site.map(|site| site.at)
    }

    #[requires(self.site.is_some())]
    #[ensures(Some(ret) == self.position())]
    pub(super) fn failure_location(&self) -> TokenLocation {
        self.site.expect("parser errors carry a failure site").at
    }

    #[requires(true)]
    #[ensures(ret == self.site)]
    pub(super) fn site(&self) -> Option<FailureSite> {
        self.site
    }

    #[requires(true)]
    #[ensures(ret.site() == Some(site))]
    pub(super) fn at_site(mut self, site: FailureSite) -> Self {
        self.site = Some(site);
        self
    }

    #[requires(true)]
    #[ensures(self.position() == old(self.position()))]
    pub(super) fn keep_larger_extent(&mut self, other: Option<FailureSite>) {
        if let (Some(site), Some(other)) = (self.site, other)
            && site.at == other.at
            && site.extent_end < other.extent_end
        {
            self.site = Some(other);
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn reason(&self) -> &RichReason<'tokens, Token, Cow<'static, str>> {
        &self.reason
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn expected_strings(&self) -> Vec<String> {
        match &self.reason {
            RichReason::ExpectedFound { expected, .. } => {
                expected.iter().map(ToString::to_string).collect()
            }
            RichReason::Custom(_) => Vec::new(),
        }
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|expectation| !expectation.tokens.is_empty()))]
    pub(super) fn expectations(&self) -> Vec<SyntaxExpectation> {
        let mut expectations = Vec::new();
        let contexts = self.context_paths.merged_context_names();
        for group in self.expected_groups.to_vec() {
            if !group.tokens.is_empty() {
                let reason = group
                    .reason
                    .clone()
                    .unwrap_or_else(|| expectation_reason(&group.tokens, &contexts));
                let reason = normalize_expectation_reason(reason, &self.context_paths);
                expectations.push(SyntaxExpectation::new(group.tokens.to_vec(), reason));
            }
        }
        if expectations.is_empty() {
            let expected = match &self.reason {
                RichReason::ExpectedFound { expected, .. } => expected.as_slice(),
                RichReason::Custom(_) => &[],
            };
            for token in expected
                .iter()
                .filter_map(syntax_expected_token_from_rich_pattern)
            {
                let reason = normalize_expectation_reason(
                    expectation_reason(
                        &[new!(SyntaxExpectedToken::Named("input".to_owned()))],
                        &contexts,
                    ),
                    &self.context_paths,
                );
                expectations.push(SyntaxExpectation::new(vec![token], reason));
            }
        }
        expectations
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
    pub(super) fn current_context(&self) -> Option<SyntaxConstructContext> {
        self.context_paths.select_current_context()
    }

    #[requires(true)]
    #[ensures(ret.len() <= limit)]
    pub(super) fn report_contexts(&self, limit: usize) -> Vec<SyntaxConstructContext> {
        if limit == 0 {
            return Vec::new();
        }
        let mut contexts = self.context_paths.select_report_contexts(usize::MAX);
        if contexts.is_empty() {
            self.current_context()
                .or_else(|| self.preferred_context_hint.clone())
                .into_iter()
                .for_each(|context| contexts.push(context));
        }
        append_active_contexts_to_report_contexts(&mut contexts, &self.active_contexts, self.span);
        let contexts = normalize_report_contexts(contexts, limit);
        stretch_report_contexts_to_error(contexts, self.span)
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
    pub(super) fn preferred_context(&self) -> Option<SyntaxConstructContext> {
        if self.same_position_branches.is_empty() {
            return self
                .current_context()
                .or_else(|| self.preferred_context_hint.clone());
        }
        self.preferred_context_hint.clone()
    }

    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
    pub(super) fn summary_context(&self) -> Option<SyntaxConstructContext> {
        self.context_paths.select_current_context().or_else(|| {
            self.context_paths
                .select_outer_common_context_including_roots()
        })
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn found(&self) -> Option<&SyntaxFound> {
        self.found.as_ref()
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn custom_kind(&self) -> Option<SyntaxParseCustomKind> {
        self.custom_kind
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn merge_for_report(self, other: Self) -> Self {
        let preferred_context_hint =
            deeper_preferred_context(self.preferred_context(), other.preferred_context());
        let mut merged = self.into_report_error();
        let other = other.into_report_error().into_data();
        merged.keep_larger_extent(other.site);
        merged.expected_groups.append_unique(other.expected_groups);
        merged.context_paths.append_unique(other.context_paths);
        let merged_found = std::mem::take(&mut merged.found);
        merged.found = merge_optional_equal(merged_found, other.found);
        merged.custom_kind = merge_optional_equal(merged.custom_kind, other.custom_kind);
        merged.preferred_context_hint = preferred_context_hint;
        #[cfg(test)]
        super::recovery_history_tests::record_error("merge_for_report", &merged);
        merged
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn merge_for_parser(self, other: Self) -> Self {
        select_parser_error(self, other)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn with_active_contexts(
        mut self,
        contexts: SharedStack<SyntaxContextFrame>,
    ) -> Self {
        if self.active_contexts.len() > contexts.len() {
            return self;
        }
        self.active_contexts = contexts;
        if self.preferred_context_hint.is_none() {
            self.preferred_context_hint =
                preferred_context_from_branches(&self.same_position_branches);
        }
        #[cfg(test)]
        super::recovery_history_tests::record_error("with_active_contexts", &self);
        self
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn with_active_rule_contexts(
        mut self,
        contexts: SharedStack<SyntaxRuleFrame>,
    ) -> Self {
        if self.active_rule_contexts.len() <= contexts.len() {
            self.active_rule_contexts = new!(RulePath::Chain(contexts));
        }
        self
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn active_rule_stack(&self) -> &RulePath {
        &self.active_rule_contexts
    }

    /// The active rule stack, from the innermost frame to the outermost.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn active_rule_frames_inner_to_outer(
        &self,
    ) -> impl Iterator<Item = &SyntaxRuleFrame> {
        self.active_rule_contexts.inner_to_outer()
    }

    #[requires(true)]
    #[expensive_ensures(ret == self.active_rule_frames_inner_to_outer().count())]
    pub(super) fn active_rule_frame_count(&self) -> usize {
        self.active_rule_contexts.len()
    }

    /// This error, which a memoized rule reported to the caller whose rule stack had
    /// `caller_len` frames, as the rule reports it to the caller whose rule stack is
    /// `caller`: the rule frames inside the rule move onto `caller`.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn with_rule_stack_moved(
        mut self,
        caller_len: usize,
        caller: &SharedStack<SyntaxRuleFrame>,
    ) -> Self {
        self.active_rule_contexts = self.active_rule_contexts.moved(caller_len, caller);
        #[cfg(test)]
        super::recovery_history_tests::record_error("with_rule_stack_moved", &self);
        self
    }

    #[requires(!construct.is_empty())]
    #[ensures(true)]
    pub(super) fn with_rule_start_label(mut self, construct: &'static str) -> Self {
        <Self as LabelError<'tokens, &'static str>>::label_with(&mut self, construct);
        self
    }

    #[requires(!construct.is_empty())]
    #[ensures(true)]
    pub(super) fn with_rule_context(mut self, construct: &'static str, span: Span) -> Self {
        <Self as LabelError<'tokens, &'static str>>::in_context(&mut self, construct, span);
        self
    }

    #[requires(!construct.is_empty())]
    #[ensures(true)]
    pub(super) fn with_rule_context_from_progress(
        self,
        construct: &'static str,
        full_start_byte: usize,
        advanced: bool,
    ) -> Self {
        // `full_start_byte` and the error span are both full-token byte
        // positions, so this comparison and the context span built from
        // them mix no position kinds (#1174).
        let error_start = self.span.start;
        if advanced && error_start >= full_start_byte {
            self.with_rule_context(construct, Span::from(full_start_byte..error_start))
        } else {
            self.with_rule_start_label(construct)
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn same_report_content(&self, other: &Self) -> bool {
        if !self.same_position_branches.is_empty() || !other.same_position_branches.is_empty() {
            return false;
        }
        if Rc::ptr_eq(&self.data, &other.data) {
            return true;
        }
        self.span == other.span
            && self.expected_groups == other.expected_groups
            && self.context_paths == other.context_paths
            && self.found == other.found
            && self.custom_kind == other.custom_kind
            && same_active_context_projection(&self.active_contexts, &other.active_contexts)
    }

    #[requires(self.site.is_some())]
    #[ensures(ret.is_some() == self.same_position_branches.is_empty())]
    pub(super) fn parser_candidate_hash_for_dedup(&self) -> Option<u64> {
        *self.candidate_hash.get_or_init(|| {
            if !self.same_position_branches.is_empty() {
                return None;
            }
            let mut hasher = FxHasher::default();
            self.failure_location().hash(&mut hasher);
            self.span.hash(&mut hasher);
            self.expected_groups.hash(&mut hasher);
            self.context_paths.hash(&mut hasher);
            self.custom_kind.hash(&mut hasher);
            self.active_contexts.content_hash().hash(&mut hasher);
            Some(hasher.finish())
        })
    }

    #[requires(self.site.is_some() && other.site.is_some())]
    #[ensures(true)]
    pub(super) fn same_parser_candidate(&self, other: &Self) -> bool {
        self.failure_location() == other.failure_location() && self.same_report_content(other)
    }

    #[requires(true)]
    #[ensures(ret.same_position_branches.is_empty())]
    pub(super) fn into_report_error(self) -> Self {
        if self.same_position_branches.is_empty() {
            return self;
        }
        let mut error = self;
        let branches = std::mem::take(&mut error.same_position_branches);
        let mut merged = None;
        for branch in branches.into_vec() {
            let branch = arc_into_inner_or_clone(branch).into_report_error();
            merged = Some(match merged {
                None => branch,
                Some(previous) => merge_report_errors(previous, branch),
            });
        }
        merged.unwrap_or(error)
    }
}

#[requires(true)]
#[ensures(true)]
fn same_active_context_projection(
    left: &SharedStack<SyntaxContextFrame>,
    right: &SharedStack<SyntaxContextFrame>,
) -> bool {
    if left.head.as_ref().is_some_and(|head| {
        right
            .head
            .as_ref()
            .is_some_and(|other| Rc::ptr_eq(head, other))
    }) {
        return true;
    }
    let mut left = left
        .iter_inner_to_outer()
        .map(|frame| (frame.construct(), frame.byte_start()));
    let mut right = right
        .iter_inner_to_outer()
        .map(|frame| (frame.construct(), frame.byte_start()));
    loop {
        match (left.next(), right.next()) {
            (Some(left), Some(right)) => {
                #[cfg(any(test, feature = "parser_work_counters"))]
                super::note_trial_context_frame_comparison();
                if left != right {
                    return false;
                }
            }
            (None, None) => return true,
            _ => return false,
        }
    }
}

#[bityzba::contract_trait]
impl<'tokens> Error<'tokens> for SyntaxParseError<'tokens> {
    #[requires(true)]
    #[ensures(true)]
    fn merge(self, other: Self) -> Self {
        select_parser_error(self, other)
    }
}

#[bityzba::contract_trait]
impl<'tokens, L> LabelError<'tokens, L> for SyntaxParseError<'tokens>
where
    L: TryInto<RichPattern<'tokens>> + Clone,
{
    #[requires(true)]
    #[ensures(true)]
    fn expected_found<E: IntoIterator<Item = L>>(
        expected: E,
        found: Option<MaybeRef<'tokens, Token>>,
        span: Span,
    ) -> Self {
        let expected = expected.into_iter().collect::<Vec<_>>();
        let syntax_found = syntax_found_from_maybe(found.clone());
        let reason = RichReason::ExpectedFound {
            expected: expected
                .iter()
                .cloned()
                .filter_map(|expected| expected.try_into().ok())
                .collect(),
            found,
        };
        let expected_groups = expected_token_groups_from_labels(expected);
        Self::from_data(SyntaxParseErrorData {
            span,
            site: None,
            refusal: false,
            reason,
            expected_groups,
            context_paths: empty_context_paths(),
            found: Some(syntax_found),
            custom_kind: None,
            active_contexts: SharedStack::empty(),
            active_rule_contexts: RulePath::empty(),
            preferred_context_hint: None,
            same_position_branches: SharedVec::empty(),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn label_with(&mut self, label: L) {
        if !self.same_position_branches.is_empty() {
            for branch in &mut self.same_position_branches {
                <SyntaxParseError<'tokens> as LabelError<'tokens, L>>::label_with(
                    Arc::make_mut(branch),
                    label.clone(),
                );
            }
            return;
        }
        let Some(pattern) = label.clone().try_into().ok() else {
            return;
        };
        // A label applies to every expectation group. Without a group, the label itself
        // becomes the expectation, except for a refusal: it expects nothing, and the refused
        // construct is not something to write.
        if self.refusal && self.expected_groups.is_empty() {
            return;
        }
        let found = match &mut self.reason {
            RichReason::ExpectedFound { found, .. } => found.take(),
            RichReason::Custom(_) => None,
        };
        self.reason = RichReason::ExpectedFound {
            expected: vec![pattern.clone()],
            found,
        };
        if !self.expected_groups.is_empty() {
            if let Some(construct) = context_from_rich_pattern(&pattern) {
                self.expected_groups.label_with(&construct);
            }
        } else if let Some(token) = syntax_expected_token_from_rich_pattern(&pattern) {
            let reason = context_from_rich_pattern(&pattern)
                .map(|construct| start_nested_reason(&construct));
            self.expected_groups
                .push(ExpectedTokenGroup::with_optional_reason(
                    Arc::from(vec![token]),
                    reason,
                ));
        }
        #[cfg(test)]
        super::recovery_history_tests::record_error("label_with", self);
    }

    #[requires(true)]
    #[ensures(true)]
    fn in_context(&mut self, label: L, span: Span) {
        if !self.same_position_branches.is_empty() {
            for branch in &mut self.same_position_branches {
                <SyntaxParseError<'tokens> as LabelError<'tokens, L>>::in_context(
                    Arc::make_mut(branch),
                    label.clone(),
                    span,
                );
            }
            self.preferred_context_hint =
                preferred_context_from_branches(&self.same_position_branches);
            return;
        }
        let context = label
            .clone()
            .try_into()
            .ok()
            .and_then(|pattern| context_from_rich_pattern(&pattern))
            .map(|construct| {
                SyntaxConstructContext::new(
                    construct,
                    span.start.min(span.end),
                    span.start.max(span.end),
                )
            });
        if let Some(context) = context {
            self.expected_groups.apply_context(&context.construct);
            self.context_paths.push_context(context);
        }
        #[cfg(test)]
        super::recovery_history_tests::record_error("in_context", self);
    }
}

#[requires(true)]
#[expensive_ensures(ret.to_vec().iter().all(|group| !group.tokens.is_empty()))]
fn expected_token_groups_from_labels<'tokens, L>(labels: Vec<L>) -> ExpectationGroups
where
    L: TryInto<RichPattern<'tokens>>,
{
    ExpectationGroups::from_vec(
        labels
            .into_iter()
            .filter_map(|label| {
                label
                    .try_into()
                    .ok()
                    .and_then(|pattern| syntax_expected_token_from_rich_pattern(&pattern))
                    .map(|token| ExpectedTokenGroup::from_vec(vec![token]))
            })
            .collect(),
    )
}

#[requires(true)]
#[ensures(true)]
fn syntax_expected_token_from_rich_pattern(
    pattern: &RichPattern<'_>,
) -> Option<SyntaxExpectedToken> {
    match pattern {
        RichPattern::Label(label) => Some(new!(SyntaxExpectedToken::Named(label.to_string()))),
        RichPattern::EndOfInput => Some(new!(SyntaxExpectedToken::EndOfInput)),
    }
}

#[requires(true)]
#[ensures(true)]
fn context_from_rich_pattern(pattern: &RichPattern<'_>) -> Option<String> {
    let construct = match pattern {
        RichPattern::Label(label) => label.to_string(),
        _ => return None,
    };
    syntax_construct_is_diagnostic_context(&construct).then_some(construct)
}

#[requires(!construct.is_empty())]
#[ensures(ret.construct() == construct)]
fn start_nested_reason(construct: &str) -> SyntaxExpectationReason {
    new!(SyntaxExpectationReason::StartNested {
        construct: construct.to_owned(),
    })
}

#[requires(!tokens.is_empty())]
#[ensures(!ret.construct().is_empty())]
fn expectation_reason(
    tokens: &[SyntaxExpectedToken],
    contexts: &[String],
) -> SyntaxExpectationReason {
    if tokens
        .iter()
        .any(|token| matches!(token.as_data(), data!(SyntaxExpectedToken::EndOfInput)))
    {
        return new!(SyntaxExpectationReason::EndThenStart {
            starts: "end of input".to_owned(),
            ends: contexts.to_vec(),
        });
    }
    let construct = contexts
        .first()
        .cloned()
        .unwrap_or_else(|| "syntax construct".to_owned());
    if contexts.len() > 1 {
        new!(SyntaxExpectationReason::StartNested { construct })
    } else {
        new!(SyntaxExpectationReason::ContinueCurrent { construct })
    }
}

#[requires(true)]
#[ensures(!ret.construct().is_empty())]
fn normalize_expectation_reason(
    reason: SyntaxExpectationReason,
    paths: &ContextPaths,
) -> SyntaxExpectationReason {
    let Some(current_context) = paths.select_current_context() else {
        return reason;
    };
    match reason.into_data() {
        data!(SyntaxExpectationReason::ContinueCurrent { construct }) => {
            if construct == current_context.construct {
                new!(SyntaxExpectationReason::ContinueCurrent { construct })
            } else if let Some(child) =
                immediate_child_under_current(&current_context.construct, &construct, paths)
            {
                new!(SyntaxExpectationReason::StartNested { construct: child })
            } else if let Some(construct) =
                external_start_construct(&current_context.construct, &construct)
            {
                new!(SyntaxExpectationReason::StartNested { construct })
            } else {
                new!(SyntaxExpectationReason::ContinueCurrent { construct })
            }
        }
        data!(SyntaxExpectationReason::StartNested { construct }) => {
            let construct =
                immediate_child_under_current(&current_context.construct, &construct, paths)
                    .or_else(|| external_start_construct(&current_context.construct, &construct))
                    .unwrap_or(construct);
            new!(SyntaxExpectationReason::StartNested { construct })
        }
        data!(SyntaxExpectationReason::EndThenStart { starts, ends }) => {
            let starts = immediate_child_under_current(&current_context.construct, &starts, paths)
                .or_else(|| external_start_construct(&current_context.construct, &starts))
                .unwrap_or(starts);
            new!(SyntaxExpectationReason::EndThenStart { starts, ends })
        }
    }
}

#[requires(!current.is_empty())]
#[requires(!construct.is_empty())]
#[ensures(ret.as_ref().is_none_or(|construct| !construct.is_empty()))]
fn external_start_construct(current: &str, construct: &str) -> Option<String> {
    if current != "free modifier"
        && (construct == "free modifier"
            || syntax_construct_is_descendant_of("free modifier", construct))
    {
        Some("free modifier".to_owned())
    } else {
        None
    }
}

#[requires(!current.is_empty())]
#[requires(!descendant.is_empty())]
#[ensures(ret.as_ref().is_none_or(|child| !child.is_empty()))]
fn immediate_child_under_current(
    current: &str,
    descendant: &str,
    paths: &ContextPaths,
) -> Option<String> {
    paths.immediate_child_under_current(current, descendant)
}

#[requires(true)]
#[ensures(ret.is_empty())]
fn empty_context_paths() -> ContextPaths {
    ContextPaths::empty()
}

#[requires(true)]
#[ensures(true)]
fn select_parser_error<'tokens>(
    left: SyntaxParseError<'tokens>,
    right: SyntaxParseError<'tokens>,
) -> SyntaxParseError<'tokens> {
    let selected = match compare_failure_positions(&left, &right) {
        std::cmp::Ordering::Greater => right,
        std::cmp::Ordering::Less => left,
        std::cmp::Ordering::Equal if left.same_report_content(&right) => {
            let mut selected = left;
            selected.keep_larger_extent(right.site());
            selected
        }
        std::cmp::Ordering::Equal => {
            // Both alternatives really were available at this position, so the one that loses
            // the primary-report selection still contributes what it would have accepted (#926).
            // Selecting one and discarding the other's expectations would drop a construct that
            // is genuinely offered here merely because a sibling alternative was recorded first.
            // Only the expectation groups are merged: the found value, context paths, recovery
            // provenance and preferred-context ordering all stay with the selected error.
            let (mut selected, mut other) =
                match parser_error_context_depth(&right).cmp(&parser_error_context_depth(&left)) {
                    std::cmp::Ordering::Greater => (right, left),
                    _ => (left, right),
                };
            // Move the groups out of the loser rather than cloning the handle: it is dropped
            // here, and leaving it empty keeps the shared vector uniquely owned, so the append
            // does not copy it.
            selected.keep_larger_extent(other.site());
            let groups = std::mem::take(&mut other.expected_groups);
            selected.expected_groups.append_unique(groups);
            selected
        }
    };
    #[cfg(test)]
    super::recovery_history_tests::record_error("select_parser_error", &selected);
    selected
}

/// How the failure position of `later` compares with that of `earlier`: `Greater` when
/// `later` is further in. Source spans can overlap and cannot order parser failures.
#[requires(true)]
#[ensures(true)]
fn compare_failure_positions(
    earlier: &SyntaxParseError<'_>,
    later: &SyntaxParseError<'_>,
) -> std::cmp::Ordering {
    later.failure_location().cmp(&earlier.failure_location())
}

#[requires(true)]
#[ensures(true)]
fn parser_error_context_depth(error: &SyntaxParseError<'_>) -> usize {
    error
        .preferred_context()
        .map(|context| syntax_construct_depth(&context.construct))
        .unwrap_or(0)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
fn deeper_preferred_context(
    left: Option<SyntaxConstructContext>,
    right: Option<SyntaxConstructContext>,
) -> Option<SyntaxConstructContext> {
    match (left, right) {
        (None, None) => None,
        (Some(context), None) | (None, Some(context)) => Some(context),
        (Some(left), Some(right))
            if syntax_construct_depth(&right.construct)
                > syntax_construct_depth(&left.construct) =>
        {
            Some(right)
        }
        (Some(left), Some(_right)) => Some(left),
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
fn preferred_context_from_branches(
    branches: &[Arc<SyntaxParseError<'_>>],
) -> Option<SyntaxConstructContext> {
    let mut selected = None;
    for branch in branches {
        selected = deeper_preferred_context(selected, branch.preferred_context());
    }
    selected
}

#[requires(!frame.construct().is_empty())]
#[ensures(!ret.construct.is_empty())]
#[ensures(ret.byte_start <= ret.byte_end)]
fn syntax_context_from_frame(frame: &SyntaxContextFrame, span: Span) -> SyntaxConstructContext {
    SyntaxConstructContext::new(
        frame.construct().to_owned(),
        frame.byte_start().min(span.end),
        span.start.max(span.end),
    )
}

#[requires(true)]
#[ensures(true)]
fn append_active_contexts_to_report_contexts(
    contexts: &mut Vec<SyntaxConstructContext>,
    active_contexts: &SharedStack<SyntaxContextFrame>,
    span: Span,
) {
    let mut reached_report_context = contexts.is_empty();
    for frame in active_contexts.iter_inner_to_outer() {
        let construct = frame.construct();
        if !syntax_construct_is_known(construct) {
            continue;
        }
        if !reached_report_context {
            reached_report_context = contexts.iter().any(|context| {
                context.construct == construct
                    || syntax_construct_is_descendant_of(&context.construct, construct)
            });
            if !reached_report_context {
                continue;
            }
        }
        let context = syntax_context_from_frame(frame, span);
        if !contexts
            .iter()
            .any(|existing| existing.construct == context.construct)
        {
            contexts.push(context);
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn stretch_report_contexts_to_error(
    contexts: Vec<SyntaxConstructContext>,
    span: Span,
) -> Vec<SyntaxConstructContext> {
    let byte_end = span.start.max(span.end);
    contexts
        .into_iter()
        .map(|context| {
            SyntaxConstructContext::new(
                context.construct.clone(),
                context.byte_start.min(byte_end),
                byte_end,
            )
        })
        .collect()
}

#[requires(true)]
#[ensures(ret.same_position_branches.is_empty())]
fn merge_report_errors<'tokens>(
    left: SyntaxParseError<'tokens>,
    right: SyntaxParseError<'tokens>,
) -> SyntaxParseError<'tokens> {
    let preferred_context_hint =
        deeper_preferred_context(left.preferred_context(), right.preferred_context());
    let mut left = left.into_report_error().into_data();
    let right = right.into_report_error().into_data();
    if let (Some(site), Some(other)) = (left.site, right.site)
        && site.at == other.at
        && site.extent_end < other.extent_end
    {
        left.site = Some(other);
    }
    left.active_contexts = deeper_active_context_stack(left.active_contexts, right.active_contexts);
    left.expected_groups.append_unique(right.expected_groups);
    left.context_paths.append_unique(right.context_paths);
    left.found = merge_optional_equal(left.found, right.found);
    left.custom_kind = merge_optional_equal(left.custom_kind, right.custom_kind);
    left.preferred_context_hint = preferred_context_hint;
    left.same_position_branches = SharedVec::empty();
    let merged = SyntaxParseError::from_data(left);
    #[cfg(test)]
    super::recovery_history_tests::record_error("merge_report_errors", &merged);
    merged
}

#[requires(true)]
#[ensures(true)]
fn deeper_active_context_stack(
    left: SharedStack<SyntaxContextFrame>,
    right: SharedStack<SyntaxContextFrame>,
) -> SharedStack<SyntaxContextFrame> {
    if right.len() > left.len() {
        right
    } else {
        left
    }
}

#[requires(true)]
#[ensures(true)]
fn arc_into_inner_or_clone<T: Clone>(value: Arc<T>) -> T {
    Arc::try_unwrap(value).unwrap_or_else(|value| (*value).clone())
}

#[requires(true)]
#[ensures(true)]
fn syntax_found_from_maybe(found: Option<MaybeRef<'_, Token>>) -> SyntaxFound {
    found
        .map(|found| new!(SyntaxFound::Token(found.into_inner())))
        .unwrap_or_else(|| new!(SyntaxFound::EndOfInput))
}

#[requires(true)]
#[ensures(true)]
fn merge_optional_equal<T: PartialEq>(left: Option<T>, right: Option<T>) -> Option<T> {
    match (left, right) {
        (Some(left), Some(right)) if left == right => Some(left),
        (Some(_), Some(_)) => None,
        (Some(value), None) | (None, Some(value)) => Some(value),
        (None, None) => None,
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn labelled_error_records_start_nested_reason() {
        let mut error = SyntaxParseError::expected(Span::from(4..6), vec![named_token("lo")]);
        label_with(&mut error, "sumti");

        let expectations = error.expectations();
        assert_eq!(expectations.len(), 1);
        match expectations[0].reason.as_data() {
            data!(SyntaxExpectationReason::StartNested { construct }) => {
                assert_eq!(construct, "sumti");
            }
            other => panic!("expected start-nested reason, got {other:?}"),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn contextual_eof_records_end_then_start_reason() {
        let mut error = SyntaxParseError::expected(
            Span::from(4..4),
            vec![new!(SyntaxExpectedToken::EndOfInput)],
        );
        in_context(&mut error, "selbri");
        in_context(&mut error, "text");

        let expectations = error.expectations();
        assert_eq!(expectations.len(), 1);
        match expectations[0].reason.as_data() {
            data!(SyntaxExpectationReason::EndThenStart { starts, ends }) => {
                assert_eq!(starts, "end of input");
                assert_eq!(ends, &["selbri".to_owned(), "text".to_owned()]);
            }
            other => panic!("expected end-then-start reason, got {other:?}"),
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn merge_for_report_preserves_branch_expectation_reasons() {
        let mut selbri = SyntaxParseError::expected(Span::from(4..6), vec![named_token("be")]);
        in_context(&mut selbri, "selbri");
        let mut sumti = SyntaxParseError::expected(Span::from(4..6), vec![named_token("lo")]);
        label_with(&mut sumti, "sumti");

        let merged = selbri.merge_for_report(sumti);
        let expectations = merged.expectations();

        assert_eq!(expectations.len(), 2);
        assert!(expectations.iter().any(|expectation| matches!(
            expectation.reason.as_data(),
            data!(SyntaxExpectationReason::ContinueCurrent { construct }) if construct == "selbri"
        )));
        assert!(expectations.iter().any(|expectation| matches!(
            expectation.reason.as_data(),
            data!(SyntaxExpectationReason::StartNested { construct }) if construct == "sumti"
        )));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parser_merge_selects_deeper_context_without_branch_bundle() {
        let mut shallow = located_expected(4..6, "lo", 0);
        in_context(&mut shallow, "text");
        let mut deep = located_expected(4..6, "le", 0);
        in_context(&mut deep, "sumti");

        let merged = shallow.merge_for_parser(deep);

        assert!(merged.same_position_branches.is_empty());
        assert_eq!(
            merged
                .preferred_context()
                .map(|context| context.construct.clone()),
            Some("sumti".to_owned())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cloned_errors_share_payload_until_context_is_changed() {
        let stored = SyntaxParseError::expected(Span::from(4..6), vec![named_token("lo")]);
        let mut replayed = stored.clone();

        assert!(Rc::ptr_eq(&stored.data, &replayed.data));
        in_context(&mut replayed, "sumti");
        assert!(!Rc::ptr_eq(&stored.data, &replayed.data));
        assert!(stored.current_context().is_none());
        assert_eq!(
            replayed
                .current_context()
                .map(|context| context.construct.clone()),
            Some("sumti".to_owned())
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn report_content_hash_tracks_copy_on_write_mutation() {
        let stored = located_expected(4..6, "lo", 0);
        let mut replayed = stored.clone();

        let stored_hash = stored
            .parser_candidate_hash_for_dedup()
            .expect("branch-free errors have a report-content hash");
        in_context(&mut replayed, "sumti");

        assert_eq!(stored.parser_candidate_hash_for_dedup(), Some(stored_hash));
        assert_ne!(
            replayed.parser_candidate_hash_for_dedup(),
            Some(stored_hash)
        );
        assert!(!stored.same_report_content(&replayed));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn current_context_uses_single_branch_innermost_context() {
        let mut error = SyntaxParseError::expected(Span::from(8..10), vec![named_token("lo")]);
        in_context_span(&mut error, "selbri", 0..8);
        in_context_span(&mut error, "statement", 0..8);
        in_context_span(&mut error, "text", 0..8);

        let context = error.current_context().expect("selected context");

        assert_eq!(context.construct, "selbri");
        assert_eq!([context.byte_start, context.byte_end], [0, 8]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn current_context_peels_to_common_parent_across_branches() {
        let mut sumti = SyntaxParseError::expected(Span::from(8..10), vec![named_token("lo")]);
        in_context_span(&mut sumti, "sumti", 4..8);
        in_context_span(&mut sumti, "selbri", 0..8);
        in_context_span(&mut sumti, "statement", 0..8);
        in_context_span(&mut sumti, "text", 0..8);
        let mut term = SyntaxParseError::expected(Span::from(8..10), vec![named_token("fa")]);
        in_context_span(&mut term, "term", 4..8);
        in_context_span(&mut term, "selbri", 0..8);
        in_context_span(&mut term, "statement", 0..8);
        in_context_span(&mut term, "text", 0..8);

        let context = sumti
            .merge_for_report(term)
            .current_context()
            .expect("selected context");

        assert_eq!(context.construct, "selbri");
        assert_eq!([context.byte_start, context.byte_end], [0, 8]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn current_context_prefers_shared_innermost_context_across_divergent_routes() {
        let mut via_relation =
            SyntaxParseError::expected(Span::from(8..10), vec![named_token("lo")]);
        in_context_span(&mut via_relation, "sumti", 4..8);
        in_context_span(&mut via_relation, "term", 4..8);
        in_context_span(&mut via_relation, "selbri", 0..8);
        in_context_span(&mut via_relation, "statement", 0..8);
        in_context_span(&mut via_relation, "text", 0..8);
        let mut via_free = SyntaxParseError::expected(Span::from(8..10), vec![named_token("le")]);
        in_context_span(&mut via_free, "sumti", 4..8);
        in_context_span(&mut via_free, "term", 4..8);
        in_context_span(&mut via_free, "free modifier", 2..8);
        in_context_span(&mut via_free, "statement", 0..8);
        in_context_span(&mut via_free, "text", 0..8);

        let context = via_relation
            .merge_for_report(via_free)
            .current_context()
            .expect("selected context");

        assert_eq!(context.construct, "sumti");
        assert_eq!([context.byte_start, context.byte_end], [4, 8]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn current_context_omits_root_only_ambiguity() {
        let mut sumti = SyntaxParseError::expected(Span::from(8..10), vec![named_token("lo")]);
        in_context_span(&mut sumti, "sumti", 0..8);
        in_context_span(&mut sumti, "text", 0..8);
        let mut selbri = SyntaxParseError::expected(Span::from(8..10), vec![named_token("ga")]);
        in_context_span(&mut selbri, "selbri", 0..8);
        in_context_span(&mut selbri, "text", 0..8);

        assert!(sumti.merge_for_report(selbri).current_context().is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn current_context_treats_matching_construct_with_different_span_as_ambiguous() {
        let mut first = SyntaxParseError::expected(Span::from(8..10), vec![named_token("lo")]);
        in_context_span(&mut first, "sumti", 0..8);
        in_context_span(&mut first, "statement", 0..8);
        in_context_span(&mut first, "text", 0..8);
        let mut second = SyntaxParseError::expected(Span::from(8..10), vec![named_token("le")]);
        in_context_span(&mut second, "sumti", 3..8);
        in_context_span(&mut second, "statement", 0..8);
        in_context_span(&mut second, "text", 0..8);

        let context = first
            .merge_for_report(second)
            .current_context()
            .expect("selected context");

        assert_eq!(context.construct, "statement");
        assert_eq!([context.byte_start, context.byte_end], [0, 8]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parser_merge_unions_expectations_of_equal_position_alternatives() {
        let mut first = located_expected(4..6, "lo", 0);
        label_with(&mut first, "sumti");
        let mut second = located_expected(4..6, "broda", 0);
        label_with(&mut second, "selbri");

        let merged = first.merge_for_parser(second);
        let constructs = merged
            .expectations()
            .iter()
            .filter_map(|expectation| match expectation.reason.as_data() {
                data!(SyntaxExpectationReason::StartNested { construct }) => {
                    Some(construct.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>();

        // Neither alternative is dropped: both were genuinely available at this position.
        assert_eq!(constructs, vec!["sumti".to_owned(), "selbri".to_owned()]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parser_merge_keeps_primary_selection_in_both_context_directions_and_ties() {
        let deeper = || {
            let mut error = located_expected(4..6, "le", 0);
            in_context(&mut error, "sumti");
            error
        };
        let shallower = || {
            let mut error = located_expected(4..6, "lo", 0);
            in_context(&mut error, "text");
            error
        };
        let construct = |error: &SyntaxParseError<'_>| {
            error
                .preferred_context()
                .map(|context| context.construct.clone())
        };

        // The deeper context wins from either side, and the union never changes that.
        assert_eq!(
            construct(&shallower().merge_for_parser(deeper())),
            Some("sumti".to_owned())
        );
        assert_eq!(
            construct(&deeper().merge_for_parser(shallower())),
            Some("sumti".to_owned())
        );
        // A tie keeps the first-recorded error as the primary report.
        let mut tie_left = located_expected(4..6, "lo", 0);
        in_context(&mut tie_left, "sumti");
        let mut tie_right = located_expected(4..6, "le", 0);
        in_context(&mut tie_right, "sumti");
        let merged = tie_left.merge_for_parser(tie_right);
        assert_eq!(construct(&merged), Some("sumti".to_owned()));
        assert_eq!(merged.expectations().len(), 2);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parser_merge_union_is_ordered_and_deduplicated() {
        let build = |token: &'static str, construct: &'static str| {
            let mut error = located_expected(4..6, token, 0);
            label_with(&mut error, construct);
            error
        };

        // An alternative repeated across merges contributes once, in first-seen order.
        let merged = build("lo", "sumti")
            .merge_for_parser(build("broda", "selbri"))
            .merge_for_parser(build("lo", "sumti"));
        let constructs = merged
            .expectations()
            .iter()
            .filter_map(|expectation| match expectation.reason.as_data() {
                data!(SyntaxExpectationReason::StartNested { construct }) => {
                    Some(construct.clone())
                }
                _ => None,
            })
            .collect::<Vec<_>>();

        assert_eq!(constructs, vec!["sumti".to_owned(), "selbri".to_owned()]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parser_merge_at_unequal_positions_still_takes_the_furthest_alone() {
        let mut near = located_expected(4..6, "lo", 0);
        label_with(&mut near, "sumti");
        let mut far = located_expected(8..10, "broda", 1);
        label_with(&mut far, "selbri");

        // Unequal positions are unchanged: the furthest error wins outright and does NOT absorb
        // the nearer one's expectations, which describe a different place in the input.
        let merged = near.clone().merge_for_parser(far.clone());
        assert_eq!(merged.span.start, 8);
        assert_eq!(merged.expectations().len(), 1);

        let merged = far.merge_for_parser(near);
        assert_eq!(merged.span.start, 8);
        assert_eq!(merged.expectations().len(), 1);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parser_merge_compares_logical_positions_before_byte_offsets() {
        // Dialect expansion can give two tokens the same source span. Two failures at those
        // tokens share a byte offset but not a logical position, so the later one wins alone
        // and does not absorb the earlier one's expectations.
        let mut earlier =
            SyntaxParseError::expected(Span::from(4..6), vec![named_token("lo")]).at_site(
                FailureSite::new(TokenLocation::at_index(1, 3), TokenLocation::at_index(2, 3)),
            );
        label_with(&mut earlier, "sumti");
        let mut later =
            SyntaxParseError::expected(Span::from(4..6), vec![named_token("su'u")]).at_site(
                FailureSite::new(TokenLocation::at_index(2, 3), TokenLocation::at_index(3, 3)),
            );
        label_with(&mut later, "selbri");

        for merged in [
            earlier.clone().merge_for_parser(later.clone()),
            later.clone().merge_for_parser(earlier.clone()),
        ] {
            assert_eq!(merged.position(), Some(TokenLocation::at_index(2, 3)));
            assert_eq!(merged.expectations().len(), 1);
        }
    }

    #[requires(position < 2)]
    #[requires(!text.is_empty())]
    #[ensures(ret.position() == Some(TokenLocation::at_index(position, 2)))]
    fn located_expected(
        span: std::ops::Range<usize>,
        text: &str,
        position: usize,
    ) -> SyntaxParseError<'static> {
        let start = TokenLocation::at_index(position, 2);
        SyntaxParseError::expected(Span::from(span), vec![named_token(text)])
            .at_site(FailureSite::new(start, start.next(2)))
    }

    #[requires(!text.is_empty())]
    #[ensures(true)]
    fn named_token(text: &str) -> SyntaxExpectedToken {
        new!(SyntaxExpectedToken::Named(text.to_owned()))
    }

    #[requires(!label.is_empty())]
    #[ensures(true)]
    fn label_with(error: &mut SyntaxParseError<'static>, label: &'static str) {
        <SyntaxParseError<'static> as LabelError<'static, &'static str>>::label_with(error, label);
    }

    #[requires(!label.is_empty())]
    #[ensures(true)]
    fn in_context(error: &mut SyntaxParseError<'static>, label: &'static str) {
        in_context_span(error, label, 0..0);
    }

    #[requires(!label.is_empty())]
    #[ensures(true)]
    fn in_context_span(
        error: &mut SyntaxParseError<'static>,
        label: &'static str,
        span: std::ops::Range<usize>,
    ) {
        <SyntaxParseError<'static> as LabelError<'static, &'static str>>::in_context(
            error,
            label,
            Span::from(span),
        );
    }
}

#[cfg(test)]
mod context_vector_oracle_tests {
    #[allow(unused_imports)]
    use bityzba::{ensures, requires};

    use super::*;
    use crate::{ParseOptions, SyntaxError, SyntaxRecoveryParseData};

    #[requires(!construct.is_empty())]
    #[ensures(true)]
    fn context(construct: &str, byte_start: usize) -> SyntaxConstructContext {
        SyntaxConstructContext::new(construct.to_owned(), byte_start, byte_start + 1)
    }

    #[requires(true)]
    #[ensures(true)]
    fn linked_paths(paths: &[Vec<SyntaxConstructContext>]) -> ContextPaths {
        ContextPaths::from_paths(paths.to_vec())
    }

    #[requires(true)]
    #[ensures(true)]
    fn vector_outer_common_context(
        paths: &[Vec<SyntaxConstructContext>],
    ) -> Option<SyntaxConstructContext> {
        let shortest = paths.iter().map(Vec::len).min()?;
        let mut selected = None;
        for index in 0..shortest {
            let candidate = &paths[0][paths[0].len() - 1 - index];
            if paths
                .iter()
                .all(|path| path.get(path.len() - 1 - index) == Some(candidate))
            {
                selected = Some(candidate);
            } else {
                break;
            }
        }
        selected.cloned()
    }

    #[requires(true)]
    #[ensures(true)]
    fn vector_current_context(
        paths: &[Vec<SyntaxConstructContext>],
    ) -> Option<SyntaxConstructContext> {
        let selected = paths.first()?.first()?;
        if !crate::syntax_construct_is_root(&selected.construct)
            && paths.iter().all(|path| path.first() == Some(selected))
        {
            return Some(selected.clone());
        }
        vector_outer_common_context(paths)
            .filter(|context| !crate::syntax_construct_is_root(&context.construct))
    }

    #[requires(true)]
    #[ensures(true)]
    fn vector_report_contexts(
        paths: &[Vec<SyntaxConstructContext>],
        limit: usize,
    ) -> Vec<SyntaxConstructContext> {
        if limit == 0 || paths.is_empty() {
            return Vec::new();
        }
        if let Some(current) = vector_current_context(paths) {
            let mut selected = None::<Vec<SyntaxConstructContext>>;
            for path in paths {
                let Some(index) =
                    path.iter()
                        .position(|context| context == &current)
                        .or_else(|| {
                            path.iter()
                                .position(|context| context.construct == current.construct)
                        })
                else {
                    continue;
                };
                let suffix = path[index..].to_vec();
                if selected
                    .as_ref()
                    .is_none_or(|previous| suffix.len() > previous.len())
                {
                    selected = Some(suffix);
                }
            }
            if let Some(selected) = selected {
                return normalize_report_contexts(selected, limit);
            }
        }
        let shortest = paths.iter().map(Vec::len).min().unwrap_or(0);
        let mut prefix_len = 0;
        for index in 0..shortest {
            if paths
                .iter()
                .all(|path| path.get(index) == paths[0].get(index))
            {
                prefix_len += 1;
            } else {
                break;
            }
        }
        let selected = if prefix_len > 0 {
            paths[0][..prefix_len].to_vec()
        } else {
            let mut suffix = Vec::new();
            for index in 0..shortest {
                let candidate = &paths[0][paths[0].len() - 1 - index];
                if paths
                    .iter()
                    .all(|path| path.get(path.len() - 1 - index) == Some(candidate))
                {
                    suffix.push(candidate.clone());
                } else {
                    break;
                }
            }
            suffix.reverse();
            suffix
        };
        normalize_report_contexts(selected, limit)
    }

    #[requires(true)]
    #[ensures(true)]
    fn vector_immediate_child(
        current: &str,
        descendant: &str,
        paths: &[Vec<SyntaxConstructContext>],
    ) -> Option<String> {
        if current == descendant {
            return None;
        }
        for path in paths {
            let Some(current_index) = path.iter().position(|context| context.construct == current)
            else {
                continue;
            };
            let Some(descendant_index) = path
                .iter()
                .position(|context| context.construct == descendant)
            else {
                continue;
            };
            if descendant_index < current_index && current_index > 0 {
                return Some(path[current_index - 1].construct.clone());
            }
        }
        crate::syntax_immediate_child_under(current, descendant).or_else(|| {
            current
                .starts_with("forethought ")
                .then(|| crate::syntax_construct_parent(current))
                .flatten()
                .and_then(|parent| crate::syntax_immediate_child_under(parent, descendant))
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn vector_merged_names(paths: &[Vec<SyntaxConstructContext>]) -> Vec<String> {
        let mut names = Vec::new();
        for path in paths {
            for context in path {
                if !names.contains(&context.construct) {
                    names.push(context.construct.clone());
                }
            }
        }
        names
    }

    #[requires(!construct.is_empty())]
    #[ensures(true)]
    fn vector_normalize_reason(
        construct: &str,
        paths: &[Vec<SyntaxConstructContext>],
    ) -> SyntaxExpectationReason {
        let Some(current) = vector_current_context(paths) else {
            return new!(SyntaxExpectationReason::ContinueCurrent {
                construct: construct.to_owned(),
            });
        };
        if construct == current.construct {
            new!(SyntaxExpectationReason::ContinueCurrent {
                construct: construct.to_owned(),
            })
        } else if let Some(child) = vector_immediate_child(&current.construct, construct, paths) {
            new!(SyntaxExpectationReason::StartNested { construct: child })
        } else if let Some(child) = external_start_construct(&current.construct, construct) {
            new!(SyntaxExpectationReason::StartNested { construct: child })
        } else {
            new!(SyntaxExpectationReason::ContinueCurrent {
                construct: construct.to_owned(),
            })
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn linked_contexts_match_all_vector_selectors() {
        let cases: Vec<(&str, Vec<Vec<SyntaxConstructContext>>)> = vec![
            (
                "inner prefix survives a root and an empty outer suffix",
                vec![
                    vec![context("text", 0), context("ek", 1), context("term", 2)],
                    vec![context("text", 0), context("ek", 1), context("sumti", 2)],
                ],
            ),
            (
                "divergent suffix stops at first mismatch",
                vec![
                    vec![
                        context("sumti", 0),
                        context("ek", 1),
                        context("term", 2),
                        context("term connection", 3),
                    ],
                    vec![
                        context("sumti connection", 4),
                        context("ek", 5),
                        context("bridi-tail", 6),
                        context("term connection", 3),
                    ],
                ],
            ),
            (
                "longest report suffix is not a prefix",
                vec![
                    vec![context("selbri", 0), context("ek", 1)],
                    vec![
                        context("sumti", 2),
                        context("ek", 1),
                        context("sumti connection", 3),
                    ],
                ],
            ),
            (
                "inner prefix uses vector order",
                vec![
                    vec![
                        context("sumti", 0),
                        context("ek", 1),
                        context("sumti connection", 2),
                    ],
                    vec![context("sumti", 0), context("ek", 1), context("selbri", 3)],
                ],
            ),
            (
                "missing descendant is not present",
                vec![
                    vec![context("sumti", 0), context("sumti connection", 1)],
                    vec![context("ek", 2), context("sumti connection", 1)],
                ],
            ),
            (
                "repeated names keep their spans",
                vec![
                    vec![
                        context("sumti", 0),
                        context("ek", 1),
                        context("term connection", 3),
                    ],
                    vec![
                        context("sumti", 0),
                        context("ek", 2),
                        context("term connection", 3),
                    ],
                ],
            ),
        ];
        for (name, paths) in cases {
            let linked = linked_paths(&paths);
            assert_eq!(
                linked.select_current_context(),
                vector_current_context(&paths),
                "{name}: current context"
            );
            assert_eq!(
                linked.select_outer_common_context_including_roots(),
                vector_outer_common_context(&paths),
                "{name}: outer context"
            );
            assert_eq!(
                linked.merged_context_names(),
                vector_merged_names(&paths),
                "{name}: merged names"
            );
            for limit in [1, 2, 3, usize::MAX] {
                assert_eq!(
                    linked.select_report_contexts(limit),
                    vector_report_contexts(&paths, limit),
                    "{name}: report contexts at {limit}"
                );
            }
            for descendant in ["ek", "sumti connection", "description"] {
                assert_eq!(
                    linked.immediate_child_under_current("term connection", descendant),
                    vector_immediate_child("term connection", descendant, &paths),
                    "{name}: immediate child of term connection above {descendant}"
                );
                let expected = vector_normalize_reason(descendant, &paths);
                assert_eq!(
                    normalize_expectation_reason(
                        new!(SyntaxExpectationReason::ContinueCurrent {
                            construct: descendant.to_owned(),
                        }),
                        &linked,
                    ),
                    expected,
                    "{name}: expectation reason for {descendant}"
                );
            }
        }
    }
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn real_context_failure_preserves_main_spans() {
        let source = "mi se mi .e";
        let words = jbotci_morphology::segment_words_with_modifiers(source).expect("valid words");
        let attempt = crate::parse_syntax_entry_with_recovery_indexed(
            crate::SyntaxParseEntry::Text,
            &words,
            &jbotci_source::IndexedSource::borrowed(source),
            &ParseOptions::default().with_error_context_depth(8),
        );
        let data!(SyntaxRecoveryParse::Recovered { parse }) = attempt.result.into_data() else {
            panic!("the input should recover");
        };
        let spans = parse
            .errors
            .iter()
            .map(|error| {
                let SyntaxError::Parse { contexts, .. } = error else {
                    panic!("expected syntax parse errors");
                };
                contexts
                    .iter()
                    .take(3)
                    .map(|context| {
                        (
                            context.construct.as_str(),
                            context.byte_start,
                            context.byte_end,
                        )
                    })
                    .collect::<Vec<_>>()
            })
            .collect::<Vec<_>>();
        assert_eq!(
            spans,
            [
                vec![
                    ("ek", 3, 8),
                    ("sumti connective", 3, 8),
                    ("sumti connection", 3, 8)
                ],
                vec![
                    ("sumti connective", 10, 11),
                    ("ek", 3, 11),
                    ("sumti connection", 3, 11),
                ],
            ]
        );
    }
}

#[cfg(test)]
mod rule_path_tests {
    use super::*;
    use crate::grammar::location::RuleInstance;

    #[requires(start < 20_000)]
    #[ensures(true)]
    fn frame(rule: &'static str, start: usize) -> SyntaxRuleFrame {
        SyntaxRuleFrame::new(
            RuleInstance::new(rule, TokenLocation::at_index(start, 20_000)),
            false,
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn chain(frames: &[SyntaxRuleFrame]) -> SharedStack<SyntaxRuleFrame> {
        let mut chain = SharedStack::empty();
        for frame in frames.iter().rev() {
            chain = chain.pushed(frame.clone());
        }
        chain
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn nested_moves_match_the_materialized_path() {
        let source = chain(&[
            frame("x1", 0),
            frame("x0", 1),
            frame("c2", 2),
            frame("c1", 3),
            frame("c0", 4),
        ]);
        let first_caller = chain(&[
            frame("b3", 5),
            frame("b2", 6),
            frame("b1", 7),
            frame("b0", 8),
        ]);
        let second_caller = chain(&[frame("d2", 9), frame("d1", 10), frame("d0", 11)]);
        let first = new!(RulePath::Chain(source)).moved(3, &first_caller);
        let second = first.moved(2, &second_caller);

        assert_eq!(second.len(), 7);
        assert_eq!(
            second.inner_to_outer().collect::<Vec<_>>(),
            [
                &frame("x1", 0),
                &frame("x0", 1),
                &frame("b3", 5),
                &frame("b2", 6),
                &frame("d2", 9),
                &frame("d1", 10),
                &frame("d0", 11),
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn pushes_pops_and_nested_moves_match_a_vector_model() {
        let mut seed = 0x9e37_79b9_u64;
        let mut random = move || {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed
        };
        for case in 0..40 {
            let mut path = RulePath::empty();
            let mut model = Vec::new();
            for step in 0..80 {
                let operation = if step < 8 {
                    0
                } else if (8..11).contains(&step) {
                    2
                } else {
                    random() % 3
                };
                match operation {
                    0 => {
                        let value = frame("frame", case * 80 + step);
                        path = path.pushed(value.clone());
                        model.insert(0, value);
                    }
                    1 if !model.is_empty() => {
                        path = path.popped();
                        model.remove(0);
                    }
                    1 => {}
                    _ => {
                        let caller_len = random() as usize % (model.len() + 3);
                        let caller_model = (0..random() as usize % 4)
                            .map(|index| frame("caller", case * 400 + step * 4 + index))
                            .collect::<Vec<_>>();
                        let caller = chain(&caller_model);
                        path = path.moved(caller_len, &caller);
                        if caller_len <= model.len() {
                            model.truncate(model.len() - caller_len);
                            model.extend(caller_model);
                        }
                    }
                }
                assert_eq!(path.len(), model.len(), "case {case}, step {step}");
                assert_eq!(
                    path.inner_to_outer().collect::<Vec<_>>(),
                    model.iter().collect::<Vec<_>>(),
                    "case {case}, step {step}"
                );
            }
        }
    }
}
