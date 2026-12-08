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
    #[cfg(test)]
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
    LujvoFrom,
    BrivlaWord,
    LujvoSlice,
    FuhivlaShapeY,
    FuhivlaShape,
    FuhivlaHeadPolicy,
    ExperimentalCgv,
    SlinkuhiMap,
    RafsiStringFrom,
    RafsiStringEnding,
    InitialRafsiEnds,
    ExtendedRafsiEnds,
    AnyExtendedRafsiStarts,
    FuhivlaRafsiBaseEnds,
    StressedExtendedRafsiEnds,
    StressedExtendedRafsi,
    StressTailReachesBoundary,
    NucleusIsStressed,
    YLessRafsiUnstressed,
    CvvRafsiUnstressed,
}

impl RecognizerKind {
    pub(super) const ALL: &[Self] = &[
        Self::Nucleus,
        Self::RangeFacts,
        Self::ExplicitStress,
        Self::SyllableFlags,
        Self::SyllableEnds,
        Self::ImplicitStress,
        Self::NucleusStressTail,
        Self::HyphenStressTail,
        Self::ConsonantalChain,
        #[cfg(test)]
        Self::HeadEndpoints,
        Self::HeadEligibility,
        Self::HeadTail,
        Self::TwoSyllableLookahead,
        Self::ExtendedRafsi,
        Self::StressedInitialRafsi,
        Self::RafsiPrefix,
        Self::GreedyRafsi,
        Self::GreedyRafsiLanding,
        Self::LujvoDecomposition,
        Self::NameDecomposition,
        Self::CmavoForm,
        Self::CmavoTail,
        Self::WholeWord,
        Self::PrefixWord,
        Self::CvcyCore,
        Self::WordShape,
        Self::SourceCandidate,
        Self::WordBoundary,
        Self::IndicatorBoundary,
        Self::Quote,
        Self::Eraser,
        Self::Emission,
        Self::MemoizedBody,
        Self::LujvoFrom,
        Self::BrivlaWord,
        Self::LujvoSlice,
        Self::FuhivlaShapeY,
        Self::FuhivlaShape,
        Self::FuhivlaHeadPolicy,
        Self::ExperimentalCgv,
        Self::SlinkuhiMap,
        Self::RafsiStringFrom,
        Self::RafsiStringEnding,
        Self::InitialRafsiEnds,
        Self::ExtendedRafsiEnds,
        Self::AnyExtendedRafsiStarts,
        Self::FuhivlaRafsiBaseEnds,
        Self::StressedExtendedRafsiEnds,
        Self::StressedExtendedRafsi,
        Self::StressTailReachesBoundary,
        Self::NucleusIsStressed,
        Self::YLessRafsiUnstressed,
        Self::CvvRafsiUnstressed,
    ];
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

impl Operation {
    pub(super) const ALL: &[Self] = &[
        Self::Evaluate,
        Self::Read,
        Self::Follow,
        Self::VisitCandidate,
        Self::CompareEndpoint,
        Self::RetainEndpoint,
        Self::AllocatePath,
        Self::Bond,
        Self::Emit,
    ];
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
    earliest_by_lookahead: BTreeMap<usize, usize>,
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
    #[cfg(feature = "expensive_contracts")]
    if super::reference_checks::checking() {
        return;
    }
    REQUEST.with_borrow(|request| {
        let Some(request) = request else {
            return;
        };
        let mut owners = request.owners.borrow_mut();
        let reached = owners.entry(owner).or_default();
        assert!(lookahead <= owner.length);
        reached.starts.insert(start);
        reached
            .earliest_by_lookahead
            .entry(lookahead)
            .and_modify(|first| *first = (*first).min(start))
            .or_insert(start);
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
    #[cfg(feature = "expensive_contracts")]
    if super::reference_checks::checking() {
        return;
    }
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

    #[cfg(test)]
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

    #[cfg(test)]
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

#[invariant(true)]
#[derive(Debug)]
struct OwnerWork {
    length: usize,
    starts: usize,
    pairs: usize,
    lookaheads: usize,
    window_slots: u64,
    bounded_slots: u64,
}

#[invariant(true)]
#[derive(Debug)]
struct WorkSnapshot {
    operations: std::collections::BTreeMap<WorkKey, u64>,
    owners: Vec<OwnerWork>,
}

impl WorkSnapshot {
    #[requires(REQUEST.with_borrow(Option::is_some))]
    #[ensures(true)]
    fn read() -> Self {
        REQUEST.with_borrow(|request| {
            let request = request.as_ref().expect("one request is active");
            let operations = request.counts.borrow().clone();
            let owners = request
                .owners
                .borrow()
                .iter()
                .map(|(owner, reached)| {
                    let widths = reached
                        .earliest_by_lookahead
                        .iter()
                        .map(|(&lookahead, &start)| (lookahead - start + 1) as u64);
                    OwnerWork {
                        length: owner.length,
                        starts: reached.starts.len(),
                        pairs: reached.contexts.len(),
                        lookaheads: reached.earliest_by_lookahead.len(),
                        window_slots: widths.clone().sum(),
                        bounded_slots: widths.map(|width| width * (width + 1) / 2).sum(),
                    }
                })
                .collect();
            Self { operations, owners }
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn total(&self) -> u64 {
        self.operations.values().sum()
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_local_edges(&self) {
        use self::{Operation::*, RecognizerKind::*};
        let work = |recognizer, operation| {
            self.operations
                .get(&WorkKey {
                    recognizer,
                    operation,
                })
                .copied()
                .unwrap_or(0)
        };
        for (kind, fan_out) in [
            (SyllableFlags, 1),
            (ConsonantalChain, 1),
            (NucleusStressTail, 2),
            (HyphenStressTail, 2),
            (CmavoTail, 2),
            (RafsiPrefix, 1),
            (GreedyRafsiLanding, 1),
            (HeadTail, 29),
        ] {
            assert!(
                work(kind, Follow) <= fan_out * work(kind, Evaluate),
                "{kind:?}: {self:?}"
            );
        }
        assert!(work(RafsiPrefix, VisitCandidate) <= 8 * work(RafsiPrefix, Evaluate));
        assert!(work(SyllableEnds, RetainEndpoint) <= 29 * work(SyllableEnds, Evaluate));
    }
}

#[invariant(true)]
#[derive(Clone, Copy, Debug)]
struct MatrixCapacity {
    // The sum of the widths of the lookahead windows and the sum of their
    // triangular bounds for pairs of positions inside each window.
    positions: u64,
    spans: u64,
    // Candidate preparation and stream work use raw source positions.
    source_positions: u64,
    source_pairs: u64,
}

impl MatrixCapacity {
    #[requires(input_len > 0)]
    #[ensures(true)]
    fn compound(input_len: usize) -> Self {
        let n = (input_len + 1) as u64;
        // The supplied spelling and the fixed command prefix use their
        // own source spans. Each can run a strict and a recovery attempt.
        // The successful construction also recognizes the final spelling.
        Self {
            positions: 6 * n,
            spans: 6 * n * (n + 1) / 2,
            source_positions: n,
            source_pairs: n * n,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bound(self, kind: RecognizerKind, operation: Operation) -> u64 {
        use self::{Operation::*, RecognizerKind::*};
        let p = self.positions;
        let t = self.spans;
        let n = self.source_positions;
        let q = self.source_pairs;
        // The match names each kind. A new kind cannot compile until it
        // has a bound here. Each kind then names the operations that it
        // records. An operation that a kind never records has bound 0.
        match kind {
            // The nucleus helpers read a bounded number of letters. Charge
            // each of the 29 syllable alternatives, the five head folds, and
            // the exact-end probes, including calls that find a cached state.
            Nucleus => match operation {
                Evaluate | Read => 5 * 29 * 8 * (p + t + q),
                Follow | VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath
                | Bond | Emit => 0,
            },
            RangeFacts => match operation {
                Read => 2 * p,
                Evaluate | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            ExplicitStress => match operation {
                Evaluate => 2 * p,
                // The reference scan to find a mark and the forward scan each
                // read at most the length from the start to the view end.
                Read => 2 * (t + q),
                Follow | VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath
                | Bond | Emit => 0,
            },
            SyllableFlags => match operation {
                Evaluate | Follow => p,
                Read => 4 * p,
                VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            SyllableEnds => match operation {
                Evaluate => 3 * p,
                VisitCandidate | RetainEndpoint => 3 * 29 * p,
                Read | Follow | CompareEndpoint | AllocatePath | Bond | Emit => 0,
            },
            ImplicitStress => match operation {
                Evaluate => p,
                Read | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            NucleusStressTail => match operation {
                Evaluate => p,
                Follow => 2 * p,
                Read | VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath | Bond
                | Emit => 0,
            },
            HyphenStressTail => match operation {
                Evaluate => p,
                Follow => 2 * p,
                Read | VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath | Bond
                | Emit => 0,
            },
            // Each of the two bounded terminals can consume to an E
            // independent of L. The vowel terminal reads to L.
            ConsonantalChain => match operation {
                Evaluate | Follow => p + 2 * t,
                Read | VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath | Bond
                | Emit => 0,
            },
            #[cfg(test)]
            HeadEndpoints => match operation {
                Evaluate | Read | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            HeadEligibility => match operation {
                Evaluate => 2 * p,
                Read | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            HeadTail => match operation {
                Evaluate => 5 * t,
                Follow => 5 * 29 * t,
                VisitCandidate => 29 * t,
                Read | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            TwoSyllableLookahead => match operation {
                Evaluate => p,
                Follow => 28 * p,
                Read | VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath | Bond
                | Emit => 0,
            },
            // The two extended stem families enumerate each candidate end,
            // and the stressed recognizer has two fixed context policies.
            ExtendedRafsi => match operation {
                Evaluate => p,
                VisitCandidate | RetainEndpoint => 2 * t,
                Read | Follow | CompareEndpoint | AllocatePath | Bond | Emit => 0,
            },
            StressedInitialRafsi => match operation {
                Evaluate | VisitCandidate => 4 * t,
                Read | Follow | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            RafsiPrefix => match operation {
                Evaluate | Follow => p,
                VisitCandidate => 8 * p,
                Read | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            GreedyRafsi => match operation {
                Evaluate => p,
                Read | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            GreedyRafsiLanding => match operation {
                Evaluate | Follow => t,
                Read | VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath | Bond
                | Emit => 0,
            },
            LujvoDecomposition => match operation {
                Evaluate | AllocatePath => 2 * t,
                VisitCandidate | Follow | Emit => 2 * t,
                Read | CompareEndpoint | RetainEndpoint | Bond => 0,
            },
            NameDecomposition => match operation {
                Evaluate | VisitCandidate | Follow => 8 * n,
                Bond | Emit => q,
                Read | CompareEndpoint | RetainEndpoint | AllocatePath => 0,
            },
            CmavoForm => match operation {
                Evaluate => t,
                Read => 4 * t,
                Follow | VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath
                | Bond | Emit => 0,
            },
            CmavoTail => match operation {
                Evaluate => t,
                Read => 4 * t,
                Follow => 2 * t,
                VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            // Word, cmavo, and post-word each use one scalar family per mode.
            WholeWord => match operation {
                Evaluate => 3 * p,
                VisitCandidate | Follow => t,
                Read | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            PrefixWord => match operation {
                Evaluate => 3 * p,
                VisitCandidate | Follow => t,
                Read | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            CvcyCore => match operation {
                Evaluate => p,
                VisitCandidate => 3 * t,
                Read | Follow | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            WordShape => match operation {
                Evaluate => 8 * t + n,
                Follow => 8 * t,
                Read => 8 * t + 16 * q,
                VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            SourceCandidate => match operation {
                Evaluate => 4 * n,
                // At each source position, the converter, view comparison, and
                // suffix compatibility each take at most one suffix pass.
                Read | CompareEndpoint => 12 * q,
                Follow | VisitCandidate | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            WordBoundary => match operation {
                // Strict and relaxed scans each try the three word kinds.
                VisitCandidate | Read => 12 * q,
                Evaluate => 4 * n,
                Follow | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            IndicatorBoundary => match operation {
                Evaluate => 4 * n,
                VisitCandidate => 4 * q,
                Read | Follow | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            Quote => match operation {
                VisitCandidate => 4 * n,
                Evaluate | Read | Follow | CompareEndpoint | RetainEndpoint | AllocatePath
                | Bond | Emit => 0,
            },
            Eraser => match operation {
                Follow => 2 * q,
                Evaluate | Read | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            Emission => match operation {
                Read | Emit => 8 * q,
                Evaluate | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond => 0,
            },
            // The count over all plain maps. The bounds below give
            // 17 * p + 6 * t in all, which this bound covers. The count
            // stays apart from the counts of the single maps. The
            // polynomial test guard in the cache reads RECOGNITION_BODIES, a
            // separate counter. This count is for the whole-request
            // totals here.
            MemoizedBody => match operation {
                Evaluate => 2 * 32 * t,
                Read | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            // Plain maps with one point or one span. At most one start
            // exists for each reached end, so these maps fit the
            // position bound.
            StressTailReachesBoundary
            | BrivlaWord
            | LujvoSlice
            | FuhivlaShape
            | ExperimentalCgv
            | SlinkuhiMap
            | InitialRafsiEnds
            | ExtendedRafsiEnds
            | AnyExtendedRafsiStarts
            | FuhivlaRafsiBaseEnds
            | StressedExtendedRafsiEnds => match operation {
                Evaluate => p,
                Read | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            // Plain maps with one span and one flag of two values. They
            // hold two values for each span, so they fit twice the
            // position bound.
            LujvoFrom | FuhivlaShapeY | FuhivlaHeadPolicy => match operation {
                Evaluate => 2 * p,
                Read | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            // Plain maps with a span and one lookahead or context end.
            // The span varies inside its window, so these keys fit the
            // span bound.
            RafsiStringFrom
            | RafsiStringEnding
            | StressedExtendedRafsi
            | NucleusIsStressed
            | YLessRafsiUnstressed
            | CvvRafsiUnstressed => match operation {
                Evaluate => t,
                Read | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn total(self) -> u64 {
        RecognizerKind::ALL
            .iter()
            .flat_map(|&kind| {
                Operation::ALL
                    .iter()
                    .map(move |&operation| self.bound(kind, operation))
            })
            .sum()
    }
}

impl WorkSnapshot {
    #[requires(true)]
    #[ensures(true)]
    fn assert_within(&self, label: &impl std::fmt::Debug, capacity: MatrixCapacity) {
        self.assert_local_edges();
        let mut positions = 0;
        let mut spans = 0;
        for owner in &self.owners {
            assert!(owner.starts <= owner.length + 1);
            assert!(owner.pairs <= (owner.length + 1) * owner.lookaheads);
            positions += owner.window_slots;
            spans += owner.bounded_slots;
        }
        assert!(
            positions <= capacity.positions && spans <= capacity.spans,
            "{label:?}: {self:?}"
        );
        for (key, &count) in &self.operations {
            assert!(
                count <= capacity.bound(key.recognizer, key.operation),
                "{label:?}: {key:?} = {count}, budget {capacity:?}"
            );
        }
        assert!(self.total() <= capacity.total());
    }
}

/// Run one decomposition or build request with the morphology work counters.
#[requires(input_len > 0)]
#[requires(REQUEST.with_borrow(Option::is_none))]
#[ensures(REQUEST.with_borrow(Option::is_none))]
pub fn with_recognition_work<T>(
    label: &str,
    input_len: usize,
    name_search_control: bool,
    run: impl FnOnce() -> T,
) -> (T, u64) {
    let capacity = MatrixCapacity::compound(input_len);
    let work = RequestWorkGuard::begin(capacity.total());
    let result = run();
    let snapshot = WorkSnapshot::read();
    snapshot.assert_within(&label, capacity);
    if name_search_control {
        let visits = snapshot
            .operations
            .get(&WorkKey {
                recognizer: RecognizerKind::NameDecomposition,
                operation: Operation::Evaluate,
            })
            .copied()
            .unwrap_or_default();
        assert!(
            (1..=input_len as u64).contains(&visits),
            "{label}: {visits} name states"
        );
    }
    assert_eq!(snapshot.total(), work.total());
    eprintln!("{label} total={} work={snapshot:?}", work.total());
    (result, work.total())
}

/// The work for interactions between a fixed boundary and a repeated body.
#[requires(true)]
#[ensures(true)]
pub fn compound_boundary_allowance(stride: usize, fixed: usize) -> u64 {
    let outside = (fixed * (2 * stride + fixed)) as u64;
    MatrixCapacity {
        positions: 6 * fixed as u64,
        spans: 6 * outside,
        source_positions: fixed as u64,
        source_pairs: outside,
    }
    .total()
}

#[cfg(test)]
mod tests;
