use std::cell::RefCell;
use std::collections::HashMap;

use bityzba::{invariant, requires};

use super::recognition_cache::{BoundedRecognition, LookaheadPoint, RecognitionSpan};
use super::recognition_eval::{ForwardMemo, Step};
use super::{
    MorphologyRecognitionCache, RecognitionPos, count_recognition_work, greedy_y_less_rafsi_end,
    rafsi_string_from_with_cache,
};

// A five-letter y-less rafsi and a three-letter short final reach this maximum.
// The y-ending cases add at most three letters to a base of at most five.
const MAX_ENDING_LENGTH: usize = 8;

#[invariant(true)]
#[derive(Debug)]
pub(super) struct RafsiPrefixMemo {
    checked_selected: super::reference_checks::Checked<LookaheadPoint>,
    selected: RefCell<HashMap<LookaheadPoint, Option<RecognitionPos>>>,
    landing: ForwardMemo<BoundedRecognition, RecognitionPos>,
    starts: ForwardMemo<LookaheadPoint, bool>,
}

impl RafsiPrefixMemo {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn new() -> Self {
        Self {
            checked_selected: Default::default(),
            selected: RefCell::new(HashMap::new()),
            landing: ForwardMemo::new(),
            starts: ForwardMemo::new(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn capacity(&self) -> u64 {
        (self.selected.borrow().capacity() + self.landing.capacity() + self.starts.capacity())
            as u64
    }

    /// The number of stored entries, for the table size checks of the tests.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret <= self.capacity())]
    pub(super) fn entries(&self) -> u64 {
        (self.selected.borrow().len() + self.landing.entries() + self.starts.entries()) as u64
    }
}

#[requires(at <= limit && limit <= cache.char_count())]
#[ensures(ret.is_none_or(|next| at < next && next <= limit && next - at <= 5))]
#[bityzba::expensive_ensures(super::reference_checks::once(cache, &cache.storage().rafsi_prefix.checked_selected, LookaheadPoint::new(at, limit), ||
    ret == greedy_y_less_rafsi_end(at, limit, limit, cache)
))]
fn selected_next(cache: &MorphologyRecognitionCache, at: usize, limit: usize) -> Option<usize> {
    let point = LookaheadPoint::new(at, limit);
    if let Some(result) = cache
        .storage()
        .rafsi_prefix
        .selected
        .borrow()
        .get(&point)
        .copied()
    {
        return result.map(|next| next.0);
    }
    count_recognition_work!(GreedyRafsi, Evaluate);
    cache.note_context(at, limit, limit);
    let result = greedy_y_less_rafsi_end(at, limit, limit, cache);
    if !cache.is_cancelled() {
        cache
            .storage()
            .rafsi_prefix
            .selected
            .borrow_mut()
            .insert(point, result.map(RecognitionPos));
        cache.sync_accounted();
    }
    result
}

#[requires(start <= end && end <= limit && limit <= cache.char_count())]
#[ensures(ret >= start && ret <= end)]
#[bityzba::expensive_ensures(cache.storage().rafsi_prefix.landing.check_once(cache, bityzba::new!(BoundedRecognition {
    span: RecognitionSpan::new(start, end), lookahead_end: RecognitionPos(limit),
}), ||
    ret == super::fresh_greedy_landing_cursor(start, end, limit, cache)
))]
pub(super) fn landing(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
    limit: usize,
) -> usize {
    let root = bityzba::new!(BoundedRecognition {
        span: RecognitionSpan::new(start, end),
        lookahead_end: RecognitionPos(limit)
    });
    let result = cache.storage().rafsi_prefix.landing.evaluate(
        root,
        || cache.is_cancelled(),
        |query| {
            count_recognition_work!(GreedyRafsiLanding, Evaluate);
            cache.note_context(query.span.start.0, query.span.end.0, query.lookahead_end.0);
        },
        |query| {
            let at = query.span.start.0;
            let end = query.span.end.0;
            let limit = query.lookahead_end.0;
            let next = if at == end {
                None
            } else {
                match selected_next(cache, at, limit) {
                    Some(primary) if primary > end => {
                        greedy_y_less_rafsi_end(at, end, limit, cache)
                    }
                    primary => primary,
                }
            };
            if let Some(next) = next {
                count_recognition_work!(GreedyRafsiLanding, Follow);
                Step::Read {
                    child: query
                        .with_data(bityzba::data! { span: RecognitionSpan::new(next, end) }),
                    continuation: (),
                }
            } else {
                Step::Complete(RecognitionPos(at))
            }
        },
        |_, (), value| Step::Complete(value),
    );
    cache.sync_accounted();
    result.unwrap_or(RecognitionPos(start)).0
}

#[requires(start <= limit && limit <= cache.char_count())]
#[ensures(true)]
#[bityzba::expensive_ensures(cache.storage().rafsi_prefix.starts.check_once(cache, LookaheadPoint::new(start, limit), ||
    ret == super::fresh_rafsi_string_starts(start, limit, cache)
))]
pub(super) fn starts(cache: &MorphologyRecognitionCache, start: usize, limit: usize) -> bool {
    let result = cache.storage().rafsi_prefix.starts.evaluate(
        LookaheadPoint::new(start, limit),
        || cache.is_cancelled(),
        |point| {
            count_recognition_work!(RafsiPrefix, Evaluate);
            cache.note_context(point.at.0, point.lookahead_end.0, point.lookahead_end.0);
        },
        |point| {
            let at = point.at.0;
            let limit = point.lookahead_end.0;
            if at == limit {
                return Step::Complete(false);
            }
            let next = selected_next(cache, at, limit);
            // If the primary rafsi fits, every such exact query continues at `next`.
            // Otherwise, the exact query needs to test any shorter alternatives.
            let last = next.map_or(limit.min(at.saturating_add(MAX_ENDING_LENGTH)), |next| {
                next - 1
            });
            if (at + 1..=last).any(|end| {
                count_recognition_work!(RafsiPrefix, VisitCandidate);
                rafsi_string_from_with_cache(at, end, limit, cache)
            }) {
                return Step::Complete(true);
            }
            if let Some(next) = next {
                count_recognition_work!(RafsiPrefix, Follow);
                Step::Read {
                    child: LookaheadPoint::new(next, limit),
                    continuation: (),
                }
            } else {
                Step::Complete(false)
            }
        },
        |_, (), value| Step::Complete(value),
    );
    cache.sync_accounted();
    result.unwrap_or(false)
}
