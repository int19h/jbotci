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
                        .storage()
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
#[bityzba::expensive_ensures(super::reference_checks::once(cache, &cache.storage().checked_cmavo, bityzba::new!(BoundedRecognition {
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
    let stored = cache.storage().cmavo_form.borrow().get(&bounds).copied();
    let found = if let Some(stored) = stored {
        stored
    } else {
        let found = recognize_form(cache, bounds);
        if !cache.is_cancelled() {
            cache
                .storage()
                .cmavo_form
                .borrow_mut()
                .insert(bounds, found);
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
    #[cfg(any(test, feature = "morphology_work_test_hook"))]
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
        let tail = cache.storage().cmavo_tail.evaluate(
            root,
            || cache.is_cancelled(),
            |key| {
                count_recognition_work!(CmavoTail, Evaluate);
                #[cfg(any(test, feature = "morphology_work_test_hook"))]
                cache.note_context(key.span.start.0, key.span.end.0, key.lookahead_end.0);
                try_diphthong(cache, key)
            },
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
