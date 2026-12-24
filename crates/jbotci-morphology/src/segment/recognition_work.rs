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

    /// The plain maps of the recognition cache. These kinds form the tail of
    /// `ALL`, and the recording test makes sure that the two lists agree.
    #[cfg(test)]
    pub(super) const PLAIN_MAP_KINDS: &[Self] = &[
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

/// The reach of one spelling owner. A window is the positions from the
/// earliest reached start for a lookahead end to that end.
// A context has `earliest start <= end <= lookahead`, so the contexts of one
// lookahead end have distinct ends inside its window.
#[invariant(*starts <= *length + 1)]
#[invariant(*pairs as u64 <= *window_slots)]
#[derive(Debug)]
struct OwnerWork {
    length: usize,
    starts: usize,
    pairs: usize,
    lookaheads: usize,
    window_slots: u64,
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
                    let window_slots = reached
                        .earliest_by_lookahead
                        .iter()
                        .map(|(&lookahead, &start)| (lookahead - start + 1) as u64)
                        .sum();
                    bityzba::new!(OwnerWork {
                        length: owner.length,
                        starts: reached.starts.len(),
                        pairs: reached.contexts.len(),
                        lookaheads: reached.earliest_by_lookahead.len(),
                        window_slots,
                    })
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
    fn assert_local_edges(&self, label: &impl std::fmt::Debug) {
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
                "{label:?}: {kind:?}: {self:?}"
            );
        }
        assert!(
            work(RafsiPrefix, VisitCandidate) <= 8 * work(RafsiPrefix, Evaluate),
            "{label:?}: {self:?}"
        );
        assert!(
            work(SyllableEnds, RetainEndpoint) <= 29 * work(SyllableEnds, Evaluate),
            "{label:?}: {self:?}"
        );
    }
}

/// The linear work allowance of one request (#1253).
///
/// `positions` is the sum of the widths of the lookahead windows that the
/// request may reach. `source_positions` is the number of raw source
/// positions plus one. Each kind and operation has a bound that is a
/// constant multiple of these two numbers, so the whole allowance is
/// linear in the input length.
///
/// `name_pairs` bounds the joints and emitted pieces of a name search. The
/// dictionary-backed search of a request (#1268) tries each layout once, so
/// its allowance is linear. A caller of the generic `find_name_plan` callback
/// can ask for every plan of a name, and the total length of those plans can
/// grow as the square of the length, so the matrix rows of that entry point
/// set their own quadratic allowance. `name_pairs` is 0 for a request that
/// does not search for a name.
///
/// Each bound is at least twice the largest count for each position in the
/// family matrix of `tests/matrix.rs`. The bounds catch a count that is far
/// above linear at one size. They do not prove linear growth. The growth
/// tests do that with the exact second difference of the counts over four
/// sizes.
#[invariant(true)]
#[derive(Clone, Copy, Debug)]
struct MatrixCapacity {
    positions: u64,
    source_positions: u64,
    name_pairs: u64,
}

impl MatrixCapacity {
    #[requires(input_len > 0)]
    #[ensures(ret.name_pairs == 0 || names != NameSearch::Absent)]
    fn compound(input_len: usize, names: NameSearch) -> Self {
        let n = (input_len + 1) as u64;
        // The supplied spelling and the fixed command prefix use their
        // own source spans. Each can run a strict and a recovery attempt.
        // The successful construction also recognizes the final spelling.
        Self {
            positions: 6 * n,
            source_positions: n,
            name_pairs: match names {
                NameSearch::Absent => 0,
                NameSearch::Present | NameSearch::PresentWithStateControl => 8 * n,
            },
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bound(self, kind: RecognizerKind, operation: Operation) -> u64 {
        use self::{Operation::*, RecognizerKind::*};
        let p = self.positions;
        let n = self.source_positions;
        // The match names each kind. A new kind cannot compile until it
        // has a bound here. Each kind then names the operations that it
        // records. An operation that a kind never records has bound 0.
        match kind {
            // The nucleus helpers read a bounded number of letters. Charge
            // each of the 29 syllable alternatives, the five head folds, and
            // the exact-end probes, including calls that find a cached state.
            Nucleus => match operation {
                Evaluate | Read => 5 * 29 * 8 * (2 * p + n),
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
                // The stress window, the stress automaton steps and the
                // prefix statuses each read a letter a constant number of
                // times.
                Read => 4 * (p + n),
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
            // Each of the two bounded terminals can consume to an end
            // independent of the lookahead. The vowel terminal reads to it.
            ConsonantalChain => match operation {
                Evaluate | Follow => 3 * p,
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
                Evaluate => 5 * p,
                Follow => 5 * 29 * p,
                VisitCandidate => 29 * p,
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
                Evaluate => 2 * p,
                VisitCandidate | RetainEndpoint => 2 * p,
                Read | Follow | CompareEndpoint | AllocatePath | Bond | Emit => 0,
            },
            StressedInitialRafsi => match operation {
                Evaluate | VisitCandidate => 4 * p,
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
                Evaluate | Follow => 8 * p,
                Read | VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath | Bond
                | Emit => 0,
            },
            LujvoDecomposition => match operation {
                Evaluate | AllocatePath => 2 * p,
                VisitCandidate | Follow | Emit => 2 * p,
                Read | CompareEndpoint | RetainEndpoint | Bond => 0,
            },
            NameDecomposition => match operation {
                Evaluate | VisitCandidate | Follow => 8 * n,
                // See `name_pairs`: 0 without a name search.
                Bond | Emit => self.name_pairs,
                Read | CompareEndpoint | RetainEndpoint | AllocatePath => 0,
            },
            CmavoForm => match operation {
                Evaluate => p,
                Read => 4 * p,
                Follow | VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath
                | Bond | Emit => 0,
            },
            // The tail memo edges follow, and the form end cursor visits
            // one candidate end for each pass.
            CmavoTail => match operation {
                Evaluate => p,
                Read => 4 * p,
                Follow => 2 * p,
                VisitCandidate => 4 * p,
                CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            // Word, cmavo, and post-word each use one scalar family per mode.
            WholeWord => match operation {
                Evaluate => 3 * p,
                VisitCandidate | Follow => p,
                Read | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            PrefixWord => match operation {
                Evaluate => 3 * p,
                VisitCandidate | Follow => p,
                Read | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            CvcyCore => match operation {
                Evaluate => p,
                VisitCandidate => 3 * p,
                Read | Follow | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            WordShape => match operation {
                Evaluate => 16 * p + n,
                Follow => 16 * p,
                Read => 16 * p + 32 * n,
                VisitCandidate | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            SourceCandidate => match operation {
                Evaluate => 4 * n,
                // The converter, the view tables and the boundary tables
                // each read each source position a fixed number of times.
                Read | CompareEndpoint => 48 * n,
                Follow | VisitCandidate | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            WordBoundary => match operation {
                // Strict and relaxed scans each try the three word kinds.
                VisitCandidate | Read => 12 * n,
                Evaluate => 4 * n,
                Follow | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            IndicatorBoundary => match operation {
                Evaluate | VisitCandidate => 4 * n,
                Read | Follow | CompareEndpoint | RetainEndpoint | AllocatePath | Bond | Emit => 0,
            },
            Quote => match operation {
                VisitCandidate => 4 * n,
                Evaluate | Read | Follow | CompareEndpoint | RetainEndpoint | AllocatePath
                | Bond | Emit => 0,
            },
            Eraser => match operation {
                Follow => 2 * n,
                Evaluate | Read | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            Emission => match operation {
                Read | Emit => 8 * n,
                Evaluate | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond => 0,
            },
            // The count over all plain maps. The bounds below give 37 * p
            // in all, which this bound covers. The count stays apart from
            // the counts of the single maps. The polynomial test guard in
            // the cache reads RECOGNITION_BODIES, a separate counter. This
            // count is for the whole-request totals here.
            MemoizedBody => match operation {
                Evaluate => 2 * 32 * p,
                Read | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            // Plain maps with one point or one span. The end of a key is its
            // lookahead. Each start for that end lies inside its window, so
            // these maps fit the position bound.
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
            // Plain maps with a span and one lookahead or context end. The
            // rafsi string maps can hold several lookahead ends for each start.
            RafsiStringFrom | RafsiStringEnding => match operation {
                Evaluate => 8 * p,
                Read | Follow | VisitCandidate | CompareEndpoint | RetainEndpoint
                | AllocatePath | Bond | Emit => 0,
            },
            StressedExtendedRafsi
            | NucleusIsStressed
            | YLessRafsiUnstressed
            | CvvRafsiUnstressed => match operation {
                Evaluate => p,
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
        self.assert_local_edges(label);
        let positions = self
            .owners
            .iter()
            .map(|owner| owner.window_slots)
            .sum::<u64>();
        assert!(positions <= capacity.positions, "{label:?}: {self:?}");
        for (key, &count) in &self.operations {
            assert!(
                count <= capacity.bound(key.recognizer, key.operation),
                "{label:?}: {key:?} = {count}, budget {capacity:?}"
            );
        }
        assert!(self.total() <= capacity.total());
    }

    /// The work of the name decomposition. The matrix leaves the generic
    /// all-plans name search out of its growth check, because that search
    /// can deliver plans whose total length grows as the square of the input.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret <= self.total())]
    fn name_decomposition(&self) -> u64 {
        self.operations
            .iter()
            .filter(|(key, _)| key.recognizer == RecognizerKind::NameDecomposition)
            .map(|(_, &count)| count)
            .sum()
    }
}

/// Whether a request may search for a name, and how the test checks it.
#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NameSearch {
    /// The request does not decompose a name. Its name joints have no
    /// allowance.
    Absent,
    /// The request may decompose a name with the dictionary-backed search.
    /// Its joints get a linear allowance.
    Present,
    /// As `Present`. The test also checks that the name search visits at
    /// least one state and at most one state for each letter.
    PresentWithStateControl,
}

/// The counted work of one request.
#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RecognitionWorkCount {
    /// All counted operations, the name search included.
    pub total: u64,
}

/// Run one decomposition or build request with the morphology work counters.
#[requires(input_len > 0)]
#[requires(REQUEST.with_borrow(Option::is_none))]
#[ensures(REQUEST.with_borrow(Option::is_none))]
pub fn with_recognition_work<T>(
    label: &str,
    input_len: usize,
    names: NameSearch,
    run: impl FnOnce() -> T,
) -> (T, RecognitionWorkCount) {
    let capacity = MatrixCapacity::compound(input_len, names);
    let work = RequestWorkGuard::begin(capacity.total());
    let result = run();
    let snapshot = WorkSnapshot::read();
    snapshot.assert_within(&label, capacity);
    if names == NameSearch::PresentWithStateControl {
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
    (
        result,
        RecognitionWorkCount {
            total: snapshot.total(),
        },
    )
}

#[cfg(test)]
mod tests;
