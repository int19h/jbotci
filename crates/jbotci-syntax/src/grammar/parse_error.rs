#[allow(unused_imports)]
use bityzba::{data, ensures, expensive_ensures, invariant, new, requires};
use std::{
    borrow::Cow,
    fmt,
    hash::{Hash, Hasher},
    ops::{Deref, DerefMut},
    rc::Rc,
    sync::Arc,
};

use rustc_hash::FxHasher;

use super::parser_core::{Error, LabelError, MaybeRef, RichPattern, RichReason};
use super::{Span, SyntaxContextFrame, SyntaxRuleFrame, Token};
use crate::{
    SyntaxConstructContext, SyntaxExpectation, SyntaxExpectationReason,
    SyntaxExpectationReasonData, SyntaxExpectedToken, SyntaxExpectedTokenData,
    syntax_construct_depth, syntax_construct_is_descendant_of,
    syntax_construct_is_diagnostic_context, syntax_construct_is_known, syntax_construct_is_root,
    syntax_construct_parent, syntax_immediate_child_under,
};

type SyntaxRichReason<'tokens> = RichReason<'tokens, Token, Cow<'static, str>>;

/// A copy-on-write vector that does not allocate for the overwhelmingly common
/// empty case. Parser errors are persistent memo payloads, and enriching one
/// clone with a context must not deep-clone every unrelated vector in the
/// error snapshot.
#[invariant(true)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct SharedVec<T> {
    values: Option<Rc<Vec<T>>>,
}

impl<T> SharedVec<T> {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    fn empty() -> Self {
        Self { values: None }
    }

    #[requires(true)]
    #[ensures(ret.len() == old(values.len()))]
    fn from_vec(values: Vec<T>) -> Self {
        if values.is_empty() {
            Self::empty()
        } else {
            Self {
                values: Some(Rc::new(values)),
            }
        }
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
#[invariant(head.is_some() == (*len > 0))]
#[derive(Clone)]
pub(super) struct SharedStack<T> {
    head: Option<Rc<SharedStackNode<T>>>,
    len: usize,
}

#[invariant(true)]
struct SharedStackNode<T> {
    value: T,
    parent: Option<Rc<SharedStackNode<T>>>,
}

#[invariant(true)]
struct SharedStackIter<'a, T> {
    next: Option<&'a SharedStackNode<T>>,
}

impl<T> SharedStack<T> {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    pub(super) fn empty() -> Self {
        new!(SharedStack { head: None, len: 0 })
    }

    #[requires(true)]
    #[ensures(ret.len() == self.len() + 1)]
    pub(super) fn pushed(&self, value: T) -> Self {
        new!(SharedStack {
            head: Some(Rc::new(SharedStackNode {
                value,
                parent: self.head.clone(),
            })),
            len: self.len + 1,
        })
    }

    #[requires(!self.is_empty())]
    #[ensures(ret.len() + 1 == self.len())]
    pub(super) fn popped(&self) -> Self {
        let head = self.head.as_ref().expect("shared stack is non-empty");
        new!(SharedStack {
            head: head.parent.clone(),
            len: self.len - 1,
        })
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
        SharedStackIter {
            next: self.head.as_deref(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn len(&self) -> usize {
        self.len
    }

    /// The values from the innermost to the outermost.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn inner_to_outer(&self) -> impl Iterator<Item = &T> {
        self.iter_inner_to_outer()
    }

    /// The stack with its `base_len` outermost values replaced by `new_base`.
    ///
    /// A memoized rule records stacks that extend the stack of the caller that first
    /// evaluated it. Moving such a stack onto the stack of another caller gives the stack
    /// that evaluating the rule under that caller would give. A stack shorter than
    /// `base_len` does not extend that caller, and it stays as it is.
    #[requires(true)]
    #[ensures(self.len() >= base_len -> ret.len() == new_base.len() + (self.len() - base_len))]
    #[ensures(self.len() < base_len -> ret.len() == self.len())]
    pub(super) fn rebased(&self, base_len: usize, new_base: &Self) -> Self
    where
        T: Clone,
    {
        if self.len < base_len {
            return self.clone();
        }
        let suffix = self
            .iter_inner_to_outer()
            .take(self.len - base_len)
            .collect::<Vec<_>>();
        let mut stack = new_base.clone();
        for value in suffix.into_iter().rev() {
            stack = stack.pushed(value.clone());
        }
        stack
    }

    #[requires(true)]
    #[ensures(ret == (self.len() == 0))]
    pub(super) fn is_empty(&self) -> bool {
        self.len == 0
    }
}

impl<T> Default for SharedStack<T> {
    #[requires(true)]
    #[ensures(ret.is_empty())]
    fn default() -> Self {
        Self::empty()
    }
}

impl<T: PartialEq> PartialEq for SharedStack<T> {
    #[requires(true)]
    #[ensures(true)]
    fn eq(&self, other: &Self) -> bool {
        if self.len() != other.len() {
            return false;
        }
        let mut left = self.head.as_ref();
        let mut right = other.head.as_ref();
        while let (Some(left_node), Some(right_node)) = (left, right) {
            if Rc::ptr_eq(left_node, right_node) {
                return true;
            }
            if left_node.value != right_node.value {
                return false;
            }
            left = left_node.parent.as_ref();
            right = right_node.parent.as_ref();
        }
        left.is_none() && right.is_none()
    }
}

impl<T: Eq> Eq for SharedStack<T> {}

impl<T: Hash> Hash for SharedStack<T> {
    #[requires(true)]
    #[ensures(true)]
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.len().hash(state);
        let mut node = self.head.as_ref();
        while let Some(current) = node {
            current.value.hash(state);
            node = current.parent.as_ref();
        }
    }
}

impl<T: fmt::Debug> fmt::Debug for SharedStack<T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("SharedStack")
            .field("head", &self.head)
            .field("len", &self.len)
            .finish()
    }
}

impl<T: fmt::Debug> fmt::Debug for SharedStackNode<T> {
    #[requires(true)]
    #[ensures(true)]
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        // `debug_struct` keeps alternate formatting. Each parent grows the stack.
        jbotci_tree::with_tree_stack(|| {
            formatter
                .debug_struct("SharedStackNode")
                .field("value", &self.value)
                .field("parent", &self.parent)
                .finish()
        })
    }
}

/// The parent chain is one link per parser frame.
///
/// The destructor is on the data. A move of the data keeps that destructor.
/// The walk follows unique links on a heap loop. A shared tail stays with its other owners.
/// The last owner walks the rest of the chain the same way.
impl<T> Drop for SharedStackData<T> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.len = 0;
        let mut head = self.head.take();
        while let Some(node) = head {
            match Rc::try_unwrap(node) {
                Ok(mut data) => head = data.parent.take(),
                Err(shared) => {
                    drop(shared);
                    break;
                }
            }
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

#[invariant(true)]
#[derive(Debug, Clone)]
pub(super) struct SyntaxParseError<'tokens> {
    data: Rc<SyntaxParseErrorData<'tokens>>,
}

#[invariant(true)]
#[derive(Debug, Clone)]
pub(super) struct SyntaxParseErrorData<'tokens> {
    span: Span,
    /// The logical token position (the parser cursor index) at which the parser reported the
    /// failure, or `None` for an error that the parser did not create, such as a report-level
    /// error. Dialect expansion can give several tokens the same source span, so the span
    /// start alone does not identify the position.
    position: Option<usize>,
    /// Whether the primary failure is a refusal: a negative probe (`not`) matched, so what
    /// was found is not allowed here. The refusal itself expects nothing, and the refused
    /// construct is not something to write. Its expectation groups are only those that
    /// other alternatives at the same position contributed through the union, and a label
    /// applies to them as to any group.
    refusal: bool,
    reason: SyntaxRichReason<'tokens>,
    expected_groups: SharedVec<ExpectedTokenGroup>,
    context_paths: SharedVec<Vec<SyntaxConstructContext>>,
    found: Option<SyntaxFound>,
    custom_kind: Option<SyntaxParseCustomKind>,
    active_contexts: SharedStack<SyntaxContextFrame>,
    active_rule_contexts: SharedStack<SyntaxRuleFrame>,
    preferred_context_hint: Option<SyntaxConstructContext>,
    same_position_branches: SharedVec<Arc<SyntaxParseError<'tokens>>>,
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
        Rc::make_mut(&mut self.data)
    }
}

#[invariant(true)]
#[invariant(::Token(token) => match token.as_indicators().as_data() {
    data!(crate::tree::WithIndicators::Plain(word_like))
    | data!(crate::tree::WithIndicators::Emphasized { word_like, .. }) => match word_like.as_data() {
        data!(jbotci_morphology::WordLike::PlainWord(word)) => word.span().char_len() > 0,
        data!(jbotci_morphology::WordLike::QuotedWord { word, .. })
        | data!(jbotci_morphology::WordLike::SelmahoQuotedWord { word, .. })
        | data!(jbotci_morphology::WordLike::DelimitedNonLojbanQuote { zoi: word, .. })
        | data!(jbotci_morphology::WordLike::QuotedWords { lohu: word, .. })
        | data!(jbotci_morphology::WordLike::ReplacementQuote { lehai: word, .. })
        | data!(jbotci_morphology::WordLike::DelimitedWordQuote { marker: word, .. })
        | data!(jbotci_morphology::WordLike::LerfuWord { bu: word, .. })
        | data!(jbotci_morphology::WordLike::ZeiCompound { right: word, .. }) => word.span().char_len() > 0,
    },
    data!(crate::tree::WithIndicators::WithIndicator { indicator, .. }) => indicator.span().char_len() > 0,
}, "found syntax token must cover source bytes")]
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

#[invariant(!tokens.is_empty())]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct ExpectedTokenGroup {
    tokens: Arc<[SyntaxExpectedToken]>,
    reason: Option<SyntaxExpectationReason>,
}

impl ExpectedTokenGroup {
    #[requires(!tokens.is_empty())]
    #[ensures(!ret.tokens.is_empty())]
    fn new(tokens: Arc<[SyntaxExpectedToken]>) -> Self {
        new!(ExpectedTokenGroup {
            tokens,
            reason: None,
        })
    }

    #[requires(!tokens.is_empty())]
    #[ensures(!ret.tokens.is_empty())]
    fn from_vec(tokens: Vec<SyntaxExpectedToken>) -> Self {
        Self::new(Arc::from(tokens))
    }

    #[requires(!tokens.is_empty())]
    #[ensures(!ret.tokens.is_empty())]
    fn with_optional_reason(
        tokens: Arc<[SyntaxExpectedToken]>,
        reason: Option<SyntaxExpectationReason>,
    ) -> Self {
        new!(ExpectedTokenGroup { tokens, reason })
    }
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
            position: None,
            refusal: false,
            reason: RichReason::Custom(Cow::Owned(message)),
            expected_groups: SharedVec::empty(),
            context_paths: empty_context_paths(),
            found: None,
            custom_kind: None,
            active_contexts: SharedStack::empty(),
            active_rule_contexts: SharedStack::empty(),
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
            position: None,
            refusal: false,
            reason: unexpected_input_error(),
            expected_groups: SharedVec::from_vec(vec![ExpectedTokenGroup::new(tokens)]),
            context_paths: empty_context_paths(),
            found: None,
            custom_kind: None,
            active_contexts: SharedStack::empty(),
            active_rule_contexts: SharedStack::empty(),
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
            position: None,
            refusal: true,
            reason: unexpected_input_error(),
            expected_groups: SharedVec::empty(),
            context_paths: empty_context_paths(),
            found: Some(found),
            custom_kind: None,
            active_contexts: SharedStack::empty(),
            active_rule_contexts: SharedStack::empty(),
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
            position: None,
            refusal: false,
            reason: unexpected_input_error(),
            expected_groups: SharedVec::from_vec(vec![ExpectedTokenGroup::new(tokens)]),
            context_paths: empty_context_paths(),
            found: Some(found),
            custom_kind: None,
            active_contexts: SharedStack::empty(),
            active_rule_contexts: SharedStack::empty(),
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

    /// The logical token position of the failure; see `SyntaxParseErrorData::position`.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn position(&self) -> Option<usize> {
        self.position
    }

    /// Records the logical token position at which the parser reports this failure.
    #[requires(true)]
    #[ensures(ret.position() == Some(position))]
    pub(super) fn at_position(mut self, position: usize) -> Self {
        self.position = Some(position);
        self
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
        let contexts = merged_context_names(&self.context_paths);
        for group in &self.expected_groups {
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
        select_current_context(&self.context_paths)
    }

    #[requires(true)]
    #[ensures(ret.len() <= limit)]
    pub(super) fn report_contexts(&self, limit: usize) -> Vec<SyntaxConstructContext> {
        if limit == 0 {
            return Vec::new();
        }
        let mut contexts = select_report_contexts(&self.context_paths, usize::MAX);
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
        select_current_context(&self.context_paths)
            .or_else(|| select_outer_common_context_including_roots(&self.context_paths))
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
        append_unique_groups(&mut merged.expected_groups, other.expected_groups);
        append_unique_context_paths(&mut merged.context_paths, other.context_paths);
        let merged_found = std::mem::take(&mut merged.found);
        merged.found = merge_optional_equal(merged_found, other.found);
        merged.custom_kind = merge_optional_equal(merged.custom_kind, other.custom_kind);
        merged.preferred_context_hint = preferred_context_hint;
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
        self
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn with_active_rule_contexts(
        mut self,
        contexts: SharedStack<SyntaxRuleFrame>,
    ) -> Self {
        if self.active_rule_contexts.len() <= contexts.len() {
            self.active_rule_contexts = contexts;
        }
        self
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
        self.active_rule_contexts = self.active_rule_contexts.rebased(caller_len, caller);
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
            && self.active_contexts == other.active_contexts
    }

    #[requires(true)]
    #[ensures(ret.is_some() == self.same_position_branches.is_empty())]
    pub(super) fn report_content_hash_for_dedup(&self) -> Option<u64> {
        if !self.same_position_branches.is_empty() {
            return None;
        }
        let mut hasher = FxHasher::default();
        self.span.hash(&mut hasher);
        self.expected_groups.hash(&mut hasher);
        self.context_paths.hash(&mut hasher);
        self.custom_kind.hash(&mut hasher);
        for context in self.active_contexts.iter_inner_to_outer() {
            context.construct().hash(&mut hasher);
            context.byte_start().hash(&mut hasher);
        }
        Some(hasher.finish())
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
            position: None,
            refusal: false,
            reason,
            expected_groups,
            context_paths: empty_context_paths(),
            found: Some(syntax_found),
            custom_kind: None,
            active_contexts: SharedStack::empty(),
            active_rule_contexts: SharedStack::empty(),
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
                for group in &mut self.expected_groups {
                    if group.reason.is_none() {
                        *group = group.clone().with_data(data! {
                            reason: Some(start_nested_reason(&construct)),
                        });
                    }
                }
            }
        } else if let Some(token) = syntax_expected_token_from_rich_pattern(&pattern) {
            let reason = context_from_rich_pattern(&pattern)
                .map(|construct| start_nested_reason(&construct));
            self.expected_groups
                .make_mut()
                .push(ExpectedTokenGroup::with_optional_reason(
                    Arc::from(vec![token]),
                    reason,
                ));
        }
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
            for group in &mut self.expected_groups {
                apply_context_to_group(group, &context.construct);
            }
            push_context_to_paths(&mut self.context_paths, context);
        }
    }
}

#[requires(true)]
#[ensures(ret.iter().all(|group| !group.tokens.is_empty()))]
fn expected_token_groups_from_labels<'tokens, L>(labels: Vec<L>) -> SharedVec<ExpectedTokenGroup>
where
    L: TryInto<RichPattern<'tokens>>,
{
    SharedVec::from_vec(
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

#[requires(!context.is_empty())]
#[ensures(true)]
fn apply_context_to_group(group: &mut ExpectedTokenGroup, context: &str) {
    let reason = match &group.reason {
        Some(reason) => match reason.as_data() {
            data!(SyntaxExpectationReason::EndThenStart { starts, ends })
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
        *group = group.clone().with_data(data! {
            reason: Some(reason),
        });
    }
}

#[requires(true)]
#[ensures(true)]
fn is_end_of_input_token(token: &SyntaxExpectedToken) -> bool {
    matches!(token.as_data(), data!(SyntaxExpectedToken::EndOfInput))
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
    paths: &[Vec<SyntaxConstructContext>],
) -> SyntaxExpectationReason {
    let Some(current_context) = select_current_context(paths) else {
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
    paths: &[Vec<SyntaxConstructContext>],
) -> Option<String> {
    if current == descendant {
        return None;
    }
    immediate_child_from_context_paths(current, descendant, paths)
        .or_else(|| syntax_immediate_child_under(current, descendant))
        .or_else(|| immediate_child_under_forethought_parent(current, descendant))
}

#[requires(!current.is_empty())]
#[requires(!descendant.is_empty())]
#[ensures(ret.as_ref().is_none_or(|child| !child.is_empty()))]
fn immediate_child_under_forethought_parent(current: &str, descendant: &str) -> Option<String> {
    if !current.starts_with("forethought ") {
        return None;
    }
    let parent = syntax_construct_parent(current)?;
    syntax_immediate_child_under(parent, descendant)
}

#[requires(!current.is_empty())]
#[requires(!descendant.is_empty())]
#[ensures(ret.as_ref().is_none_or(|child| !child.is_empty()))]
fn immediate_child_from_context_paths(
    current: &str,
    descendant: &str,
    paths: &[Vec<SyntaxConstructContext>],
) -> Option<String> {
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
    None
}

#[requires(true)]
#[ensures(ret.is_empty())]
fn empty_context_paths() -> SharedVec<Vec<SyntaxConstructContext>> {
    SharedVec::empty()
}

#[requires(true)]
#[ensures(true)]
fn select_parser_error<'tokens>(
    left: SyntaxParseError<'tokens>,
    right: SyntaxParseError<'tokens>,
) -> SyntaxParseError<'tokens> {
    match compare_failure_positions(&left, &right) {
        std::cmp::Ordering::Greater => right,
        std::cmp::Ordering::Less => left,
        std::cmp::Ordering::Equal if left.same_report_content(&right) => left,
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
            let groups = std::mem::take(&mut other.expected_groups);
            append_unique_groups(&mut selected.expected_groups, groups);
            selected
        }
    }
}

/// How the failure position of `later` compares with that of `earlier`: `Greater` when
/// `later` is further in. Two errors that both carry a logical token position compare by it,
/// because tokens that dialect expansion created share a source span. Otherwise the span
/// starts decide.
#[requires(true)]
#[ensures(true)]
fn compare_failure_positions(
    earlier: &SyntaxParseError<'_>,
    later: &SyntaxParseError<'_>,
) -> std::cmp::Ordering {
    match (earlier.position, later.position) {
        (Some(earlier), Some(later)) => later.cmp(&earlier),
        _ => later.span.start.cmp(&earlier.span.start),
    }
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
    left.active_contexts = deeper_active_context_stack(left.active_contexts, right.active_contexts);
    append_unique_groups(&mut left.expected_groups, right.expected_groups);
    append_unique_context_paths(&mut left.context_paths, right.context_paths);
    left.found = merge_optional_equal(left.found, right.found);
    left.custom_kind = merge_optional_equal(left.custom_kind, right.custom_kind);
    left.preferred_context_hint = preferred_context_hint;
    left.same_position_branches = SharedVec::empty();
    SyntaxParseError::from_data(left)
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
fn push_context_to_paths(
    paths: &mut SharedVec<Vec<SyntaxConstructContext>>,
    context: SyntaxConstructContext,
) {
    let paths = paths.make_mut();
    if paths.is_empty() {
        paths.push(Vec::new());
    }
    for path in paths {
        path.push(context.clone());
    }
}

#[requires(true)]
#[ensures(true)]
fn append_unique_context_paths(
    target: &mut SharedVec<Vec<SyntaxConstructContext>>,
    source: SharedVec<Vec<SyntaxConstructContext>>,
) {
    let source = source.into_vec();
    let target = target.make_mut();
    if source.is_empty() {
        if !target.is_empty() && !target.iter().any(Vec::is_empty) {
            target.push(Vec::new());
        }
        return;
    }
    if target.is_empty() {
        target.push(Vec::new());
    }
    for path in source {
        if !target.contains(&path) {
            target.push(path);
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn merged_context_names(paths: &[Vec<SyntaxConstructContext>]) -> Vec<String> {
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

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
fn select_current_context(paths: &[Vec<SyntaxConstructContext>]) -> Option<SyntaxConstructContext> {
    select_shared_innermost_context(paths).or_else(|| select_outer_common_context(paths))
}

#[requires(true)]
#[ensures(ret.len() <= limit)]
fn select_report_contexts(
    paths: &[Vec<SyntaxConstructContext>],
    limit: usize,
) -> Vec<SyntaxConstructContext> {
    if limit == 0 || paths.is_empty() {
        return Vec::new();
    }
    if let Some(current_context) = select_current_context(paths)
        && let Some(path) = report_path_from_current_context(paths, &current_context)
    {
        return normalize_report_contexts(path, limit);
    }
    let prefix_len = common_innermost_prefix_len(paths);
    let selected = if prefix_len > 0 {
        paths[0][..prefix_len].to_vec()
    } else {
        common_outer_suffix(paths)
    };
    normalize_report_contexts(selected, limit)
}

#[requires(true)]
#[ensures(true)]
fn report_path_from_current_context(
    paths: &[Vec<SyntaxConstructContext>],
    current_context: &SyntaxConstructContext,
) -> Option<Vec<SyntaxConstructContext>> {
    let mut selected = None::<Vec<SyntaxConstructContext>>;
    for path in paths {
        let Some(index) = path
            .iter()
            .position(|context| context == current_context)
            .or_else(|| {
                path.iter()
                    .position(|context| context.construct == current_context.construct)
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
    selected
}

#[requires(true)]
#[ensures(ret.len() <= limit)]
fn normalize_report_contexts(
    contexts: Vec<SyntaxConstructContext>,
    limit: usize,
) -> Vec<SyntaxConstructContext> {
    contexts
        .into_iter()
        .filter(|context| !syntax_construct_is_root(&context.construct))
        .fold(Vec::new(), |mut contexts, context| {
            if !contexts.contains(&context) && contexts.len() < limit {
                contexts.push(context);
            }
            contexts
        })
}

#[requires(!paths.is_empty())]
#[ensures(ret <= paths.iter().map(Vec::len).min().unwrap_or(0))]
fn common_innermost_prefix_len(paths: &[Vec<SyntaxConstructContext>]) -> usize {
    let shortest_path_len = paths.iter().map(Vec::len).min().unwrap_or(0);
    let mut len = 0;
    for index in 0..shortest_path_len {
        let candidate = &paths[0][index];
        if paths.iter().all(|path| path.get(index) == Some(candidate)) {
            len += 1;
        } else {
            break;
        }
    }
    len
}

#[requires(!paths.is_empty())]
#[ensures(true)]
fn common_outer_suffix(paths: &[Vec<SyntaxConstructContext>]) -> Vec<SyntaxConstructContext> {
    let shortest_path_len = paths.iter().map(Vec::len).min().unwrap_or(0);
    let mut contexts = Vec::new();
    for outer_index in 0..shortest_path_len {
        let candidate = &paths[0][paths[0].len() - 1 - outer_index];
        if paths
            .iter()
            .all(|path| path.get(path.len() - 1 - outer_index) == Some(candidate))
        {
            contexts.push(candidate.clone());
        } else {
            break;
        }
    }
    contexts.reverse();
    contexts
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
fn select_shared_innermost_context(
    paths: &[Vec<SyntaxConstructContext>],
) -> Option<SyntaxConstructContext> {
    let selected = paths.first()?.first()?;
    if syntax_construct_is_root(&selected.construct) {
        return None;
    }
    if paths.iter().all(|path| path.first() == Some(selected)) {
        Some(selected.clone())
    } else {
        None
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
fn select_outer_common_context(
    paths: &[Vec<SyntaxConstructContext>],
) -> Option<SyntaxConstructContext> {
    let selected = select_outer_common_context_including_roots(paths)?;
    if syntax_construct_is_root(&selected.construct) {
        None
    } else {
        Some(selected)
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|context| !context.construct.is_empty()))]
fn select_outer_common_context_including_roots(
    paths: &[Vec<SyntaxConstructContext>],
) -> Option<SyntaxConstructContext> {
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
    selected.cloned()
}

#[requires(true)]
#[ensures(true)]
fn append_unique_groups(
    target: &mut SharedVec<ExpectedTokenGroup>,
    source: SharedVec<ExpectedTokenGroup>,
) {
    let target = target.make_mut();
    for group in source.into_vec() {
        if !group.tokens.is_empty() && !target.contains(&group) {
            target.push(group);
        }
    }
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
    use bityzba::{ensures, invariant, requires};
    use std::rc::Rc;

    use super::*;

    #[invariant(true)]
    #[derive(Debug)]
    struct DerivedSharedStack<T> {
        head: Option<Rc<DerivedSharedStackNode<T>>>,
        len: usize,
    }

    #[allow(dead_code)]
    #[invariant(true)]
    #[derive(Debug)]
    struct DerivedSharedStackNode<T> {
        value: T,
        parent: Option<Rc<DerivedSharedStackNode<T>>>,
    }

    #[requires(true)]
    #[ensures(true)]
    fn push_derived(stack: &DerivedSharedStack<u32>, value: u32) -> DerivedSharedStack<u32> {
        DerivedSharedStack {
            head: Some(Rc::new(DerivedSharedStackNode {
                value,
                parent: stack.head.clone(),
            })),
            len: stack.len + 1,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_shared_stack_debug(actual: &SharedStack<u32>, derived: &DerivedSharedStack<u32>) {
        let compact = format!("{derived:?}")
            .replace("DerivedSharedStackNode", "SharedStackNode")
            .replace("DerivedSharedStack", "SharedStack");
        let pretty = format!("{derived:#?}")
            .replace("DerivedSharedStackNode", "SharedStackNode")
            .replace("DerivedSharedStack", "SharedStack");
        assert_eq!(
            format!("{actual:?}"),
            compact,
            "compact len {}",
            actual.len()
        );
        assert_eq!(
            format!("{actual:#?}"),
            pretty,
            "pretty len {}",
            actual.len()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_shared_stack_drops_on_the_default_test_stack() {
        let mut stack = SharedStack::<usize>::empty();
        for index in 0..512 {
            stack = stack.pushed(index);
        }
        assert_eq!(stack.len(), 512);
        drop(stack);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn deep_shared_stack_equality_stays_on_the_default_test_stack() {
        let mut left = SharedStack::<u32>::empty();
        let mut right = SharedStack::<u32>::empty();
        for index in 0..16_384u32 {
            left = left.pushed(index);
            right = right.pushed(index);
        }
        assert_eq!(left, right);
        assert_ne!(left, right.popped());
        let shared = left.popped();
        let first = shared.pushed(7);
        let second = shared.pushed(7);
        assert_eq!(first, second);
        assert_eq!(first, first);
        let mut left_hash = std::collections::hash_map::DefaultHasher::new();
        let mut right_hash = std::collections::hash_map::DefaultHasher::new();
        left.hash(&mut left_hash);
        right.hash(&mut right_hash);
        assert_eq!(left_hash.finish(), right_hash.finish());
        let rendered = format!("{first:?}");
        assert!(rendered.starts_with("SharedStack { head: Some(SharedStackNode { value: 7"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn shared_stack_debug_matches_derived_output() {
        let mut actual = SharedStack::<u32>::empty();
        let mut derived = DerivedSharedStack { head: None, len: 0 };
        assert_shared_stack_debug(&actual, &derived);

        actual = actual.pushed(1);
        derived = push_derived(&derived, 1);
        assert_shared_stack_debug(&actual, &derived);

        actual = actual.pushed(2);
        derived = push_derived(&derived, 2);
        actual = actual.pushed(3);
        derived = push_derived(&derived, 3);
        assert_shared_stack_debug(&actual, &derived);
    }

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
        let mut shallow = SyntaxParseError::expected(Span::from(4..6), vec![named_token("lo")]);
        in_context(&mut shallow, "text");
        let mut deep = SyntaxParseError::expected(Span::from(4..6), vec![named_token("le")]);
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
        let stored = SyntaxParseError::expected(Span::from(4..6), vec![named_token("lo")]);
        let mut replayed = stored.clone();

        let stored_hash = stored
            .report_content_hash_for_dedup()
            .expect("branch-free errors have a report-content hash");
        in_context(&mut replayed, "sumti");

        assert_eq!(stored.report_content_hash_for_dedup(), Some(stored_hash));
        assert_ne!(replayed.report_content_hash_for_dedup(), Some(stored_hash));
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
        let mut first = SyntaxParseError::expected(Span::from(4..6), vec![named_token("lo")]);
        label_with(&mut first, "sumti");
        let mut second = SyntaxParseError::expected(Span::from(4..6), vec![named_token("broda")]);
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
            let mut error = SyntaxParseError::expected(Span::from(4..6), vec![named_token("le")]);
            in_context(&mut error, "sumti");
            error
        };
        let shallower = || {
            let mut error = SyntaxParseError::expected(Span::from(4..6), vec![named_token("lo")]);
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
        let mut tie_left = SyntaxParseError::expected(Span::from(4..6), vec![named_token("lo")]);
        in_context(&mut tie_left, "sumti");
        let mut tie_right = SyntaxParseError::expected(Span::from(4..6), vec![named_token("le")]);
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
            let mut error = SyntaxParseError::expected(Span::from(4..6), vec![named_token(token)]);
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
        let mut near = SyntaxParseError::expected(Span::from(4..6), vec![named_token("lo")]);
        label_with(&mut near, "sumti");
        let mut far = SyntaxParseError::expected(Span::from(8..10), vec![named_token("broda")]);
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
            SyntaxParseError::expected(Span::from(4..6), vec![named_token("lo")]).at_position(1);
        label_with(&mut earlier, "sumti");
        let mut later =
            SyntaxParseError::expected(Span::from(4..6), vec![named_token("su'u")]).at_position(2);
        label_with(&mut later, "selbri");

        for merged in [
            earlier.clone().merge_for_parser(later.clone()),
            later.clone().merge_for_parser(earlier.clone()),
        ] {
            assert_eq!(merged.position(), Some(2));
            assert_eq!(merged.expectations().len(), 1);
        }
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
