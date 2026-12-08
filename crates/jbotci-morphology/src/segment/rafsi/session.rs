//! Memoized recognition for the real suffix of one immutable spelling.

use super::name::{NameJointConvention, join_name_with_convention};
use super::*;
use std::cell::RefCell;

#[cfg(test)]
thread_local! {
    pub(super) static RAFSI_RECOGNITION_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

#[invariant(*start < *body_end && *body_end <= *hyphen_end)]
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
struct PieceKey {
    start: usize,
    body_end: usize,
    hyphen_end: usize,
    usage: RafsiUse,
    kind: RafsiFormKind,
}

impl PieceKey {
    #[requires(true)]
    #[ensures(ret.start == context.start && ret.hyphen_end == context.hyphen_end)]
    fn new(context: &RafsiContext<'_>, kind: RafsiFormKind) -> Self {
        new!(PieceKey {
            start: context.start,
            body_end: context.body_end,
            hyphen_end: context.hyphen_end,
            usage: context.usage,
            kind,
        })
    }
}

type JointKey = (
    PieceKey,
    PieceKey,
    NameHyphenConstraint,
    NameJointConvention,
);

/// Recognition shared by the readers and builder for one compound request.
#[invariant(true)]
#[derive(Debug)]
pub struct RafsiSpellingSession<'token> {
    pub(super) cancellation: &'token CancellationToken,
    inputs: RefCell<HashMap<Vec<char>, MorphologyRecognitionCache>>,
}

impl<'token> RafsiSpellingSession<'token> {
    #[requires(true)]
    #[ensures(ret.inputs.borrow().is_empty())]
    pub fn new(cancellation: &'token CancellationToken) -> Self {
        Self {
            cancellation,
            inputs: RefCell::new(HashMap::new()),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub fn single_bare_word(
        &self,
        text: &str,
    ) -> Result<Option<crate::Word>, crate::MorphologyError> {
        let mut inputs = self.inputs.borrow_mut();
        let phonemes = text_chars(text);
        let cache = inputs
            .entry(phonemes)
            .or_insert_with_key(|phonemes| {
                MorphologyRecognitionCache::with_cancellation(phonemes, self.cancellation.clone())
            })
            .clone();
        drop(inputs);
        crate::lujvo::single_bare_word_with_cache(text, self.cancellation, Some(cache))
    }

    /// Adopt a recognition cache a query parse filled, keyed by its spelling.
    ///
    /// A later plan over the same spelling reuses the warm tables instead of
    /// parsing the text again. The cache is shared, not copied: plans fill
    /// the same tables the parse started. Adoption rebinds the cache to this
    /// session's cancellation token.
    #[requires(true)]
    #[ensures(self.inputs.borrow().contains_key(&cache.chars().to_vec()))]
    pub fn adopt_cache(&self, cache: &MorphologyRecognitionCache) {
        let cache = cache.with_cancellation_of(self.cancellation.clone());
        self.inputs
            .borrow_mut()
            .entry(cache.chars().to_vec())
            .or_insert(cache);
    }

    #[requires(true)]
    #[ensures(ret.phonemes.len() == phonemes.len())]
    pub fn for_plan<'a>(&self, phonemes: &'a [char]) -> RafsiRecognitionSession<'a, 'token> {
        // The builder can propose many distinct spellings. Keep the owners
        // of the supplied words and borrow them again when a plan matches.
        let cache = self
            .inputs
            .borrow()
            .get(phonemes)
            .cloned()
            .unwrap_or_else(|| {
                MorphologyRecognitionCache::with_cancellation(phonemes, self.cancellation.clone())
            });
        RafsiRecognitionSession::with_cache(phonemes, self.cancellation, cache)
    }
}

#[invariant(cache.char_count() == phonemes.len())]
#[bityzba::expensive_invariant(cache.chars() == *phonemes)]
#[derive(Debug)]
pub struct RafsiRecognitionSession<'a, 'token> {
    phonemes: &'a [char],
    pub(super) cancellation: &'token CancellationToken,
    cache: MorphologyRecognitionCache,
    pieces: RefCell<HashMap<PieceKey, Result<RecognizedRafsi<'a>, RafsiFailure>>>,
    joints: RefCell<HashMap<JointKey, JointDecision<'a>>>,
}

impl<'a, 'token> RafsiRecognitionSession<'a, 'token> {
    #[requires(true)]
    #[ensures(std::ptr::eq(ret.phonemes, phonemes))]
    pub fn new(phonemes: &'a [char], cancellation: &'token CancellationToken) -> Self {
        let cache = MorphologyRecognitionCache::with_cancellation(phonemes, cancellation.clone());
        Self::with_cache(phonemes, cancellation, cache)
    }

    #[requires(cache.char_count() == phonemes.len())]
    #[bityzba::expensive_requires(cache.chars() == phonemes)]
    #[ensures(std::ptr::eq(ret.phonemes, phonemes))]
    fn with_cache(
        phonemes: &'a [char],
        cancellation: &'token CancellationToken,
        cache: MorphologyRecognitionCache,
    ) -> Self {
        new!(RafsiRecognitionSession {
            phonemes,
            cancellation,
            cache,
            pieces: RefCell::new(HashMap::new()),
            joints: RefCell::new(HashMap::new()),
        })
    }

    #[requires(true)]
    #[ensures(ret.char_count() == self.phonemes.len())]
    pub(super) fn shared_cache(&self) -> MorphologyRecognitionCache {
        self.cache.clone()
    }

    #[requires(true)]
    #[ensures(ret.chars.len() == self.phonemes.len())]
    pub(super) fn nuclei(&self) -> NucleusLookahead<'_> {
        self.cache.nuclei()
    }

    #[requires(true)]
    #[ensures(std::ptr::eq(ret, self.phonemes))]
    pub(super) fn phonemes(&self) -> &'a [char] {
        self.phonemes
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn cache(&self) -> &MorphologyRecognitionCache {
        &self.cache
    }

    #[requires(std::ptr::eq(self.phonemes, context.phonemes))]
    #[ensures(true)]
    pub fn recognize(
        &self,
        context: &RafsiContext<'a>,
        kind: RafsiFormKind,
    ) -> Result<Result<RecognizedRafsi<'a>, RafsiFailure>, crate::MorphologyError> {
        if self.cancellation.is_cancelled() {
            return Err(crate::MorphologyError::Interrupted);
        }
        let key = PieceKey::new(context, kind);
        if let Some(result) = self.pieces.borrow().get(&key) {
            return Ok(result.clone());
        }
        #[cfg(test)]
        RAFSI_RECOGNITION_WORK.with(|work| work.set(work.get() + 1));
        let result = recognize_piece(context, kind, self)?;
        self.pieces.borrow_mut().insert(key, result.clone());
        Ok(result)
    }

    #[requires(std::ptr::eq(self.phonemes, left.phonemes) && std::ptr::eq(self.phonemes, right.phonemes))]
    #[requires(left.hyphen_end == right.start)]
    #[ensures(true)]
    pub(super) fn join_rafsi_in_context(
        &self,
        left: &RafsiContext<'a>,
        left_kind: RafsiFormKind,
        right: &RafsiContext<'a>,
        right_kind: RafsiFormKind,
        constraint: NameHyphenConstraint,
        convention: NameJointConvention,
    ) -> Result<JointDecision<'a>, crate::MorphologyError> {
        if self.cancellation.is_cancelled() {
            return Err(crate::MorphologyError::Interrupted);
        }
        let key = (
            PieceKey::new(left, left_kind),
            PieceKey::new(right, right_kind),
            constraint,
            convention,
        );
        if let Some(result) = self.joints.borrow().get(&key) {
            return Ok(result.clone());
        }
        #[cfg(test)]
        RAFSI_RECOGNITION_WORK.with(|work| work.set(work.get() + 1));
        let result = if left.usage == RafsiUse::NameNonFinal {
            join_name_with_convention(
                self, left, left_kind, right, right_kind, constraint, convention,
            )?
        } else {
            join_brivla_pieces(self, left, left_kind, right, right_kind)?
        };
        self.joints.borrow_mut().insert(key, result.clone());
        Ok(result)
    }
}
