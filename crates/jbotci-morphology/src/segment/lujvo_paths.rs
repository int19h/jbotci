use std::cell::RefCell;
use std::rc::Rc;

use bityzba::{invariant, requires};

use super::recognition_cache::{InitialRafsiState, LujvoQuery, RecognitionSpan};
use super::recognition_eval::{ForwardMemo, Step};
use super::{
    LujvoParseExpectation, LujvoParseFailure, LujvoPartRange, MorphologyRecognitionCache,
    count_recognition_work, initial_rafsi_ends_until_with_cache, initial_rafsi_ranges,
    initial_rafsi_reaches_end_on_y, is_lujvo_final_rafsi_alone_until, lujvo_core_part_ranges_until,
    merge_lujvo_failure, record_lujvo_failure, stressed_y_ending_rafsi_in_context,
};

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct PathId(usize);

#[invariant(!ranges.is_empty())]
#[derive(Debug)]
struct PathNode {
    ranges: Vec<LujvoPartRange>,
    tail: Option<PathId>,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
struct ParseMemo {
    path: Option<PathId>,
    failure: Option<LujvoParseFailure>,
}

#[invariant(cursor <= &ends.len())]
struct Candidates {
    ends: Rc<[usize]>,
    cursor: usize,
    failure: Option<LujvoParseFailure>,
}

#[invariant(true)]
struct Continuation {
    candidate: usize,
    remaining: Candidates,
}

#[invariant(true)]
#[derive(Debug)]
pub(super) struct LujvoPaths {
    parse: ForwardMemo<LujvoQuery, ParseMemo>,
    paths: RefCell<Vec<PathNode>>,
    #[cfg(test)]
    range_entries: std::cell::Cell<usize>,
    #[cfg(test)]
    payload: super::recognition_payload::PayloadAllocation,
}

impl LujvoPaths {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn new() -> Self {
        Self {
            parse: ForwardMemo::new(),
            paths: RefCell::new(Vec::new()),
            #[cfg(test)]
            range_entries: std::cell::Cell::new(0),
            #[cfg(test)]
            payload: super::recognition_payload::PayloadAllocation::new(Default::default()),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn capacity(&self) -> u64 {
        (self.parse.capacity() + self.paths.borrow().capacity()) as u64
    }

    /// The number of stored entries, for the table size checks of the tests.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret <= self.capacity())]
    pub(super) fn entries(&self) -> u64 {
        (self.parse.entries() + self.paths.borrow().len()) as u64
    }

    #[requires(!ranges.is_empty())]
    #[requires(tail.is_none_or(|id| id.0 < self.paths.borrow().len()))]
    #[ensures(ret.0 < self.paths.borrow().len())]
    fn prepend(&self, ranges: Vec<LujvoPartRange>, tail: Option<PathId>) -> PathId {
        count_recognition_work!(LujvoDecomposition, AllocatePath);
        let mut paths = self.paths.borrow_mut();
        let id = PathId(paths.len());
        #[cfg(test)]
        self.range_entries
            .set(self.range_entries.get() + ranges.len());
        paths.push(bityzba::new!(PathNode { ranges, tail }));
        #[cfg(test)]
        self.payload
            .resize(super::recognition_payload::PayloadCounts {
                witness_slots: paths.len() + self.range_entries.get(),
                ..Default::default()
            });
        id
    }

    #[requires(path.0 < self.paths.borrow().len())]
    #[ensures(!ret.is_empty())]
    fn materialize(&self, path: PathId) -> Vec<LujvoPartRange> {
        let paths = self.paths.borrow();
        let mut current = Some(path);
        let mut ranges = Vec::new();
        while let Some(id) = current {
            let node = &paths[id.0];
            count_recognition_work!(LujvoDecomposition, Emit, node.ranges.len() as u64);
            ranges.extend(node.ranges.iter().copied());
            current = node.tail;
        }
        ranges
    }
}

type ParseStep = Step<LujvoQuery, ParseMemo, Continuation>;

#[requires(start <= end && end <= cache.char_count())]
#[ensures(ret.as_ref().is_none_or(|ranges| !ranges.is_empty()))]
#[bityzba::expensive_ensures({
    let query = LujvoQuery { span: RecognitionSpan::new(start, end), initial_state: InitialRafsiState::Absent };
    let parse = &cache.storage().lujvo_paths.parse;
    let before = old(*failure);
    let expected_failure = parse.completed(query)
        .and_then(|entry| entry.failure)
        .filter(|candidate| before.is_none_or(|earlier| earlier.index < candidate.index))
        .or(before);
    (cache.is_cancelled_uninstrumented() || *failure == expected_failure) && parse.check_once(cache, query, || {
        let mut reference_failure = None;
        let reference = super::fresh_lujvo_part_ranges(start, end, false, &mut reference_failure, cache);
        ret.as_deref() == reference.as_deref()
            && parse.completed(query).is_some_and(|actual| actual.failure == reference_failure)
    })
})]
pub(super) fn analyze(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
    failure: &mut Option<LujvoParseFailure>,
) -> Option<Vec<LujvoPartRange>> {
    let query = LujvoQuery {
        span: RecognitionSpan::new(start, end),
        initial_state: InitialRafsiState::Absent,
    };
    let memo = cache.storage().lujvo_paths.parse.evaluate(
        query,
        || cache.is_cancelled(),
        |query| {
            count_recognition_work!(LujvoDecomposition, Evaluate);
            cache.note_context(query.span.start.0, query.span.end.0, query.span.end.0);
        },
        |query| begin(cache, query),
        |query, continuation, parsed| resume(cache, query, continuation, parsed),
    );
    cache.sync_accounted();
    let memo = memo?;
    merge_lujvo_failure(failure, memo.failure);
    memo.path
        .map(|path| cache.storage().lujvo_paths.materialize(path))
}

#[requires(query.span.end.0 <= cache.char_count())]
#[ensures(true)]
fn begin(cache: &MorphologyRecognitionCache, query: LujvoQuery) -> ParseStep {
    let index = query.span.start.0;
    let end = query.span.end.0;
    let has_initial = query.initial_state == InitialRafsiState::Present;
    let mut failure = None;
    if index == end {
        record_lujvo_failure(&mut failure, index, has_initial);
        return Step::Complete(ParseMemo {
            path: None,
            failure,
        });
    }
    if let Some(ranges) = lujvo_core_part_ranges_until(index, end, &mut failure, cache)
        && (has_initial || ranges.len() > 1)
    {
        let path = cache.storage().lujvo_paths.prepend(ranges, None);
        return Step::Complete(ParseMemo {
            path: Some(path),
            failure,
        });
    }
    if !has_initial && is_lujvo_final_rafsi_alone_until(cache.nuclei(), index, end) {
        let path = cache
            .storage()
            .lujvo_paths
            .prepend(vec![LujvoPartRange::rafsi(index, end)], None);
        return Step::Complete(ParseMemo {
            path: Some(path),
            failure,
        });
    }
    advance(
        cache,
        query,
        bityzba::new!(Candidates {
            ends: initial_rafsi_ends_until_with_cache(index, end, cache),
            cursor: 0,
            failure,
        }),
    )
}

#[requires(query.span.end.0 <= cache.char_count())]
#[ensures(true)]
fn resume(
    cache: &MorphologyRecognitionCache,
    query: LujvoQuery,
    continuation: Continuation,
    parsed: ParseMemo,
) -> ParseStep {
    let mut remaining = continuation.remaining.into_data();
    merge_lujvo_failure(&mut remaining.failure, parsed.failure);
    if let Some(tail) = parsed.path {
        let path = initial_rafsi_ranges(cache, query.span.start.0, continuation.candidate)
            .map(|ranges| cache.storage().lujvo_paths.prepend(ranges, Some(tail)));
        Step::Complete(ParseMemo {
            path,
            failure: remaining.failure,
        })
    } else {
        advance(cache, query, Candidates::from_data(remaining))
    }
}

#[requires(query.span.end.0 <= cache.char_count())]
#[ensures(true)]
fn advance(
    cache: &MorphologyRecognitionCache,
    query: LujvoQuery,
    candidates: Candidates,
) -> ParseStep {
    let index = query.span.start.0;
    let end = query.span.end.0;
    let mut candidates = candidates.into_data();
    while let Some(&next) = candidates.ends.get(candidates.cursor) {
        count_recognition_work!(LujvoDecomposition, VisitCandidate);
        candidates.cursor += 1;
        if next <= index {
            continue;
        }
        if next == end && initial_rafsi_reaches_end_on_y(index, end, cache) {
            let expected = if stressed_y_ending_rafsi_in_context(index, end, cache) {
                LujvoParseExpectation::ShortFinalRafsi
            } else {
                LujvoParseExpectation::FinalOrInitialRafsi
            };
            merge_lujvo_failure(
                &mut candidates.failure,
                Some(LujvoParseFailure::with_rafsi(
                    index, end, expected, true, true,
                )),
            );
            continue;
        }
        count_recognition_work!(LujvoDecomposition, Follow);
        return Step::Read {
            child: LujvoQuery {
                span: RecognitionSpan::new(next, end),
                initial_state: InitialRafsiState::Present,
            },
            continuation: Continuation {
                candidate: next,
                remaining: Candidates::from_data(candidates),
            },
        };
    }
    record_lujvo_failure(
        &mut candidates.failure,
        index,
        query.initial_state == InitialRafsiState::Present,
    );
    Step::Complete(ParseMemo {
        path: None,
        failure: candidates.failure,
    })
}
