use crate::MorphologyError;
use crate::segment::NormalizationError;

use super::{
    BoundaryMode, HashMap, NormalizedCandidate, RefCell, SourceChar, SourcePosition, SourceQuery,
    count_recognition_work, invariant, requires,
};

/// Absolute source positions. Each separator table belongs to one boundary mode.
#[invariant(strict.len() == chars.len() + 1 && strict.len() == permissive.len() && strict.len() == trailing_commas.len() && strict.len() == digit_run_end.len())]
#[bityzba::expensive_invariant(
    digit_run_end.iter().enumerate().all(|(at, end)| {
        *end == if chars.get(at).is_some_and(|source| is_digit_run_char(source.value)) {
            digit_run_end[at + 1]
        } else {
            SourcePosition(at)
        }
    }),
    "the end of the digit run at each position"
)]
#[derive(Debug)]
pub(super) struct SourceRecognitionIndex {
    chars: Box<[SourceChar]>,
    strict: Box<[SourcePosition]>,
    permissive: Box<[SourcePosition]>,
    trailing_commas: Box<[SourcePosition]>,
    // The end of the run of digits, periods and commas at each position.
    digit_run_end: Box<[SourcePosition]>,
    // Store exact converter outcomes, including rejected input. A suffix
    // that starts inside a whole conversion is a view of it.
    normalized: RefCell<HashMap<SourceQuery, Result<NormalizedCandidate, NormalizationError>>>,
    // The successful conversion with the earliest start for each end and mode.
    whole: RefCell<HashMap<ConversionEnd, NormalizedCandidate>>,
    diagnostics: RefCell<HashMap<SourceQuery, MorphologyError>>,
}

impl SourceRecognitionIndex {
    #[requires(chars.len() < usize::MAX)]
    #[ensures(ret.len() == old(chars.len()))]
    pub(super) fn new(chars: Box<[SourceChar]>) -> Self {
        let last = SourcePosition(chars.len());
        let mut strict = vec![last; chars.len() + 1];
        let mut permissive = vec![last; chars.len() + 1];
        let mut digit_run_end = vec![last; chars.len() + 1];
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
            digit_run_end[at] = if is_digit_run_char(source.value) {
                digit_run_end[at + 1]
            } else {
                SourcePosition(at)
            };
        }
        bityzba::new!(SourceRecognitionIndex {
            chars,
            strict: strict.into_boxed_slice(),
            permissive: permissive.into_boxed_slice(),
            trailing_commas: trailing_commas.into_boxed_slice(),
            digit_run_end: digit_run_end.into_boxed_slice(),
            normalized: RefCell::new(HashMap::new()),
            whole: RefCell::new(HashMap::new()),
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

    /// Whether every character of `start..end` is a digit, a period or a
    /// comma, and the range is not empty.
    #[requires(start <= end && end.0 <= self.len())]
    #[ensures(ret -> start < end)]
    #[bityzba::expensive_ensures(ret == (start < end
        && self.chars[start.0..end.0].iter().all(|source| is_digit_run_char(source.value))))]
    pub(super) fn is_digit_run(&self, start: SourcePosition, end: SourcePosition) -> bool {
        start < end && self.digit_run_end[start.0] >= end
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

    /// The kept whole conversion with the end and mode of `query`, when it
    /// starts at or before the start of `query`.
    #[requires(query.end.0 <= self.len())]
    #[ensures(ret.as_ref().is_none_or(|whole| whole.is_whole() && whole.source_char_count >= query.end.0 - query.start.0))]
    pub(super) fn whole_conversion(&self, query: SourceQuery) -> Option<NormalizedCandidate> {
        self.whole
            .borrow()
            .get(&ConversionEnd::of(query))
            .filter(|whole| whole.source_char_count >= query.end.0 - query.start.0)
            .cloned()
    }

    /// Keep `whole` as the conversion for its end and mode, unless the kept
    /// one starts earlier.
    #[requires(whole.is_whole() && whole.source_char_count == query.end.0 - query.start.0)]
    #[ensures(self.whole_conversion(query).is_some())]
    pub(super) fn record_whole_conversion(&self, query: SourceQuery, whole: &NormalizedCandidate) {
        let mut kept = self.whole.borrow_mut();
        let entry = kept
            .entry(ConversionEnd::of(query))
            .or_insert_with(|| whole.clone());
        if entry.source_char_count < whole.source_char_count {
            *entry = whole.clone();
        }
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

/// The end and the boundary mode of a source slice. All suffixes of one whole
/// conversion share them. A source query is never empty, so the end is after
/// the first character.
#[invariant(end.0 > 0)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ConversionEnd {
    end: SourcePosition,
    mode: BoundaryMode,
}

impl ConversionEnd {
    #[requires(true)]
    #[ensures(ret.end == query.end && ret.mode == query.mode)]
    fn of(query: SourceQuery) -> Self {
        bityzba::new!(ConversionEnd {
            end: query.end,
            mode: query.mode,
        })
    }
}

/// A character of a digit sequence: an ASCII digit, a period or a comma.
#[requires(true)]
#[ensures(true)]
fn is_digit_run_char(value: char) -> bool {
    value.is_ascii_digit() || value == '.' || value == ','
}
