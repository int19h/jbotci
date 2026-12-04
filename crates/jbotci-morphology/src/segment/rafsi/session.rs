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

#[invariant(cache.borrow().char_count == phonemes.len())]
#[derive(Debug)]
pub struct RafsiRecognitionSession<'a, 'token> {
    phonemes: &'a [char],
    cancellation: &'token CancellationToken,
    cache: RefCell<MorphologyRecognitionCache>,
    pieces: RefCell<HashMap<PieceKey, Result<RecognizedRafsi<'a>, RafsiFailure>>>,
    joints: RefCell<HashMap<JointKey, JointDecision<'a>>>,
}

impl<'a, 'token> RafsiRecognitionSession<'a, 'token> {
    #[requires(true)]
    #[ensures(std::ptr::eq(ret.phonemes, phonemes))]
    pub fn new(phonemes: &'a [char], cancellation: &'token CancellationToken) -> Self {
        new!(RafsiRecognitionSession {
            phonemes,
            cancellation,
            cache: RefCell::new(MorphologyRecognitionCache::with_cancellation(
                phonemes.len(),
                cancellation.clone()
            )),
            pieces: RefCell::new(HashMap::new()),
            joints: RefCell::new(HashMap::new()),
        })
    }

    #[requires(true)]
    #[ensures(ret.len() == self.phonemes.len())]
    pub(super) fn nucleus_index(&self) -> Rc<NucleusIndex> {
        self.cache.borrow().indexed_nuclei(self.phonemes)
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
        let result = recognize_piece(
            context,
            kind,
            self.cancellation,
            &mut self.cache.borrow_mut(),
        )?;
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
