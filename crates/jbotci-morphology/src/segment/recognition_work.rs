//! Work recorded across all morphology calls in one test request.

use std::cell::{Cell, RefCell};
use std::collections::{BTreeMap, BTreeSet};

use bityzba::{invariant, requires};

#[invariant(true)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum RecognizerKind {
    Nucleus,
    RangeFacts,
    ExplicitStress,
    SyllableFlags,
    SyllableEnds,
    ImplicitStress,
    NucleusStressTail,
    HyphenStressTail,
    ConsonantalChain,
    HeadEndpoints,
    HeadEligibility,
    HeadTail,
    TwoSyllableLookahead,
    ExtendedRafsi,
    StressedInitialRafsi,
    RafsiPrefix,
    GreedyRafsi,
    GreedyRafsiLanding,
    LujvoDecomposition,
    NameDecomposition,
    CmavoForm,
    CmavoTail,
    WholeWord,
    PrefixWord,
    CvcyCore,
    WordShape,
    SourceCandidate,
    WordBoundary,
    IndicatorBoundary,
    Quote,
    Eraser,
    Emission,
    MemoizedBody,
}

#[invariant(true)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum Operation {
    Evaluate,
    Read,
    Follow,
    VisitCandidate,
    CompareEndpoint,
    RetainEndpoint,
    AllocatePath,
    Bond,
    Emit,
}

#[invariant(true)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct WorkKey {
    recognizer: RecognizerKind,
    operation: Operation,
}

#[invariant(true)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(super) struct OwnerId {
    sequence: usize,
    length: usize,
}

#[invariant(end <= lookahead)]
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd)]
struct Context {
    end: usize,
    lookahead: usize,
}

#[invariant(true)]
#[derive(Default)]
struct Reached {
    starts: BTreeSet<usize>,
    contexts: BTreeSet<Context>,
}

#[invariant(total.get() <= *limit)]
struct RequestWork {
    counts: RefCell<BTreeMap<WorkKey, u64>>,
    total: Cell<u64>,
    limit: u64,
    owners: RefCell<BTreeMap<OwnerId, Reached>>,
}

#[requires(true)]
#[ensures(true)]
pub(super) fn owner(length: usize) -> OwnerId {
    let sequence = NEXT_OWNER.with(|next| {
        let sequence = next.get();
        next.set(sequence + 1);
        sequence
    });
    let id = OwnerId { sequence, length };
    REQUEST.with_borrow(|request| {
        if let Some(request) = request {
            request.owners.borrow_mut().insert(id, Reached::default());
        }
    });
    id
}

#[requires(start <= end && end <= lookahead)]
#[ensures(true)]
pub(super) fn reach(owner: OwnerId, start: usize, end: usize, lookahead: usize) {
    REQUEST.with_borrow(|request| {
        let Some(request) = request else {
            return;
        };
        let mut owners = request.owners.borrow_mut();
        let reached = owners.entry(owner).or_default();
        assert!(lookahead <= owner.length);
        reached.starts.insert(start);
        reached
            .contexts
            .insert(bityzba::new!(Context { end, lookahead }));
    });
}

thread_local! {
    static REQUEST: RefCell<Option<RequestWork>> = const { RefCell::new(None) };
    static NEXT_OWNER: Cell<usize> = const { Cell::new(0) };
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn record(recognizer: RecognizerKind, operation: Operation, units: u64) {
    REQUEST.with_borrow(|request| {
        let Some(request) = request else {
            return;
        };
        let total = request.total.get() + units;
        assert!(
            total <= request.limit,
            "request work budget exceeded at {recognizer:?}/{operation:?}: {total} > {}",
            request.limit
        );
        *request
            .counts
            .borrow_mut()
            .entry(WorkKey {
                recognizer,
                operation,
            })
            .or_default() += units;
        request.total.set(total);
    });
}

#[invariant(true)]
pub(super) struct RequestWorkGuard;

impl RequestWorkGuard {
    #[requires(REQUEST.with_borrow(Option::is_none))]
    #[ensures(ret.total() == 0)]
    pub(super) fn begin(limit: u64) -> Self {
        REQUEST.replace(Some(bityzba::new!(RequestWork {
            counts: Default::default(),
            total: Cell::new(0),
            limit,
            owners: RefCell::new(BTreeMap::new()),
        })));
        Self
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn total(&self) -> u64 {
        REQUEST.with_borrow(|request| request.as_ref().expect("active request").total.get())
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn count(&self, recognizer: RecognizerKind, operation: Operation) -> u64 {
        REQUEST.with_borrow(|request| {
            request
                .as_ref()
                .expect("active request")
                .counts
                .borrow()
                .get(&WorkKey {
                    recognizer,
                    operation,
                })
                .copied()
                .unwrap_or_default()
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_contexts(&self, lookahead_limit: usize) {
        REQUEST.with_borrow(|request| {
            for (owner, reached) in request
                .as_ref()
                .expect("active request")
                .owners
                .borrow()
                .iter()
            {
                let lookaheads = reached
                    .contexts
                    .iter()
                    .map(|context| context.lookahead)
                    .collect::<BTreeSet<_>>();
                assert!(
                    lookaheads.len() <= lookahead_limit,
                    "{owner:?}, lookahead ends {lookaheads:?}"
                );
                assert!(reached.starts.len() <= owner.length + 1);
                assert!(reached.contexts.len() <= (owner.length + 1) * lookaheads.len());
            }
        });
    }
}

impl Drop for RequestWorkGuard {
    #[requires(true)]
    #[ensures(REQUEST.with_borrow(Option::is_none))]
    fn drop(&mut self) {
        REQUEST.replace(None);
    }
}

#[cfg(test)]
mod tests;
