use crate::MorphologyError;
use crate::segment::NormalizationError;

use super::{
    BoundaryMode, HashMap, NormalizedCandidate, RefCell, SourceChar, SourcePosition, SourceQuery,
    count_recognition_work, invariant, requires,
};

/// Absolute source positions. Each separator table belongs to one boundary mode.
#[invariant(strict.len() == chars.len() + 1 && strict.len() == permissive.len() && strict.len() == trailing_commas.len())]
#[derive(Debug)]
pub(super) struct SourceRecognitionIndex {
    chars: Box<[SourceChar]>,
    strict: Box<[SourcePosition]>,
    permissive: Box<[SourcePosition]>,
    trailing_commas: Box<[SourcePosition]>,
    // Store exact converter outcomes, including rejected input. Compatible
    // suffix candidates use the same backing storage and their own origin.
    normalized: RefCell<HashMap<SourceQuery, Result<NormalizedCandidate, NormalizationError>>>,
    diagnostics: RefCell<HashMap<SourceQuery, MorphologyError>>,
}

impl SourceRecognitionIndex {
    #[requires(chars.len() < usize::MAX)]
    #[ensures(ret.len() == old(chars.len()))]
    pub(super) fn new(chars: Box<[SourceChar]>) -> Self {
        let last = SourcePosition(chars.len());
        let mut strict = vec![last; chars.len() + 1];
        let mut permissive = vec![last; chars.len() + 1];
        let mut trailing_commas = Vec::with_capacity(chars.len() + 1);
        trailing_commas.push(SourcePosition(0));
        for (at, source) in chars.iter().enumerate() {
            count_recognition_work!(SourceCandidate, Read);
            let end = if source.value == ',' {
                trailing_commas[at]
            } else {
                SourcePosition(at + 1)
            };
            trailing_commas.push(end);
        }
        for (at, source) in chars.iter().enumerate().rev() {
            count_recognition_work!(SourceCandidate, Read);
            let separator = crate::segment::is_separator(source.value);
            strict[at] = if separator {
                SourcePosition(at)
            } else {
                strict[at + 1]
            };
            permissive[at] = if separator || crate::is_permissive_ignorable_character(source.value)
            {
                SourcePosition(at)
            } else {
                permissive[at + 1]
            };
        }
        bityzba::new!(SourceRecognitionIndex {
            chars,
            strict: strict.into_boxed_slice(),
            permissive: permissive.into_boxed_slice(),
            trailing_commas: trailing_commas.into_boxed_slice(),
            normalized: RefCell::new(HashMap::new()),
            diagnostics: RefCell::new(HashMap::new()),
        })
    }

    #[requires(true)]
    #[ensures(ret == self.chars().len())]
    fn len(&self) -> usize {
        self.chars.len()
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn chars(&self) -> &[SourceChar] {
        &self.chars
    }

    #[requires(start.0 <= self.len())]
    #[ensures(start <= ret && ret.0 <= self.len())]
    pub(super) fn candidate_end(
        &self,
        start: SourcePosition,
        mode: BoundaryMode,
    ) -> SourcePosition {
        if mode.is_permissive() {
            self.permissive[start.0]
        } else {
            self.strict[start.0]
        }
    }

    #[requires(start <= end && end.0 <= self.len())]
    #[ensures(start <= ret && ret <= end)]
    pub(super) fn trim_commas(&self, start: SourcePosition, end: SourcePosition) -> SourcePosition {
        self.trailing_commas[end.0].max(start)
    }

    #[requires(query.end.0 <= self.len())]
    #[ensures(ret.as_ref().is_ok_and(|candidate| candidate.source_char_count == query.end.0 - query.start.0) || ret.is_err())]
    pub(super) fn candidate(
        &self,
        query: SourceQuery,
        prepare: impl FnOnce() -> Result<NormalizedCandidate, NormalizationError>,
    ) -> Result<NormalizedCandidate, NormalizationError> {
        let cached = self.normalized.borrow().get(&query).cloned();
        if let Some(candidate) = cached {
            return candidate;
        }
        count_recognition_work!(SourceCandidate, Evaluate);
        let candidate = prepare();
        self.normalized
            .borrow_mut()
            .insert(query, candidate.clone());
        candidate
    }

    /// Speculative word reads and the selected reader report the same error.
    #[requires(query.end.0 <= self.len())]
    #[ensures(true)]
    pub(super) fn diagnostic(
        &self,
        query: SourceQuery,
        diagnose: impl FnOnce() -> MorphologyError,
    ) -> MorphologyError {
        if let Some(error) = self.diagnostics.borrow().get(&query).cloned() {
            return error;
        }
        let error = diagnose();
        self.diagnostics.borrow_mut().insert(query, error.clone());
        error
    }
}
