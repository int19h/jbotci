//! A strict attempt can discard its failures only when a fresh attempt owns the report.
//! Both paths need the logical position and extent for probes and memo replay.

use std::collections::HashMap;

use super::{
    FailureSite, ParserState, StrictSyntaxMemoKey, SyntaxMemoFailure, SyntaxParseError,
    TokenLocation,
};
use bityzba::{data, invariant, new, requires};

#[invariant(::Site(_) => true)]
#[invariant(::Report(error) => error.site().is_some())]
#[derive(Debug, Clone)]
pub(super) enum Failure<'tokens> {
    Site(FailureSite),
    Report(SyntaxParseError<'tokens>),
}

impl<'tokens> Failure<'tokens> {
    #[requires(true)]
    #[ensures(ret.site() == site)]
    #[ensures(ret.is_site_only() == state.disposable())]
    pub(super) fn at(
        state: &ParserState<'tokens>,
        site: FailureSite,
        report: impl FnOnce() -> SyntaxParseError<'tokens>,
    ) -> Self {
        if state.disposable() {
            #[cfg(test)]
            super::failure_tests::count(|work| work.sites += 1);
            new!(Failure::Site(site))
        } else {
            new!(Failure::Report(report().at_site(site)))
        }
    }

    #[requires(true)]
    #[ensures(ret == matches!(self.as_data(), data!(Failure::Site(_))))]
    pub(super) fn is_site_only(&self) -> bool {
        matches!(self.as_data(), data!(Failure::Site(_)))
    }

    #[requires(true)]
    #[ensures(ret.at <= ret.extent_end)]
    pub(super) fn site(&self) -> FailureSite {
        match self.as_data() {
            data!(Failure::Site(site)) => *site,
            data!(Failure::Report(error)) => error.site().expect("a parser failure has a site"),
        }
    }

    #[requires(true)]
    #[ensures(ret == self.site().at)]
    pub(super) fn failure_location(&self) -> TokenLocation {
        self.site().at
    }

    #[requires(true)]
    #[ensures(ret.site() == old(self.site()))]
    #[ensures(ret.is_site_only() == old(self.is_site_only()))]
    pub(super) fn map_report(
        self,
        update: impl FnOnce(SyntaxParseError<'tokens>) -> SyntaxParseError<'tokens>,
    ) -> Self {
        match self.into_data() {
            data!(Failure::Site(site)) => new!(Failure::Site(site)),
            data!(Failure::Report(error)) => new!(Failure::Report(update(error))),
        }
    }

    #[requires(self.is_site_only() == other.is_site_only())]
    #[ensures(ret.site() == old(self.site().max(other.site())))]
    pub(super) fn merge(self, other: Self) -> Self {
        match (self.into_data(), other.into_data()) {
            (data!(Failure::Site(left)), data!(Failure::Site(right))) => {
                new!(Failure::Site(left.max(right)))
            }
            (data!(Failure::Report(left)), data!(Failure::Report(right))) => {
                new!(Failure::Report(left.merge_for_parser(right)))
            }
            _ => unreachable!("alternatives belong to one attempt"),
        }
    }

    #[requires(self.is_site_only() == state.disposable())]
    #[ensures(true)]
    pub(super) fn abandon(self, state: &mut ParserState<'tokens>) {
        match self.into_data() {
            data!(Failure::Site(site)) => state.note_observed_failure_location(site.at),
            data!(Failure::Report(error)) => state.record_diagnostic_candidate(error),
        }
    }
}

/// Only the first untraced attempt and its private warning probes can use Sites.
/// A retry starts with a fresh table. Recovery tables always hold SyntaxMemoFailure.
#[invariant(::Sites(_) => true)]
#[invariant(::Reports(_) => true)]
#[derive(Debug, Clone)]
pub(super) enum StrictFailureMemo<'tokens> {
    Sites(HashMap<StrictSyntaxMemoKey, MemoSite>),
    Reports(HashMap<StrictSyntaxMemoKey, SyntaxMemoFailure<'tokens>>),
}

#[invariant(start_location <= exit_location)]
#[invariant(start_location <= observed_failure_upper_bound)]
#[invariant(site.extent_end <= *observed_failure_upper_bound)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) struct MemoSite {
    pub start_location: TokenLocation,
    pub exit_location: TokenLocation,
    pub site: FailureSite,
    pub observed_failure_upper_bound: TokenLocation,
}

impl<'tokens> StrictFailureMemo<'tokens> {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn len(&self) -> usize {
        match self {
            Self::Sites(table) => table.len(),
            Self::Reports(table) => table.len(),
        }
    }

    #[requires(true)]
    #[ensures(ret -> self.len() > 0)]
    pub(super) fn contains_key(&self, key: &StrictSyntaxMemoKey) -> bool {
        match self {
            Self::Sites(table) => table.contains_key(key),
            Self::Reports(table) => table.contains_key(key),
        }
    }

    #[requires(matches!(self, Self::Reports(_)))]
    #[ensures(ret.len() == self.len())]
    pub(super) fn reports(&self) -> &HashMap<StrictSyntaxMemoKey, SyntaxMemoFailure<'tokens>> {
        let Self::Reports(table) = self else {
            unreachable!("a disposable attempt cannot supply a report")
        };
        table
    }
}
