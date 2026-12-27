use bityzba::{invariant, requires};

use super::parser_core::SimpleSpan;

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct TokenLocation {
    index: usize,
}

impl TokenLocation {
    #[requires(index <= token_count)]
    #[ensures(ret.index == index)]
    pub(super) fn at_index(index: usize, token_count: usize) -> Self {
        let _ = token_count;
        Self { index }
    }

    #[requires(true)]
    #[ensures(ret.index == token_count)]
    pub(super) fn eof(token_count: usize) -> Self {
        Self { index: token_count }
    }

    #[requires(self.index < token_count)]
    #[ensures(ret.index == self.index + 1)]
    pub(super) fn next(self, token_count: usize) -> Self {
        Self::at_index(self.index + 1, token_count)
    }

    #[requires(true)]
    #[ensures(ret == self.index)]
    pub(super) fn as_index(self) -> usize {
        self.index
    }
}

/// The two parser locations associated with one completion request.
#[invariant(sentinel.as_index().checked_add(1) == Some(eof.as_index()))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct CompletionCut {
    sentinel: TokenLocation,
    eof: TokenLocation,
}

impl CompletionCut {
    #[requires(token_count > 0)]
    #[ensures(ret.eof() == TokenLocation::eof(token_count))]
    pub(super) fn new(token_count: usize) -> Self {
        bityzba::new!(CompletionCut {
            sentinel: TokenLocation::at_index(token_count - 1, token_count),
            eof: TokenLocation::eof(token_count),
        })
    }

    #[requires(true)]
    #[ensures(ret == self.sentinel)]
    pub(super) fn sentinel(self) -> TokenLocation {
        self.sentinel
    }

    #[requires(true)]
    #[ensures(ret == self.eof)]
    pub(super) fn eof(self) -> TokenLocation {
        self.eof
    }

    #[requires(true)]
    #[ensures(ret == (at == self.sentinel))]
    pub(super) fn is_sentinel_token(self, at: TokenLocation) -> bool {
        at == self.sentinel
    }

    #[requires(true)]
    #[ensures(ret == (at == self.sentinel || at == self.eof))]
    pub(super) fn contains(self, at: TokenLocation) -> bool {
        self.is_sentinel_token(at) || at == self.eof
    }
}

#[invariant(!rule.is_empty())]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct RuleInstance {
    pub rule: &'static str,
    pub start: TokenLocation,
}

impl RuleInstance {
    #[requires(!rule.is_empty())]
    #[ensures(ret.rule == rule && ret.start == start)]
    pub(super) fn new(rule: &'static str, start: TokenLocation) -> Self {
        bityzba::new!(RuleInstance { rule, start })
    }
}

#[invariant(at <= extent_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FailureSite {
    pub at: TokenLocation,
    pub extent_end: TokenLocation,
}

impl FailureSite {
    #[requires(at <= extent_end)]
    #[ensures(ret.at == at && ret.extent_end == extent_end)]
    pub(super) fn new(at: TokenLocation, extent_end: TokenLocation) -> Self {
        bityzba::new!(FailureSite { at, extent_end })
    }
}

#[invariant(true)]
pub(crate) struct ProbeSuccess<O> {
    pub value: O,
    pub span: SimpleSpan,
    pub end_location: TokenLocation,
}
