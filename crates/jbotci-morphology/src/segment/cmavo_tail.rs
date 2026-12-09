use bityzba::{invariant, requires};

use super::recognition_cache::{BoundedRecognition, RecognitionSpan};
use super::recognition_eval::Step;
use super::{
    MorphologyRecognitionCache, RecognitionPos, acute_vowel, cmavo_consonant_nucleus,
    cmavo_span_glide_end, consonant_cluster_follows, count_recognition_work, digit_to_cmavo,
    is_consonant, is_y, normalize_vowel,
};

#[invariant(::Single(_) => true)]
#[invariant(::Diphthong => true)]
#[derive(Debug, Clone, Copy)]
pub(super) enum NucleusPart {
    Single(char),
    Diphthong { first: char, glide: char },
}

impl NucleusPart {
    #[requires(true)]
    #[ensures(true)]
    fn canonical_len(self) -> usize {
        match self {
            Self::Single(value) => canonical_char_len(value),
            Self::Diphthong { first, glide } => {
                canonical_char_len(first) + canonical_char_len(glide)
            }
        }
    }

    #[requires(true)]
    #[ensures(out.len() > old(out.len()))]
    fn append(self, out: &mut String) {
        match self {
            Self::Single(value) => {
                count_recognition_work!(Emission, Emit);
                out.push(value);
            }
            Self::Diphthong { first, glide } => {
                count_recognition_work!(Emission, Emit, 2);
                out.push(first);
                out.push(glide);
            }
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn canonical_char_len(value: char) -> usize {
    let mut utf8 = [0; 4];
    crate::canonical_text_chars(value.encode_utf8(&mut utf8)).count()
}

#[invariant(true)]
#[derive(Debug, Clone, Copy)]
pub(super) struct Tail {
    nucleus: NucleusPart,
    next: Option<RecognitionPos>,
    canonical_len: usize,
}

#[invariant(true)]
struct Trial {
    end: usize,
    nucleus: NucleusPart,
}

#[invariant(true)]
struct Unfinished {
    part: NucleusPart,
    next: RecognitionPos,
    try_single: bool,
}

#[invariant(::Ys => true)]
#[invariant(::Digit(_) => true)]
#[invariant(::WithNuclei => true)]
#[derive(Debug, Clone, Copy)]
pub(super) enum Form {
    Ys,
    Digit(&'static str),
    WithNuclei {
        onset: Option<char>,
        first_nucleus: RecognitionPos,
        tail: Tail,
    },
}

#[invariant(true)]
pub(crate) struct Witness<'a> {
    cache: &'a MorphologyRecognitionCache,
    bounds: BoundedRecognition,
    form: Form,
}

impl Witness<'_> {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn canonical_len(&self) -> usize {
        match self.form {
            Form::Ys => self.bounds.span.end.0 - self.bounds.span.start.0,
            Form::Digit(text) => crate::canonical_text_chars(text).count(),
            Form::WithNuclei { onset, tail, .. } => {
                onset.map_or(0, canonical_char_len) + tail.canonical_len
            }
        }
    }

    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub(crate) fn render(&self) -> String {
        let mut out = String::new();
        match self.form {
            Form::Ys => {
                let part = &self.cache.chars()[self.bounds.span.start.0..self.bounds.span.end.0];
                count_recognition_work!(Emission, Emit, part.len() as u64);
                out.extend(part);
            }
            Form::Digit(text) => {
                count_recognition_work!(Emission, Emit, text.len() as u64);
                out.push_str(text);
            }
            Form::WithNuclei {
                onset,
                first_nucleus,
                mut tail,
            } => {
                if let Some(value) = onset {
                    count_recognition_work!(Emission, Emit);
                    out.push(value);
                }
                let mut key = self.bounds.with_data(bityzba::data! {
                    span: RecognitionSpan::new(first_nucleus.0, self.bounds.span.end.0),
                });
                loop {
                    tail.nucleus.append(&mut out);
                    let Some(next) = tail.next else {
                        break;
                    };
                    count_recognition_work!(Emission, Emit);
                    out.push('\'');
                    key = key.with_data(bityzba::data! {
                        span: RecognitionSpan::new(next.0, key.span.end.0),
                    });
                    tail = self
                        .cache
                        .cmavo_tail
                        .completed(key)
                        .flatten()
                        .expect("the accepted tail stored each successor");
                }
            }
        }
        out
    }
}

#[requires(start <= end && end <= limit && limit <= cache.char_count())]
#[ensures(ret.is_some() -> start < end)]
#[bityzba::expensive_ensures(super::reference_checks::once(cache, &cache.checked_cmavo, bityzba::new!(BoundedRecognition {
    span: RecognitionSpan::new(start, end), lookahead_end: RecognitionPos(limit),
}), ||
    ret.as_ref().map(Witness::render) == super::fresh_cmavo_form(cache, start, end, limit)
))]
pub(crate) fn form(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
    limit: usize,
) -> Option<Witness<'_>> {
    if start == end || cache.is_cancelled() {
        return None;
    }
    let bounds = bityzba::new!(BoundedRecognition {
        span: RecognitionSpan::new(start, end),
        lookahead_end: RecognitionPos(limit),
    });
    let stored = cache.cmavo_form.borrow().get(&bounds).copied();
    let found = if let Some(stored) = stored {
        stored
    } else {
        let found = recognize_form(cache, bounds);
        if !cache.is_cancelled() {
            cache.cmavo_form.borrow_mut().insert(bounds, found);
            cache.sync_accounted();
        }
        found
    };
    Some(Witness {
        cache,
        bounds,
        form: found?,
    })
}

#[requires(bounds.span.start < bounds.span.end && bounds.lookahead_end.0 <= cache.char_count())]
#[ensures(true)]
fn recognize_form(cache: &MorphologyRecognitionCache, bounds: BoundedRecognition) -> Option<Form> {
    count_recognition_work!(CmavoForm, Evaluate);
    let start = bounds.span.start.0;
    let end = bounds.span.end.0;
    let limit = bounds.lookahead_end.0;
    cache.note_context(start, end, limit);
    let chars = cache.chars();
    let result = if cache.ranges().y_count(start, end) == end - start {
        if end < limit && is_y(chars[end]) {
            return None;
        }
        Form::Ys
    } else if end - start == 1 && chars[start].is_ascii_digit() {
        Form::Digit(digit_to_cmavo(chars[start])?)
    } else {
        if chars[start] == '\'' || consonant_cluster_follows(chars, start, limit) {
            return None;
        }
        let (onset, first) =
            if let Some((glide, at)) = cmavo_span_glide_end(cache.nuclei(), start, end) {
                (Some(glide), at)
            } else if is_consonant(chars[start]) {
                (
                    Some(chars[start]),
                    cmavo_consonant_nucleus(cache.nuclei(), start, end)?,
                )
            } else {
                (None, start)
            };
        let root = bounds.with_data(bityzba::data! { span: RecognitionSpan::new(first, end) });
        let tail = cache.cmavo_tail.evaluate(
            root,
            || cache.is_cancelled(),
            |key| {
                count_recognition_work!(CmavoTail, Evaluate);
                cache.note_context(key.span.start.0, key.span.end.0, key.lookahead_end.0);
            },
            |key| try_diphthong(cache, key),
            |key, previous, tail| {
                if let Some(tail) = tail {
                    Step::Complete(Some(Tail {
                        nucleus: previous.part,
                        next: Some(previous.next),
                        canonical_len: previous.part.canonical_len() + 1 + tail.canonical_len,
                    }))
                } else if previous.try_single {
                    try_single(cache, key)
                } else {
                    Step::Complete(None)
                }
            },
        );
        cache.sync_accounted();
        Form::WithNuclei {
            onset,
            first_nucleus: RecognitionPos(first),
            tail: tail.flatten()?,
        }
    };
    Some(result)
}

type TailStep = Step<BoundedRecognition, Option<Tail>, Unfinished>;

#[requires(key.lookahead_end.0 <= cache.char_count())]
#[ensures(true)]
fn try_diphthong(cache: &MorphologyRecognitionCache, key: BoundedRecognition) -> TailStep {
    let at = key.span.start.0;
    if let Some((glide, end)) = cache.nuclei().diphthong_end(at, key.lookahead_end.0) {
        let first = normalize_vowel(cache.chars()[at]);
        let first = if cache.ranges().has_stress(at, end) {
            acute_vowel(first)
        } else {
            first
        };
        let trial = Trial {
            end,
            nucleus: NucleusPart::Diphthong { first, glide },
        };
        if let Some(step) = follow_trial(cache, key, trial, true) {
            return step;
        }
    }
    try_single(cache, key)
}

#[requires(key.lookahead_end.0 <= cache.char_count())]
#[ensures(true)]
fn try_single(cache: &MorphologyRecognitionCache, key: BoundedRecognition) -> TailStep {
    let at = key.span.start.0;
    if let Some(end) = cache.nuclei().single_end(at, key.lookahead_end.0) {
        let value = cache.chars()[at];
        let value = if is_y(value) {
            value
        } else {
            normalize_vowel(value)
        };
        let trial = Trial {
            end,
            nucleus: NucleusPart::Single(value),
        };
        if let Some(step) = follow_trial(cache, key, trial, false) {
            return step;
        }
    }
    Step::Complete(None)
}

#[requires(key.lookahead_end.0 <= cache.char_count())]
#[requires(key.span.start.0 < trial.end && trial.end <= key.lookahead_end.0)]
#[ensures(true)]
fn follow_trial(
    cache: &MorphologyRecognitionCache,
    key: BoundedRecognition,
    trial: Trial,
    try_single: bool,
) -> Option<TailStep> {
    let end = key.span.end.0;
    let limit = key.lookahead_end.0;
    if trial.end > end {
        return None;
    }
    if trial.end == end {
        let allowed = !cache.ranges().has_stress(key.span.start.0, end)
            || !consonant_cluster_follows(cache.chars(), end, limit);
        return allowed.then_some(Step::Complete(Some(Tail {
            nucleus: trial.nucleus,
            next: None,
            canonical_len: trial.nucleus.canonical_len(),
        })));
    }
    if cache.chars().get(trial.end) != Some(&'\'') {
        return None;
    }
    let next = trial.end + 1;
    count_recognition_work!(CmavoTail, Follow);
    Some(Step::Read {
        child: key.with_data(bityzba::data! { span: RecognitionSpan::new(next, end) }),
        continuation: Unfinished {
            part: trial.nucleus,
            next: RecognitionPos(next),
            try_single,
        },
    })
}

/// The one nucleus of a cmavo tail that starts at `at`, for one lookahead end.
///
/// The tail tries a diphthong first and a single vowel second. On letters
/// without commas, at most one of the two exists at a position (claim F4b of
/// #1253), so each position has one trial end. `closes` tells whether a tail
/// can end after this nucleus, and `next` is the position after an
/// apostrophe that continues the tail.
#[invariant(single_end.is_none() || diphthong_end.is_none(), "a single vowel and a diphthong never start at one letter (F4b)")]
#[invariant(single_end.or(*diphthong_end).is_some_and(|end| *at < end))]
#[invariant(next.is_none_or(|next| single_end.or(*diphthong_end) == Some(next - 1)))]
#[derive(Debug, Clone, Copy)]
pub(super) struct ChainStep {
    at: usize,
    single_end: Option<usize>,
    diphthong_end: Option<usize>,
    nucleus_len: usize,
    closes: bool,
    next: Option<usize>,
}

impl ChainStep {
    #[requires(true)]
    #[ensures(ret > self.at)]
    fn end(&self) -> usize {
        self.single_end
            .or(self.diphthong_end)
            .expect("a chain step has one trial end")
    }
}

/// The chain step at `at`, computed as `try_diphthong` and `try_single` do.
#[requires(at <= limit && limit <= cache.char_count())]
#[ensures(ret.as_ref().is_none_or(|step| step.at == at && step.end() <= limit))]
pub(super) fn chain_step(
    cache: &MorphologyRecognitionCache,
    at: usize,
    limit: usize,
) -> Option<ChainStep> {
    let key = super::recognition_cache::LookaheadPoint::new(at, limit);
    if let Some(step) = cache.cmavo_chain.borrow().get(&key).copied() {
        return step;
    }
    count_recognition_work!(CmavoTail, Evaluate);
    let step = read_chain_step(cache, at, limit);
    if !cache.is_cancelled() {
        cache.cmavo_chain.borrow_mut().insert(key, step);
        cache.sync_accounted();
    }
    step
}

/// The chain step at `at`, read without the memo. The contract of
/// `FormEndCursor::new` walks with it, so that the check leaves no
/// uncounted entries in the memo for the ordinary path to read.
#[requires(at <= limit && limit <= cache.char_count())]
#[ensures(ret.as_ref().is_none_or(|step| step.at == at && step.end() <= limit))]
fn read_chain_step(
    cache: &MorphologyRecognitionCache,
    at: usize,
    limit: usize,
) -> Option<ChainStep> {
    let nuclei = cache.nuclei();
    let chars = cache.chars();
    let diphthong = nuclei.diphthong_end(at, limit);
    let single_end = nuclei.single_end(at, limit);
    let (end, nucleus) = match (diphthong, single_end) {
        (Some((glide, end)), _) => {
            let first = normalize_vowel(chars[at]);
            let first = if cache.ranges().has_stress(at, end) {
                acute_vowel(first)
            } else {
                first
            };
            (end, NucleusPart::Diphthong { first, glide })
        }
        (None, Some(end)) => {
            let value = chars[at];
            let value = if is_y(value) {
                value
            } else {
                normalize_vowel(value)
            };
            (end, NucleusPart::Single(value))
        }
        (None, None) => return None,
    };
    let step = bityzba::new!(ChainStep {
        at: at,
        single_end: single_end,
        diphthong_end: diphthong.map(|(_, end)| end),
        nucleus_len: nucleus.canonical_len(),
        closes: !cache.ranges().has_stress(at, end)
            || !consonant_cluster_follows(chars, end, limit),
        next: (end < limit && chars[end] == '\'').then_some(end + 1),
    });
    Some(step)
}

/// A position in one nucleus chain of a cmavo, and the canonical length of
/// the chain before it. Each letter of the chain adds at most one to the
/// canonical length, so the length is never more than the position.
#[invariant(*len_before <= *at)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ChainCursor {
    at: usize,
    len_before: usize,
}

/// A cmavo form end and the canonical length of the form.
#[invariant(*end > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FormEnd {
    pub(crate) end: usize,
    pub(crate) canonical_len: usize,
}

/// The ends after `start` where `form` finds a cmavo, in ascending order.
///
/// A form is a run of `y` letters, one digit, or an optional onset and a
/// chain of nuclei joined by apostrophes. Each chain position has one trial
/// end (F4b), so a chain is a list of positions, and one step reads one
/// memoized `ChainStep`. The onset decides which chain an end reads: the
/// chain from `start + 1` after a glide or consonant onset, the chain from
/// `start` without one. The cursor walks both chains and the run and digit
/// ends in ascending order, and at each end it applies the rule of
/// `recognize_form` for that end.
#[invariant(start < limit)]
#[invariant(onset.is_none_or(|cursor| cursor.at > *start))]
#[invariant(plain.is_none_or(|cursor| cursor.at >= *start))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) struct FormEndCursor {
    start: usize,
    limit: usize,
    /// The end of the run of `y` letters or of the digit, before it is read.
    special: Option<usize>,
    /// The chain after an onset letter.
    onset: Option<ChainCursor>,
    /// The chain without an onset.
    plain: Option<ChainCursor>,
}

impl FormEndCursor {
    #[requires(start < limit && limit <= cache.char_count())]
    #[bityzba::expensive_requires(cache.nuclei().is_comma_free(start, limit))]
    #[ensures(ret.start == start && ret.limit == limit)]
    #[bityzba::expensive_ensures(super::reference_checks::compare(|| {
        let mut cursor = ret;
        let mut ends = Vec::new();
        while let Some((found, next)) =
            cursor.next_with(cache, |at| read_chain_step(cache, at, limit))
        {
            ends.push(found);
            cursor = next;
        }
        ends.into_iter().eq((start + 1..=limit).filter_map(|end| {
            super::fresh_cmavo_form(cache, start, end, limit).map(|text| bityzba::new!(FormEnd {
                end: end,
                canonical_len: crate::canonical_text_chars(&text).count(),
            }))
        }))
    }), "the cursor yields every form end and only those")]
    pub(crate) fn new(cache: &MorphologyRecognitionCache, start: usize, limit: usize) -> Self {
        let chars = cache.chars();
        let first = chars[start];
        let special = if is_y(first) {
            Some(cache.ranges().y_run_end(start).min(limit))
        } else if digit_to_cmavo(first).is_some() {
            Some(start + 1)
        } else {
            None
        };
        // `recognize_form` reads a chain only when the form does not start
        // with an apostrophe or a consonant cluster.
        let chains = first != '\'' && !consonant_cluster_follows(chars, start, limit);
        let onset_letter =
            is_consonant(first) || matches!(first, 'i' | 'í' | 'ĭ' | 'u' | 'ú' | 'ŭ');
        bityzba::new!(FormEndCursor {
            start: start,
            limit: limit,
            special: special,
            onset: (chains && onset_letter && start + 1 < limit).then(|| {
                bityzba::new!(ChainCursor {
                    at: start + 1,
                    len_before: 0,
                })
            }),
            plain: (chains && !is_consonant(first)).then(|| {
                bityzba::new!(ChainCursor {
                    at: start,
                    len_before: 0,
                })
            }),
        })
    }

    /// The next form end and the cursor after it.
    ///
    /// Each loop pass reads one end and moves at least one part of the
    /// cursor past it, so a pass that finds no form still makes progress.
    #[requires(self.limit <= cache.char_count())]
    #[ensures(ret.as_ref().is_none_or(|(found, next)| found.end > self.start && found.end <= self.limit && next.start == self.start))]
    pub(crate) fn next(self, cache: &MorphologyRecognitionCache) -> Option<(FormEnd, Self)> {
        self.next_with(cache, |at| chain_step(cache, at, self.limit))
    }

    /// The next form end, with chain steps from `step`. The ordinary path
    /// reads the memo through `chain_step`. The contract of `new` reads
    /// fresh steps.
    #[requires(self.limit <= cache.char_count())]
    #[ensures(ret.as_ref().is_none_or(|(found, next)| found.end > self.start && found.end <= self.limit && next.start == self.start))]
    fn next_with(
        self,
        cache: &MorphologyRecognitionCache,
        step: impl Fn(usize) -> Option<ChainStep>,
    ) -> Option<(FormEnd, Self)> {
        let mut special = self.special;
        let mut onset = self.onset;
        let mut plain = self.plain;
        loop {
            if cache.is_cancelled() {
                return None;
            }
            let onset_step = onset.and_then(|chain| Some((chain, step(chain.at)?)));
            let plain_step = plain.and_then(|chain| Some((chain, step(chain.at)?)));
            let end = [
                special,
                onset_step.map(|(_, step)| step.end()),
                plain_step.map(|(_, step)| step.end()),
            ]
            .into_iter()
            .flatten()
            .min()?;
            // One candidate end for each pass. `Follow` stays the count of
            // the tail memo edges, so a step of the cursor is a visit.
            count_recognition_work!(CmavoTail, VisitCandidate);
            let found = self.read_end(cache, end, special, onset_step, plain_step);
            if special == Some(end) {
                special = None;
            }
            onset = Self::after(onset_step, end, onset);
            plain = Self::after(plain_step, end, plain);
            if onset_step.is_none() {
                onset = None;
            }
            if plain_step.is_none() {
                plain = None;
            }
            if let Some(found) = found {
                let next = self.with_data(bityzba::data! {
                    special: special,
                    onset: onset,
                    plain: plain,
                });
                return Some((found, next));
            }
        }
    }

    /// The chain position after `end`: the next one if the step there ends
    /// at `end`, else the same one.
    #[requires(true)]
    #[ensures(true)]
    fn after(
        step: Option<(ChainCursor, ChainStep)>,
        end: usize,
        current: Option<ChainCursor>,
    ) -> Option<ChainCursor> {
        match step {
            Some((chain, step)) if step.end() == end => step.next.map(|at| {
                bityzba::new!(ChainCursor {
                    at: at,
                    len_before: chain.len_before + step.nucleus_len + 1,
                })
            }),
            _ => current,
        }
    }

    /// The form at `end`, as `recognize_form` reads it, from the chain steps
    /// that end at `end`.
    /// Each letter of a form without a digit is one canonical letter, so
    /// the canonical length of such a form is its letter count, and it grows
    /// with the end. A digit form has one letter and ends first. The
    /// indicator search relies on this order.
    #[requires(end > self.start && end <= self.limit)]
    #[ensures(ret.is_none_or(|found| found.end == end))]
    #[ensures(ret.is_none_or(|found| found.canonical_len == end - self.start
        || (end == self.start + 1 && cache.chars()[self.start].is_ascii_digit())))]
    fn read_end(
        &self,
        cache: &MorphologyRecognitionCache,
        end: usize,
        special: Option<usize>,
        onset: Option<(ChainCursor, ChainStep)>,
        plain: Option<(ChainCursor, ChainStep)>,
    ) -> Option<FormEnd> {
        let start = self.start;
        let chars = cache.chars();
        if cache.ranges().y_count(start, end) == end - start {
            // Only the end of the `y` run, or the limit, is not followed by
            // another `y` letter.
            return (special == Some(end)).then(|| {
                bityzba::new!(FormEnd {
                    end: end,
                    canonical_len: end - start,
                })
            });
        }
        if end - start == 1 && chars[start].is_ascii_digit() {
            return digit_to_cmavo(chars[start]).map(|text| {
                bityzba::new!(FormEnd {
                    end: end,
                    canonical_len: crate::canonical_text_chars(text).count(),
                })
            });
        }
        let at_end = |chain: Option<(ChainCursor, ChainStep)>| {
            chain.filter(|(_, step)| step.end() == end && step.closes)
        };
        let (onset_len, (cursor, step)) =
            if let Some((glide, _)) = cmavo_span_glide_end(cache.nuclei(), start, end) {
                (canonical_char_len(glide), at_end(onset)?)
            } else if is_consonant(chars[start]) {
                cmavo_consonant_nucleus(cache.nuclei(), start, end)?;
                (canonical_char_len(chars[start]), at_end(onset)?)
            } else {
                (0, at_end(plain)?)
            };
        Some(bityzba::new!(FormEnd {
            end: end,
            canonical_len: onset_len + cursor.len_before + step.nucleus_len,
        }))
    }
}
