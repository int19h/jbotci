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
}

/// Where a rafsi helper gets its token and its recognition session.
///
/// A helper takes one source, not a token and a session side by side.
/// With a session, the token comes from that session. Without a
/// session, the token comes from the caller. The helper therefore
/// cannot take a token that it then ignores.
#[invariant(::Token(_) => true)]
#[invariant(::Session(_) => true)]
#[derive(Debug, Clone, Copy)]
pub(super) enum RafsiTokenSource<'a> {
    Token(&'a CancellationToken),
    Session(&'a RafsiSpellingSession<'a>),
}

impl<'a> RafsiTokenSource<'a> {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn cancellation(&self) -> &'a CancellationToken {
        match self {
            Self::Token(token) => token,
            Self::Session(session) => session.cancellation,
        }
    }

    #[requires(true)]
    #[ensures(ret.phonemes().len() == phonemes.len())]
    pub(super) fn recognition_session<'p>(
        &self,
        phonemes: &'p [char],
    ) -> RafsiRecognitionSession<'p, 'a> {
        match self {
            Self::Token(token) => RafsiRecognitionSession::new(phonemes, token),
            Self::Session(session) => session.for_plan(phonemes),
        }
    }
}

impl<'token> RafsiSpellingSession<'token> {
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
        // The cache may come from a spelling session of an earlier step.
        // Rebind it so its lookups poll this session's token.
        let cache = cache.with_cancellation_of(cancellation.clone());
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
