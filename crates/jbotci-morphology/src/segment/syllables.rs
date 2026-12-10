use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use bityzba::{invariant, requires};

use super::recognition_cache::LookaheadPoint;
use super::recognition_cache::{BoundedRecognition, RecognitionSpan};
use super::recognition_eval::{ForwardMemo, Step};
use super::{
    MorphologyRecognitionCache, RecognitionPos, SyllableFlags, append_brivla_onset_ends_unsorted,
    append_parse_nucleus_ends, brivla_onset_has_nucleus_end,
    brivla_onset_has_nucleus_end_at_or_before, count_recognition_work, has_parse_onset_end,
    is_consonant, is_syllabic, is_y, parse_glide_end, recognition_cache,
};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum SyllableKind {
    Vowel,
    Stressed,
    Unstressed,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SyllableQuery {
    point: LookaheadPoint,
    kind: SyllableKind,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ChainTerminal {
    FinalSyllable,
    OnsetAtEnd,
    VowelSyllable,
}

#[invariant(point.at <= *end && *end <= point.lookahead_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ChainQuery {
    point: LookaheadPoint,
    end: RecognitionPos,
    terminal: ChainTerminal,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum StressTerminal {
    WordBoundary,
    Hyphen,
}

impl StressTerminal {
    #[requires(true)]
    #[ensures(true)]
    fn note_successor(self) {
        match self {
            Self::WordBoundary => {
                count_recognition_work!(NucleusStressTail, Follow);
            }
            Self::Hyphen => {
                count_recognition_work!(HyphenStressTail, Follow);
            }
        }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct StressQuery {
    point: LookaheadPoint,
    terminal: StressTerminal,
}

#[invariant(true)]
pub(super) struct Ends {
    all: Rc<[usize]>,
    cap: usize,
}

impl Ends {
    #[requires(true)]
    #[ensures(ret.is_none_or(|end| end <= self.cap))]
    pub(super) fn get(&self, offset: usize) -> Option<usize> {
        self.all.get(offset).copied().filter(|end| *end <= self.cap)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn iter(&self) -> impl Iterator<Item = usize> + '_ {
        self.all.iter().copied().take_while(|end| *end <= self.cap)
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn is_empty(&self) -> bool {
        self.all.first().is_none_or(|end| *end > self.cap)
    }
}

#[invariant(true)]
#[derive(Debug)]
pub(super) struct SyllableMemo {
    flags: ForwardMemo<LookaheadPoint, SyllableFlags>,
    ends: RefCell<HashMap<SyllableQuery, Rc<[usize]>>>,
    chain: ForwardMemo<ChainQuery, bool>,
    stress: ForwardMemo<StressQuery, bool>,
    stressed_syllable: RefCell<HashMap<LookaheadPoint, bool>>,
    checked_successors: super::reference_checks::Checked<BoundedRecognition>,
    checked_ends: super::reference_checks::Checked<SyllableQuery>,
    checked_implicit_stress: super::reference_checks::Checked<LookaheadPoint>,
}

impl SyllableMemo {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn new() -> Self {
        Self {
            flags: ForwardMemo::new(),
            ends: RefCell::new(HashMap::new()),
            chain: ForwardMemo::new(),
            stress: ForwardMemo::new(),
            stressed_syllable: RefCell::new(HashMap::new()),
            checked_successors: Default::default(),
            checked_ends: Default::default(),
            checked_implicit_stress: Default::default(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn capacity(&self) -> u64 {
        (self.flags.capacity()
            + self.ends.borrow().capacity()
            + self.chain.capacity()
            + self.stress.capacity()
            + self.stressed_syllable.borrow().capacity()) as u64
    }

    /// The number of stored entries, for the table size checks of the tests.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret <= self.capacity())]
    pub(super) fn entries(&self) -> u64 {
        (self.flags.entries()
            + self.ends.borrow().len()
            + self.chain.entries()
            + self.stress.entries()
            + self.stressed_syllable.borrow().len()) as u64
    }
}

#[requires(at <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
#[bityzba::expensive_ensures(cache.storage().syllables.flags.check_once(cache, LookaheadPoint::new(at, lookahead_end), || {
    let old = super::syllable_flags_at(cache.nuclei(), at, lookahead_end);
    ret.starts_any == old.starts_any
        && ret.coda_before_syllable == old.coda_before_syllable
        && ret.has_nonempty_coda == old.has_nonempty_coda
}))]
pub(super) fn flags(
    cache: &MorphologyRecognitionCache,
    at: usize,
    lookahead_end: usize,
) -> SyllableFlags {
    let terminal = SyllableFlags {
        starts_any: false,
        coda_before_syllable: false,
        has_nonempty_coda: false,
    };
    if at == lookahead_end {
        return terminal;
    }
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    let value = cache.storage().syllables.flags.evaluate(
        LookaheadPoint::new(at, lookahead_end),
        || cache.is_cancelled(),
        |point| {
            recognition_cache::note_syllable_step();
            count_recognition_work!(SyllableFlags, Evaluate);
            cache.note_context(point.at.0, point.lookahead_end.0, point.lookahead_end.0);
        },
        |point| {
            let at = point.at.0;
            let end = point.lookahead_end.0;
            let onset = brivla_onset_has_nucleus_end_at_or_before(nuclei, at, end);
            if !is_consonant(chars[at]) || onset || at + 1 == end {
                Step::Complete(SyllableFlags {
                    starts_any: onset,
                    coda_before_syllable: false,
                    has_nonempty_coda: super::coda_reaches_pause(chars, at, end),
                })
            } else {
                count_recognition_work!(SyllableFlags, Follow);
                Step::Read {
                    child: LookaheadPoint::new(at + 1, end),
                    continuation: is_syllabic(chars[at + 1]),
                }
            }
        },
        |point, next_is_syllabic, next| {
            let starts_any = next_is_syllabic && next.has_nonempty_coda;
            let coda_before_syllable = !starts_any && next.starts_any;
            Step::Complete(SyllableFlags {
                starts_any,
                coda_before_syllable,
                has_nonempty_coda: coda_before_syllable
                    || super::coda_reaches_pause(chars, point.at.0, point.lookahead_end.0),
            })
        },
    );
    cache.sync_accounted();
    value.unwrap_or(terminal)
}

#[requires(at <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret.is_none_or(|next| at < next && next - at <= 2 && next <= lookahead_end))]
fn coda_successor(
    cache: &MorphologyRecognitionCache,
    at: usize,
    lookahead_end: usize,
) -> Option<usize> {
    if at == lookahead_end {
        return None;
    }
    // The medial branch requires a syllable immediately after its consonant.
    // In a terminal coda the next position is either the pause or the final
    // consonant, so it cannot start that syllable.
    if flags(cache, at, lookahead_end).coda_before_syllable {
        Some(at + 1)
    } else {
        super::coda_reaches_pause(cache.chars(), at, lookahead_end).then_some(lookahead_end)
    }
}

#[requires(at <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret.is_none_or(|next| matches!(next - at, 2 | 3) && next <= end))]
#[bityzba::expensive_ensures(super::reference_checks::once(cache, &cache.storage().syllables.checked_successors, bityzba::new!(BoundedRecognition {
    span: RecognitionSpan::new(at, end), lookahead_end: RecognitionPos(lookahead_end),
}), ||
    ret.iter().copied().eq(super::consonantal_syllable_ends(cache.nuclei(), at, end, lookahead_end))
))]
pub(super) fn consonantal_successor(
    cache: &MorphologyRecognitionCache,
    at: usize,
    end: usize,
    lookahead_end: usize,
) -> Option<usize> {
    let chars = cache.chars();
    if end - at < 2 || !is_consonant(chars[at]) || !is_syllabic(chars[at + 1]) {
        return None;
    }
    // The medial branch reads to L, and its endpoint fits only when it is at
    // or before E. The terminal branch always ends at L, so filtering at E
    // keeps it exactly when E equals L. For rmk this keeps 3 at E=L=3,
    // and drops it at E=2, L=3.
    coda_successor(cache, at + 1, lookahead_end).filter(|&next| next <= end)
}

#[requires(at <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret.cap == end)]
#[bityzba::expensive_ensures(super::reference_checks::once(cache, &cache.storage().syllables.checked_ends, SyllableQuery { point: LookaheadPoint::new(at, lookahead_end), kind }, || {
    let nuclei = cache.nuclei();
    let reference = if kind == SyllableKind::Vowel {
        super::syllable_ends(nuclei, at, lookahead_end, lookahead_end)
    } else {
        let mut vowels = ends(cache, at, lookahead_end, lookahead_end, SyllableKind::Vowel)
            .iter()
            .filter(|&end| {
                let marked = super::syllable_has_explicit_stress(cache.chars(), at, end);
                let stressed = marked || implicit_stress(cache, end, lookahead_end);
                stressed == (kind == SyllableKind::Stressed)
            })
            .collect::<Vec<_>>();
        if kind == SyllableKind::Unstressed {
            vowels.extend(consonantal_successor(cache, at, lookahead_end, lookahead_end));
            vowels.sort_unstable();
            vowels.dedup();
        }
        vowels
    };
    ret.all.iter().copied().eq(reference)
}))]
pub(super) fn ends(
    cache: &MorphologyRecognitionCache,
    at: usize,
    end: usize,
    lookahead_end: usize,
    kind: SyllableKind,
) -> Ends {
    let key = SyllableQuery {
        point: LookaheadPoint::new(at, lookahead_end),
        kind,
    };
    let existing = cache.storage().syllables.ends.borrow().get(&key).cloned();
    if let Some(all) = existing {
        return Ends { all, cap: end };
    }
    if cache.is_cancelled() {
        return Ends {
            all: Rc::from([]),
            cap: end,
        };
    }
    count_recognition_work!(SyllableEnds, Evaluate);
    cache.note_context(at, lookahead_end, lookahead_end);
    let all = match kind {
        SyllableKind::Vowel => vowel_ends(cache, at, lookahead_end),
        SyllableKind::Stressed | SyllableKind::Unstressed => {
            let vowels = ends(cache, at, lookahead_end, lookahead_end, SyllableKind::Vowel);
            let mut result = vowels
                .iter()
                .filter(|&next| {
                    let stressed = cache.ranges().has_stress(at, next)
                        || implicit_stress(cache, next, lookahead_end);
                    stressed == (kind == SyllableKind::Stressed)
                })
                .collect::<Vec<_>>();
            if kind == SyllableKind::Unstressed {
                result.extend(consonantal_successor(
                    cache,
                    at,
                    lookahead_end,
                    lookahead_end,
                ));
                result.sort_unstable();
                result.dedup();
            }
            result
        }
    };
    if cache.is_cancelled() {
        return Ends {
            all: Rc::from([]),
            cap: end,
        };
    }
    count_recognition_work!(SyllableEnds, RetainEndpoint, all.len() as u64);
    let all = Rc::<[usize]>::from(all);
    #[cfg(test)]
    cache.note_endpoint_payload(&all);
    cache
        .storage()
        .syllables
        .ends
        .borrow_mut()
        .insert(key, Rc::clone(&all));
    cache.sync_accounted();
    Ends { all, cap: end }
}

#[requires(at <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret.iter().all(|&end| at < end && end <= lookahead_end))]
fn vowel_ends(cache: &MorphologyRecognitionCache, at: usize, lookahead_end: usize) -> Vec<usize> {
    let nuclei = cache.nuclei();
    let chars = cache.chars();
    let mut onset_ends = Vec::with_capacity(7);
    let mut nucleus_ends = Vec::with_capacity(2);
    let mut result = Vec::new();
    append_brivla_onset_ends_unsorted(nuclei, at, &mut onset_ends);
    for onset_end in onset_ends {
        if chars.get(onset_end).is_some_and(|&value| is_y(value)) {
            continue;
        }
        nucleus_ends.clear();
        append_parse_nucleus_ends(nuclei, onset_end, &mut nucleus_ends);
        for &nucleus_end in &nucleus_ends {
            if nucleus_end <= lookahead_end {
                result.push(nucleus_end);
                result.extend(coda_successor(cache, nucleus_end, lookahead_end));
            }
        }
    }
    result.sort_unstable();
    result.dedup();
    result
}

#[requires(at <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
#[bityzba::expensive_ensures(cache.storage().syllables.chain.check_once(cache, bityzba::new!(ChainQuery { point: LookaheadPoint::new(at, lookahead_end), end: RecognitionPos(end), terminal }), ||
    ret == reference_chain(cache, at, end, lookahead_end, terminal)
))]
pub(super) fn chain(
    cache: &MorphologyRecognitionCache,
    at: usize,
    end: usize,
    lookahead_end: usize,
    terminal: ChainTerminal,
) -> bool {
    let root = bityzba::new!(ChainQuery {
        point: LookaheadPoint::new(at, lookahead_end),
        end: RecognitionPos(end),
        terminal
    });
    let value = cache.storage().syllables.chain.evaluate(
        root,
        || cache.is_cancelled(),
        |query| {
            count_recognition_work!(ConsonantalChain, Evaluate);
            cache.note_context(query.point.at.0, query.end.0, query.point.lookahead_end.0);
        },
        |query| {
            let at = query.point.at.0;
            let end = query.end.0;
            let lookahead_end = query.point.lookahead_end.0;
            let accepts = match query.terminal {
                ChainTerminal::FinalSyllable => final_syllable(cache, at, end),
                ChainTerminal::OnsetAtEnd => {
                    cache.chars().get(at) != Some(&'\'')
                        && has_parse_onset_end(cache.nuclei(), at, end)
                }
                ChainTerminal::VowelSyllable => {
                    !ends(cache, at, end, lookahead_end, SyllableKind::Vowel).is_empty()
                }
            };
            if accepts {
                Step::Complete(true)
            } else if let Some(next) = consonantal_successor(cache, at, end, lookahead_end) {
                count_recognition_work!(ConsonantalChain, Follow);
                Step::Read {
                    child: query.with_data(
                        bityzba::data! { point: LookaheadPoint::new(next, lookahead_end) },
                    ),
                    continuation: (),
                }
            } else {
                Step::Complete(false)
            }
        },
        |_, (), value| Step::Complete(value),
    );
    cache.sync_accounted();
    value.unwrap_or(false)
}

/// Walk the separately checked edges and evaluate the terminal directly.
#[requires(at <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn reference_chain(
    cache: &MorphologyRecognitionCache,
    mut at: usize,
    end: usize,
    lookahead_end: usize,
    terminal: ChainTerminal,
) -> bool {
    let nuclei = cache.nuclei();
    loop {
        let accepts = match terminal {
            ChainTerminal::FinalSyllable => super::final_syllable_slice(nuclei, at, end),
            ChainTerminal::OnsetAtEnd => {
                cache.chars().get(at) != Some(&'\'') && has_parse_onset_end(nuclei, at, end)
            }
            ChainTerminal::VowelSyllable => {
                ends(cache, at, end, lookahead_end, SyllableKind::Vowel)
                    .iter()
                    .next()
                    .is_some()
            }
        };
        if accepts {
            return true;
        }
        let Some(next) = consonantal_successor(cache, at, end, lookahead_end) else {
            return false;
        };
        at = next;
    }
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
#[bityzba::expensive_ensures(ret == super::final_syllable_slice(cache.nuclei(), start, end))]
pub(super) fn final_syllable(cache: &MorphologyRecognitionCache, start: usize, end: usize) -> bool {
    !cache.ranges().has_stress(start, end)
        && brivla_onset_has_nucleus_end(cache.nuclei(), start, end, true)
}

#[requires(at <= limit && limit <= cache.char_count())]
#[ensures(true)]
#[bityzba::expensive_ensures(super::reference_checks::once(cache, &cache.storage().syllables.checked_implicit_stress, LookaheadPoint::new(at, limit), ||
    ret == (reference_chain(cache, at, limit, limit, ChainTerminal::FinalSyllable)
        || super::stress_tail_through_hyphen(cache.nuclei(), at, limit))
))]
pub(super) fn implicit_stress(cache: &MorphologyRecognitionCache, at: usize, limit: usize) -> bool {
    let key = LookaheadPoint::new(at, limit);
    if let Some(value) = cache
        .storage()
        .syllables
        .stressed_syllable
        .borrow()
        .get(&key)
        .copied()
    {
        return value;
    }
    count_recognition_work!(ImplicitStress, Evaluate);
    cache.note_context(at, limit, limit);
    let value = final_syllable(cache, at, limit)
        || consonantal_successor(cache, at, limit, limit)
            .is_some_and(|next| chain(cache, next, limit, limit, ChainTerminal::FinalSyllable))
        || stress_tail(cache, at, limit, StressTerminal::Hyphen);
    if !cache.is_cancelled() {
        cache
            .storage()
            .syllables
            .stressed_syllable
            .borrow_mut()
            .insert(key, value);
        cache.sync_accounted();
    }
    value
}

#[requires(at <= limit && limit <= cache.char_count())]
#[ensures(true)]
#[bityzba::expensive_ensures(cache.storage().syllables.stress.check_once(cache, StressQuery { point: LookaheadPoint::new(at, limit), terminal }, || {
    let nuclei = cache.nuclei();
    ret == match terminal {
        StressTerminal::WordBoundary => super::nucleus_has_implicit_stress_uncached(at, limit, cache),
        StressTerminal::Hyphen => super::stress_tail_through_hyphen(nuclei, at, limit),
    }
}))]
pub(super) fn stress_tail(
    cache: &MorphologyRecognitionCache,
    at: usize,
    limit: usize,
    terminal: StressTerminal,
) -> bool {
    let root = StressQuery {
        point: LookaheadPoint::new(at, limit),
        terminal,
    };
    let value = cache.storage().syllables.stress.evaluate(
        root,
        || cache.is_cancelled(),
        |query| {
            match query.terminal {
                StressTerminal::WordBoundary => {
                    count_recognition_work!(NucleusStressTail, Evaluate);
                }
                StressTerminal::Hyphen => {
                    count_recognition_work!(HyphenStressTail, Evaluate);
                }
            }
            cache.note_context(
                query.point.at.0,
                query.point.lookahead_end.0,
                query.point.lookahead_end.0,
            );
        },
        |query| {
            let at = query.point.at.0;
            let limit = query.point.lookahead_end.0;
            let accepts = match query.terminal {
                StressTerminal::WordBoundary => {
                    super::stress_tail_reaches_boundary(at, limit, cache)
                }
                StressTerminal::Hyphen => hyphen_terminal(cache, at, limit),
            };
            if accepts {
                return Step::Complete(true);
            }
            let consonant = (at < limit && is_consonant(cache.chars()[at])).then_some(at + 1);
            let glide = parse_glide_end(cache.nuclei(), at).filter(|&next| next <= limit);
            if let Some(next) = consonant.or(glide) {
                query.terminal.note_successor();
                Step::Read {
                    child: StressQuery {
                        point: LookaheadPoint::new(next, limit),
                        ..query
                    },
                    continuation: if consonant.is_some() {
                        glide.filter(|&glide| glide != next)
                    } else {
                        None
                    },
                }
            } else {
                Step::Complete(false)
            }
        },
        |query, remaining, value| {
            if !value && let Some(next) = remaining {
                query.terminal.note_successor();
                Step::Read {
                    child: StressQuery {
                        point: LookaheadPoint::new(next, query.point.lookahead_end.0),
                        ..query
                    },
                    continuation: None,
                }
            } else {
                Step::Complete(value)
            }
        },
    );
    cache.sync_accounted();
    value.unwrap_or(false)
}

#[requires(at <= limit && limit <= cache.char_count())]
#[ensures(true)]
fn hyphen_terminal(cache: &MorphologyRecognitionCache, at: usize, limit: usize) -> bool {
    let chars = cache.chars();
    if at == limit || (chars[at] != '\'' && !is_y(chars[at])) {
        return false;
    }
    let after = at + 1;
    ends(cache, after, limit, limit, SyllableKind::Vowel)
        .iter()
        .any(|end| end == limit)
        || (chars[at] == '\''
            && after < limit
            && is_y(chars[after])
            && ends(cache, after + 1, limit, limit, SyllableKind::Vowel)
                .iter()
                .any(|end| end == limit))
}
