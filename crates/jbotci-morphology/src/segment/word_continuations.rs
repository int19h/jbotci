#[cfg(feature = "expensive_contracts")]
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};

use bityzba::{invariant, new, requires};

use super::recognition_cache::RecognitionPos;
use super::recognition_eval::Step;
use super::{
    MorphologyRecognitionCache, brivla_word_slice_with_cache, cmavo_tail, count_recognition_work,
    is_cmevla_slice, is_separator, prefix_brivla_word_before_end,
    starts_with_cvcy_lujvo_chars_with_cache,
};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum WordMode {
    Whole,
    Prefix,
}

#[invariant(at <= context_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct PrefixWordQuery {
    at: RecognitionPos,
    context_end: RecognitionPos,
    mode: WordMode,
}

#[invariant(origin < next_end && next_end <= context_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct CandidateEndQuery {
    origin: RecognitionPos,
    next_end: RecognitionPos,
    context_end: RecognitionPos,
    mode: WordMode,
}

#[invariant(::Word(_) => true)]
#[invariant(::Cmavo(_) => true)]
#[invariant(::PostWord(_) => true)]
#[invariant(::Candidate(_) => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum Query {
    Word(PrefixWordQuery),
    Cmavo(PrefixWordQuery),
    PostWord(PrefixWordQuery),
    Candidate(CandidateEndQuery),
}

#[invariant(::Brivla(_) => true)]
#[invariant(::NextCandidate(_) => true)]
#[derive(Debug, Clone, Copy)]
enum Continuation {
    Return,
    Brivla(PrefixWordQuery),
    NextCandidate(CandidateEndQuery),
}

type WordStep = Step<Query, bool, Continuation>;

impl Query {
    #[requires(at <= end)]
    #[ensures(true)]
    pub(super) fn word(at: usize, end: usize, mode: WordMode) -> Self {
        Self::Word(new!(PrefixWordQuery {
            at: RecognitionPos(at),
            context_end: RecognitionPos(end),
            mode: mode,
        }))
    }

    #[requires(at <= end)]
    #[ensures(true)]
    pub(super) fn cmavo(at: usize, end: usize, mode: WordMode) -> Self {
        Self::Cmavo(new!(PrefixWordQuery {
            at: RecognitionPos(at),
            context_end: RecognitionPos(end),
            mode: mode,
        }))
    }

    #[requires(at <= end)]
    #[ensures(true)]
    pub(super) fn post_word(at: usize, end: usize, mode: WordMode) -> Self {
        Self::PostWord(new!(PrefixWordQuery {
            at: RecognitionPos(at),
            context_end: RecognitionPos(end),
            mode: mode,
        }))
    }

    #[requires(true)]
    #[ensures(true)]
    fn context_end(self) -> usize {
        match self {
            Self::Word(query) | Self::Cmavo(query) | Self::PostWord(query) => query.context_end.0,
            Self::Candidate(query) => query.context_end.0,
        }
    }
}

#[requires(root.context_end() <= cache.char_count())]
#[ensures(true)]
#[bityzba::expensive_ensures(cache.word_continuations.check_once(cache, root, ||
    ret == reference(cache, root)
))]
pub(super) fn recognize(cache: &MorphologyRecognitionCache, root: Query) -> bool {
    #[cfg(feature = "expensive_contracts")]
    if cache.reference_words.active.get() {
        return reference(cache, root);
    }

    let result = cache.word_continuations.evaluate(
        root,
        || cache.is_cancelled(),
        |query| step(cache, query),
        |_, continuation, child| match continuation {
            Continuation::Return => Step::Complete(child),
            Continuation::Brivla(query) if !child => {
                let recognize = || match query.mode {
                    WordMode::Whole => {
                        brivla_word_slice_with_cache(query.at.0, query.context_end.0, cache)
                    }
                    WordMode::Prefix => {
                        prefix_brivla_word_before_end(query.at.0, query.context_end.0, cache)
                    }
                };
                // A brivla core can run a new post-word search. Keep the
                // existing native stack growth across these nested searches.
                #[cfg(not(target_arch = "wasm32"))]
                let accepted = stacker::maybe_grow(64 * 1024, 1024 * 1024, recognize);
                #[cfg(target_arch = "wasm32")]
                let accepted = recognize();
                Step::Complete(accepted)
            }
            Continuation::NextCandidate(query) if !child => next_candidate(query),
            Continuation::Brivla(_) | Continuation::NextCandidate(_) => Step::Complete(true),
        },
    );
    cache.sync_accounted();
    result.unwrap_or(false)
}

#[requires(query.context_end() <= cache.char_count())]
#[ensures(true)]
fn step(cache: &MorphologyRecognitionCache, query: Query) -> WordStep {
    match query {
        Query::Word(query) => {
            count_state(cache, query);
            if query.at == query.context_end {
                Step::Complete(false)
            } else if is_cmevla_slice(query.at.0, query.context_end.0, cache) {
                Step::Complete(true)
            } else {
                Step::Read {
                    child: Query::Cmavo(query),
                    continuation: Continuation::Brivla(query),
                }
            }
        }
        Query::Cmavo(query) => {
            count_state(cache, query);
            if query.at == query.context_end
                || is_cmevla_slice(query.at.0, query.context_end.0, cache)
                || starts_with_cvcy_lujvo_chars_with_cache(query.at.0, query.context_end.0, cache)
            {
                Step::Complete(false)
            } else {
                Step::Read {
                    child: Query::Candidate(new!(CandidateEndQuery {
                        origin: query.at,
                        next_end: RecognitionPos(query.at.0 + 1),
                        context_end: query.context_end,
                        mode: query.mode,
                    })),
                    continuation: Continuation::Return,
                }
            }
        }
        Query::PostWord(query) => {
            count_state(cache, query);
            match cache.nuclei().next(query.at.0) {
                None => Step::Complete(true),
                Some(next) if next >= query.context_end.0 => Step::Complete(true),
                Some(next)
                    if query.mode == WordMode::Prefix && is_separator(cache.chars()[next]) =>
                {
                    Step::Complete(true)
                }
                Some(next) if cache.nuclei().starts(next) => Step::Complete(false),
                Some(next) => Step::Read {
                    child: Query::word(next, query.context_end.0, query.mode),
                    continuation: Continuation::Return,
                },
            }
        }
        Query::Candidate(query) => {
            #[cfg(any(test, feature = "morphology_work_test_hook"))]
            cache.note_context(query.origin.0, query.next_end.0, query.context_end.0);
            match query.mode {
                WordMode::Whole => count_recognition_work!(WholeWord, VisitCandidate),
                WordMode::Prefix => count_recognition_work!(PrefixWord, VisitCandidate),
            }
            if cmavo_tail::form(cache, query.origin.0, query.next_end.0, query.context_end.0)
                .is_some()
            {
                Step::Read {
                    child: Query::post_word(query.next_end.0, query.context_end.0, query.mode),
                    continuation: Continuation::NextCandidate(query),
                }
            } else {
                next_candidate(query)
            }
        }
    }
}

#[requires(query.context_end.0 <= cache.char_count())]
#[ensures(true)]
fn count_state(cache: &MorphologyRecognitionCache, query: PrefixWordQuery) {
    #[cfg(any(test, feature = "morphology_work_test_hook"))]
    cache.note_context(query.at.0, query.context_end.0, query.context_end.0);
    match query.mode {
        WordMode::Whole => count_recognition_work!(WholeWord, Evaluate),
        WordMode::Prefix => count_recognition_work!(PrefixWord, Evaluate),
    }
}

#[requires(true)]
#[ensures(true)]
fn next_candidate(query: CandidateEndQuery) -> WordStep {
    if query.next_end == query.context_end {
        Step::Complete(false)
    } else {
        Step::Read {
            child: Query::Candidate(query.with_data(bityzba::data! {
                next_end: RecognitionPos(query.next_end.0 + 1),
            })),
            continuation: Continuation::Return,
        }
    }
}

/// This evaluator keeps its own answers. Brivla rules can ask about another
/// word boundary, so those calls also use this evaluator during the comparison.
#[invariant(true)]
#[derive(Debug, Default)]
pub(super) struct ReferenceWords {
    #[cfg(feature = "expensive_contracts")]
    active: Cell<bool>,
    #[cfg(feature = "expensive_contracts")]
    answers: RefCell<HashMap<Query, bool>>,
}

#[cfg(feature = "expensive_contracts")]
#[invariant(true)]
struct ReferenceWordScope<'a>(&'a Cell<bool>);

#[cfg(feature = "expensive_contracts")]
impl Drop for ReferenceWordScope<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        self.0.set(false);
    }
}

#[requires(query.context_end() <= cache.char_count())]
#[ensures(true)]
fn reference(cache: &MorphologyRecognitionCache, query: Query) -> bool {
    #[cfg(feature = "expensive_contracts")]
    {
        let words = &cache.reference_words;
        let _scope = (!words.active.replace(true)).then(|| ReferenceWordScope(&words.active));
        if let Some(found) = words.answers.borrow().get(&query).copied() {
            return found;
        }
        let evaluate = || reference_query(cache, query);
        #[cfg(not(target_arch = "wasm32"))]
        let result = stacker::maybe_grow(64 * 1024, 1024 * 1024, evaluate);
        #[cfg(target_arch = "wasm32")]
        let result = evaluate();
        if !cache.is_cancelled() {
            words.answers.borrow_mut().insert(query, result);
        }
        result
    }
    #[cfg(not(feature = "expensive_contracts"))]
    {
        true
    }
}

#[cfg(feature = "expensive_contracts")]
#[requires(query.context_end() <= cache.char_count())]
#[ensures(true)]
fn reference_query(cache: &MorphologyRecognitionCache, query: Query) -> bool {
    if cache.is_cancelled() {
        return false;
    }
    match query {
        Query::Word(query) => {
            let start = query.at.0;
            let end = query.context_end.0;
            start < end
                && (is_cmevla_slice(start, end, cache)
                    || reference(cache, Query::Cmavo(query))
                    || match query.mode {
                        WordMode::Whole => brivla_word_slice_with_cache(start, end, cache),
                        WordMode::Prefix => prefix_brivla_word_before_end(start, end, cache),
                    })
        }
        Query::Cmavo(query) => {
            let start = query.at.0;
            let end = query.context_end.0;
            start < end
                && !is_cmevla_slice(start, end, cache)
                && !starts_with_cvcy_lujvo_chars_with_cache(start, end, cache)
                && reference_candidates(cache, start, start + 1, end, query.mode)
        }
        Query::Candidate(query) => reference_candidates(
            cache,
            query.origin.0,
            query.next_end.0,
            query.context_end.0,
            query.mode,
        ),
        Query::PostWord(query) => match cache.nuclei().next(query.at.0) {
            None => true,
            Some(next) if next >= query.context_end.0 => true,
            Some(next) if query.mode == WordMode::Prefix && is_separator(cache.chars()[next]) => {
                true
            }
            Some(next) => {
                !cache.nuclei().starts(next)
                    && reference(cache, Query::word(next, query.context_end.0, query.mode))
            }
        },
    }
}

#[cfg(feature = "expensive_contracts")]
#[requires(start < first_end && first_end <= end && end <= cache.char_count())]
#[ensures(true)]
fn reference_candidates(
    cache: &MorphologyRecognitionCache,
    start: usize,
    first_end: usize,
    end: usize,
    mode: WordMode,
) -> bool {
    // Cmavo forms have a separate reference check. These grammar facts
    // can be reused by each candidate without reading a word-start answer.
    for candidate in first_end..=end {
        if cache.is_cancelled() {
            return false;
        }
        if cmavo_tail::form(cache, start, candidate, end).is_some()
            && reference(cache, Query::post_word(candidate, end, mode))
        {
            return true;
        }
    }
    false
}
