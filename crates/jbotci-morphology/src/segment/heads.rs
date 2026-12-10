use std::cell::RefCell;
use std::collections::HashMap;

use bityzba::{invariant, requires};

use super::recognition_cache::LookaheadPoint;
use super::recognition_eval::{ForwardMemo, Step};
use super::syllables::{self, ChainTerminal, Ends, SyllableKind};
use super::{
    MorphologyRecognitionCache, RecognitionPos, cmavo_word_slice_with_cache,
    count_recognition_work, has_parse_onset_end, rafsi_string_starts_slice_with_cache,
    slinkuhi_slice_with_cache, starts_with_onset,
};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum HeadKind {
    Brivla,
    Fuhivla,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Eligibility {
    point: LookaheadPoint,
    kind: HeadKind,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum HeadTailKind {
    ExactEnd,
    FuhivlaCore,
    StressedBrivlaRafsi,
    StressedFuhivlaRafsi,
    FuhivlaBaseOnset,
}

#[invariant(point.at <= *end && *end <= point.lookahead_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct HeadTailQuery {
    point: LookaheadPoint,
    end: RecognitionPos,
    tail: HeadTailKind,
}

type HeadCheck = (HeadKind, HeadTailQuery);

#[invariant(next > &0)]
struct RemainingEdges {
    ends: Ends,
    next: usize,
}

#[invariant(true)]
#[derive(Debug)]
pub(super) struct HeadMemo {
    checked_eligible: super::reference_checks::Checked<Eligibility>,
    checked_two_syllables: super::reference_checks::Checked<LookaheadPoint>,
    eligible: RefCell<HashMap<Eligibility, bool>>,
    folds: ForwardMemo<HeadTailQuery, bool>,
    two_syllables: RefCell<HashMap<LookaheadPoint, bool>>,
    checked: super::reference_checks::Checked<HeadCheck>,
}

impl HeadMemo {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn new() -> Self {
        Self {
            checked_eligible: Default::default(),
            checked_two_syllables: Default::default(),
            eligible: RefCell::new(HashMap::new()),
            folds: ForwardMemo::new(),
            two_syllables: RefCell::new(HashMap::new()),
            checked: Default::default(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn capacity(&self) -> u64 {
        (self.eligible.borrow().capacity()
            + self.folds.capacity()
            + self.two_syllables.borrow().capacity()) as u64
    }

    /// The number of stored entries, for the table size checks of the tests.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret <= self.capacity())]
    pub(super) fn entries(&self) -> u64 {
        (self.eligible.borrow().len() + self.folds.entries() + self.two_syllables.borrow().len())
            as u64
    }
}

#[requires(start <= limit && limit <= cache.char_count())]
#[ensures(true)]
#[bityzba::expensive_ensures(super::reference_checks::once(cache, &cache.storage().heads.checked_two_syllables, LookaheadPoint::new(start, limit), || {
    let nuclei = cache.nuclei();
    ret == super::syllable_ends(nuclei, start, limit, limit)
        .into_iter()
        .any(|next| syllables::chain(cache, next, limit, limit, ChainTerminal::VowelSyllable))
}))]
pub(super) fn two_syllables(
    cache: &MorphologyRecognitionCache,
    start: usize,
    limit: usize,
) -> bool {
    if start == limit || cache.is_cancelled() {
        return false;
    }
    let key = LookaheadPoint::new(start, limit);
    if let Some(value) = cache
        .storage()
        .heads
        .two_syllables
        .borrow()
        .get(&key)
        .copied()
    {
        return value;
    }
    count_recognition_work!(TwoSyllableLookahead, Evaluate);
    cache.note_context(start, limit, limit);
    let value = syllables::ends(cache, start, limit, limit, SyllableKind::Vowel)
        .iter()
        .any(|next| {
            count_recognition_work!(TwoSyllableLookahead, Follow);
            syllables::chain(cache, next, limit, limit, ChainTerminal::VowelSyllable)
        });
    if !cache.is_cancelled() {
        cache
            .storage()
            .heads
            .two_syllables
            .borrow_mut()
            .insert(key, value);
        cache.sync_accounted();
    }
    value
}

#[requires(start <= limit && limit <= cache.char_count())]
#[ensures(true)]
#[bityzba::expensive_ensures(super::reference_checks::once(cache, &cache.storage().heads.checked_eligible, Eligibility {
    point: LookaheadPoint::new(start, limit), kind,
}, || {
    let excludes_rafsi = kind == HeadKind::Brivla
        || !rafsi_string_starts_slice_with_cache(start, limit, cache);
    ret == (excludes_rafsi
        && cache.chars().get(start) != Some(&'\'')
        && starts_with_onset(cache.nuclei(), start)
        && !cmavo_word_slice_with_cache(start, limit, cache)
        && !slinkuhi_slice_with_cache(start, limit, cache))
}))]
pub(super) fn eligible(
    cache: &MorphologyRecognitionCache,
    start: usize,
    limit: usize,
    kind: HeadKind,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }
    let key = Eligibility {
        point: LookaheadPoint::new(start, limit),
        kind,
    };
    if let Some(value) = cache.storage().heads.eligible.borrow().get(&key).copied() {
        return value;
    }
    count_recognition_work!(HeadEligibility, Evaluate);
    cache.note_context(start, limit, limit);
    let value = match kind {
        HeadKind::Brivla => {
            cache.chars().get(start) != Some(&'\'')
                && starts_with_onset(cache.nuclei(), start)
                && !cmavo_word_slice_with_cache(start, limit, cache)
                && !slinkuhi_slice_with_cache(start, limit, cache)
        }
        HeadKind::Fuhivla => {
            !rafsi_string_starts_slice_with_cache(start, limit, cache)
                && eligible(cache, start, limit, HeadKind::Brivla)
        }
    };
    if !cache.is_cancelled() {
        cache
            .storage()
            .heads
            .eligible
            .borrow_mut()
            .insert(key, value);
        cache.sync_accounted();
    }
    value
}

#[requires(start <= end && end <= limit && limit <= cache.char_count())]
#[ensures(true)]
#[bityzba::expensive_ensures(
    super::reference_checks::once(cache, &cache.storage().heads.checked, (kind, bityzba::new!(HeadTailQuery {
            point: LookaheadPoint::new(start, limit), end: RecognitionPos(end), tail,
        })), || ret == {
        let endpoints = match kind {
            HeadKind::Brivla => super::fresh_brivla_head_ends(start, end, limit, cache),
            HeadKind::Fuhivla => super::fresh_fuhivla_head_ends(start, end, limit, cache),
        };
        let nuclei = cache.nuclei();
        endpoints.iter().copied().any(|at| match tail {
            HeadTailKind::ExactEnd => at == end,
            HeadTailKind::FuhivlaCore => syllables::ends(cache, at, end, limit, SyllableKind::Stressed)
                .iter()
                .any(|next| syllables::chain(cache, next, end, limit, ChainTerminal::FinalSyllable)),
            HeadTailKind::StressedBrivlaRafsi => {
                at < end
                    && syllables::ends(cache, at, end, limit, SyllableKind::Stressed)
                        .iter()
                        .any(|next| next == end)
            }
            HeadTailKind::StressedFuhivlaRafsi => {
                at < end
                    && syllables::ends(cache, at, end, limit, SyllableKind::Stressed)
                        .iter()
                        .any(|next| {
                            syllables::chain(cache, next, end, limit, ChainTerminal::OnsetAtEnd)
                        })
            }
            HeadTailKind::FuhivlaBaseOnset => {
                start < at
                    && at < end
                    && cache.chars().get(at) != Some(&'\'')
                    && super::has_parse_onset_end(nuclei, at, end)
            }
        })
    })
)]
pub(super) fn accepts(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
    limit: usize,
    kind: HeadKind,
    tail: HeadTailKind,
) -> bool {
    if !eligible(cache, start, limit, kind) {
        return false;
    }
    if tail == HeadTailKind::FuhivlaBaseOnset {
        // This alternative requires at least one `unstressed_syllable` before the onset.
        return syllables::ends(cache, start, end, limit, SyllableKind::Unstressed)
            .iter()
            .any(|next| {
                count_recognition_work!(HeadTail, VisitCandidate);
                fold(cache, next, end, limit, tail)
            });
    }
    fold(cache, start, end, limit, tail)
}

#[requires(at <= end && end <= limit && limit <= cache.char_count())]
#[ensures(true)]
fn fold(
    cache: &MorphologyRecognitionCache,
    at: usize,
    end: usize,
    limit: usize,
    tail: HeadTailKind,
) -> bool {
    let root = bityzba::new!(HeadTailQuery {
        point: LookaheadPoint::new(at, limit),
        end: RecognitionPos(end),
        tail
    });
    let value = cache.storage().heads.folds.evaluate(
        root,
        || cache.is_cancelled(),
        |query| {
            count_recognition_work!(HeadTail, Evaluate);
            cache.note_context(query.point.at.0, query.end.0, query.point.lookahead_end.0);
        },
        |query| {
            let at = query.point.at.0;
            let end = query.end.0;
            let limit = query.point.lookahead_end.0;
            if tail_accepts(cache, query) {
                Step::Complete(true)
            } else {
                let ends = syllables::ends(cache, at, end, limit, SyllableKind::Unstressed);
                read_next(query, ends, 0)
            }
        },
        |query, remaining, value| {
            if value {
                Step::Complete(true)
            } else {
                let remaining = remaining.into_data();
                read_next(query, remaining.ends, remaining.next)
            }
        },
    );
    cache.sync_accounted();
    value.unwrap_or(false)
}

#[requires(true)]
#[ensures(true)]
fn read_next(
    query: HeadTailQuery,
    ends: Ends,
    next: usize,
) -> Step<HeadTailQuery, bool, RemainingEdges> {
    if let Some(child) = ends.get(next) {
        count_recognition_work!(HeadTail, Follow);
        Step::Read {
            child: query.with_data(
                bityzba::data! { point: LookaheadPoint::new(child, query.point.lookahead_end.0) },
            ),
            continuation: bityzba::new!(RemainingEdges {
                ends,
                next: next + 1
            }),
        }
    } else {
        Step::Complete(false)
    }
}

#[requires(query.point.lookahead_end.0 <= cache.char_count())]
#[ensures(true)]
fn tail_accepts(cache: &MorphologyRecognitionCache, query: HeadTailQuery) -> bool {
    let at = query.point.at.0;
    let end = query.end.0;
    let limit = query.point.lookahead_end.0;
    match query.tail {
        HeadTailKind::ExactEnd => at == end,
        HeadTailKind::FuhivlaBaseOnset => {
            at < end
                && cache.chars().get(at) != Some(&'\'')
                && has_parse_onset_end(cache.nuclei(), at, end)
        }
        HeadTailKind::StressedBrivlaRafsi => {
            syllables::ends(cache, at, end, limit, SyllableKind::Stressed)
                .iter()
                .any(|next| next == end)
        }
        HeadTailKind::StressedFuhivlaRafsi => {
            syllables::ends(cache, at, end, limit, SyllableKind::Stressed)
                .iter()
                .any(|next| syllables::chain(cache, next, end, limit, ChainTerminal::OnsetAtEnd))
        }
        HeadTailKind::FuhivlaCore => syllables::ends(cache, at, end, limit, SyllableKind::Stressed)
            .iter()
            .any(|next| syllables::chain(cache, next, end, limit, ChainTerminal::FinalSyllable)),
    }
}
