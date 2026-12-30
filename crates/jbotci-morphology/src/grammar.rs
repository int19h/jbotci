use std::cell::{Cell, RefCell};
use std::collections::HashMap;
use std::num::NonZeroUsize;
#[cfg(test)]
use std::ops::Range;
use std::rc::Rc;
use std::sync::Arc;

use bityzba::{data, invariant, new, requires};
use jbotci_diagnostics::{TraceEventKind, TraceLevel, TracePhase, TraceRecorder};
use jbotci_source::{SourceId, SourceSpan};
use smallvec::{SmallVec, smallvec};

use crate::cmavo::QuoteOpenerKind;
use crate::segment::{
    ExplicitStress, IndexedNuclei, MorphologyRecognitionCache, NormalizedSourceChar,
    RecognitionPos, base_vowel, count_recognition_work, matches_diphthong_semivowel,
    next_non_comma_index,
};
#[cfg(test)]
use crate::segment::{parse_explicit_stress_nucleus_end, syllable_has_explicit_stress};
use crate::trace::MorphologyTraceLabel;
use crate::{
    Cmavo, DisplaySegmentAttempt, DisplaySegmentation, DisplaySource, ExpectedWordDetailKind,
    LexicalAttempt, LexicalAttemptQuote, LexicalSegmentationAttempt, ModifierSegmentation,
    MorphologyContext, MorphologyContextKind, MorphologyError, MorphologyErrorDetail,
    MorphologyErrorDetailData, MorphologyErrorKind, MorphologyOptions, MorphologySegmentAttempt,
    MorphologyWarning, MorphologyWarningKind, Phonemes, RecoveredMorphologySegmentAttempt,
    RecoveredMorphologySegmentation, ReplacementQuoteRun, ReplacementQuoteWord, Selmaho, ValsiUnit,
    ValsiUnitData, Verbatim, Word, WordKind, WordLike, WordLikeData, ZoiDelimiterDetailKind,
    canonical_text_eq, canonicalize_text, morphology_error_recovery_start,
};

mod source_recognition_index;
use source_recognition_index::SourceRecognitionIndex;

#[cfg(any(test, feature = "cmevla_boundary_counter"))]
thread_local! {
    static CMEVLA_BOUNDARIES: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("cmevla boundary") };
}

/// Run one test with a limit on the number of cmevla boundaries it visits.
/// Return the result and the number of visits.
#[cfg(any(test, feature = "cmevla_boundary_counter"))]
#[requires(true)]
#[ensures(ret.1 <= limit)]
pub fn with_cmevla_boundary_budget<R>(limit: usize, run: impl FnOnce() -> R) -> (R, usize) {
    jbotci_budget::WorkCounter::with_usize_budget(&CMEVLA_BOUNDARIES, limit, run)
}

/// A token that reports cancellation at the first poll after the first
/// cmevla boundary visit of `run`.
///
/// A probe runs `run` with a counting token and a budget of no visits, so it
/// panics at the first visit, before any later pass of the same run. The
/// scan polls the token just before it counts a visit, so `seen` counts the
/// constructor load of the counting token and every poll up to that visit.
/// The trip token spends one load in its own constructor, so a trip after
/// `seen` checks reports cancellation at the next poll after the visit.
/// A caller then runs `run` with this token and a budget of one visit, and
/// expects one visit and an interrupt.
///
/// The cmevla scan of #1253 visits only the end of a run, so these tests
/// check that a caller token reaches the scan and that a trip there is an
/// interrupt. They do not pin one poll inside the scan, and a later poll in
/// the same pass can report the trip. A postcondition that reads the token
/// would spend one more load and move the trip, so the postcondition is
/// `true`.
#[cfg(any(test, feature = "cmevla_boundary_counter"))]
#[requires(true)]
#[ensures(true)]
pub fn trip_after_the_first_cmevla_boundary_visit(
    run: impl FnOnce(&jbotci_interrupt::CancellationToken),
) -> jbotci_interrupt::CancellationToken {
    let (counting, seen) = jbotci_interrupt::CancellationToken::counting();
    let caught = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        with_cmevla_boundary_budget(0, || run(&counting))
    }));
    let payload = caught.expect_err("the run reaches the cmevla boundary scan");
    let message = jbotci_interrupt::panic_message(payload.as_ref(), "the probe panicked");
    assert!(
        message.contains("cmevla boundary budget exceeded"),
        "{message}"
    );
    let seen = seen.load(std::sync::atomic::Ordering::Relaxed);
    assert!(seen > 1, "the run polls before the first visit");
    jbotci_interrupt::CancellationToken::trip_after_checks(seen)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok() || ret.as_ref().err().is_some_and(MorphologyError::is_interrupted))]
pub(crate) fn lex_single_word_shape(
    input: &str,
    options: &MorphologyOptions,
) -> Result<Option<Word>, MorphologyError> {
    Segmenter::new(input, options, None).lex_one()
}

/// One word region's recognition cache, keyed by its byte span in the input.
///
/// A later pass over the same word adopts the cache instead of recognizing
/// the text again. The cache is shared, not copied. Every region holds at
/// least one character, so the byte span is never empty.
#[invariant(*byte_start < *byte_end)]
#[derive(Debug, Clone)]
pub struct WordRegionCache {
    pub byte_start: usize,
    pub byte_end: usize,
    pub cache: MorphologyRecognitionCache,
}

/// The warm cache of the smallest region holding a byte span, if any.
///
/// A later pass over one word adopts its own region's cache instead of
/// recognizing the text again. The smallest holding region is that word's
/// own tables; a wider region holds another span's tables and never serves.
#[requires(byte_start <= byte_end)]
#[expensive_ensures(
    ret.is_none()
        || ret.is_some_and(|cache| {
            regions.iter().any(|region| {
                region.byte_start <= byte_start
                    && byte_end <= region.byte_end
                    && std::ptr::eq(&region.cache, cache)
            })
        })
)]
pub fn warm_cache_for_span(
    regions: &[WordRegionCache],
    byte_start: usize,
    byte_end: usize,
) -> Option<&MorphologyRecognitionCache> {
    regions
        .iter()
        .filter(|region| region.byte_start <= byte_start && byte_end <= region.byte_end)
        .min_by_key(|region| region.byte_end - region.byte_start)
        .map(|region| &region.cache)
}

/// Read one word shape and keep every recognition cache the read filled.
///
/// A later pass over the same text adopts a matching region's cache instead
/// of recognizing it again. Regions are keyed by byte span: the caller hands
/// them to the next pass, which reuses the one whose spelling it reads.
/// Reads that a later top-level read cleared stay here.
/// An empty vector means no word region opened, so there is no cache to keep.
#[requires(true)]
#[ensures(
    ret.0.as_ref().is_ok()
        || ret
            .0
            .as_ref()
            .err()
            .is_some_and(MorphologyError::is_interrupted)
)]
#[expensive_ensures(ret.1.iter().all(|region| region.cache.polls(&options.cancellation)))]
pub(crate) fn lex_single_word_shape_with_cache(
    input: &str,
    options: &MorphologyOptions,
) -> (Result<Option<Word>, MorphologyError>, Vec<WordRegionCache>) {
    let mut segmenter = Segmenter::new(input, options, None);
    segmenter.retain_regions = true;
    let result = segmenter.lex_one();
    (result, segmenter.past_regions.take())
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn lex_words_attempt(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
) -> LexicalSegmentationAttempt {
    let mut segmenter = Segmenter::new(input, options, source_id);
    let result = segmenter.lex_words();
    segmenter.push_ignored_characters_advice();
    new!(LexicalSegmentationAttempt {
        result,
        warnings: segmenter.warnings,
    })
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn segment_words_with_modifiers_attempt(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
    cache: Option<MorphologyRecognitionCache>,
) -> MorphologySegmentAttempt {
    let mut segmenter = Segmenter::new(input, options, source_id);
    segmenter.warm_caches = cache.into_iter().collect();
    segmenter.segment_attempt()
}

/// Segment with coverage, reusing the caches a previous read filled wherever
/// a region's spelling matches. Also returns every region cache the read
/// filled keyed by byte span, so a later pass over one of those words can
/// adopt it instead of recognizing the text again. Reads that a later
/// top-level read cleared stay here: only the live vector is cleared.
#[requires(true)]
#[expensive_ensures(
    ret.as_ref().is_ok_and(|ok| {
        ok.1
            .iter()
            .all(|region| region.cache.polls(&options.cancellation))
    }) || ret.is_err()
)]
pub(crate) fn segment_words_with_modifiers_and_coverage_with_cache(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
    warm: &[WordRegionCache],
) -> Result<(ModifierSegmentation, Vec<WordRegionCache>), MorphologyError> {
    let mut segmenter = Segmenter::new(input, options, source_id);
    segmenter.warm_caches = warm.iter().map(|region| region.cache.clone()).collect();
    segmenter.retain_regions = true;
    segmenter.segment_coverage()
}

/// Try strict segmentation and dialect application first.
/// If either fails without interruption, start a new attempt with recovery.
/// Return the report from whichever attempt supplies the result.
#[requires(true)]
#[ensures(true)]
pub(crate) fn segment_words_with_modifiers_recovered_attempt(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
) -> RecoveredMorphologySegmentAttempt {
    let strict_attempt = Segmenter::new(input, options, source_id.clone()).segment_attempt();
    let strict_attempt = strict_attempt.into_data();
    // Cancellation is not a reader failure. Do not start recovery, and do not
    // keep the words recognized before the flag was set.
    if strict_attempt
        .result
        .as_ref()
        .is_err_and(MorphologyError::is_interrupted)
    {
        return new!(RecoveredMorphologySegmentAttempt {
            result: interrupted_segmentation(source_id),
            trace: strict_attempt.trace,
        });
    }
    if let Ok(words) = strict_attempt.result.and_then(|words| {
        crate::apply_compiled_dialect_entries(words, &options.compiled_dialect, input)
    }) {
        let result = new!(RecoveredMorphologySegmentation {
            words,
            errors: Vec::new(),
            error_regions: Vec::new(),
            warnings: strict_attempt.warnings,
            lexical_attempts: Vec::new(),
        });
        return new!(RecoveredMorphologySegmentAttempt {
            result,
            trace: strict_attempt.trace,
        });
    }

    let segmenter = Segmenter::new(input, options, source_id);
    segmenter.segment_recovered_attempt()
}

/// A cancelled segmentation is not a partial word list and not an invalid word.
///
/// The empty span keeps the error count aligned with the region count.
/// Callers match [`MorphologyError::is_interrupted`] before rendering.
#[requires(true)]
#[ensures(ret.words.is_empty() && ret.was_interrupted() && ret.error_regions.len() == 1 && ret.lexical_attempts.is_empty())]
fn interrupted_segmentation(source_id: Option<SourceId>) -> RecoveredMorphologySegmentation {
    let span = SourceSpan::new(source_id, 0, 0, 0, 0).expect("an empty span is ordered");
    new!(RecoveredMorphologySegmentation {
        words: Vec::new(),
        errors: vec![MorphologyError::Interrupted],
        error_regions: vec![span],
        warnings: Vec::new(),
        lexical_attempts: Vec::new(),
    })
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn segment_words_for_display_attempt(
    input: &str,
    options: &MorphologyOptions,
    source_id: Option<SourceId>,
) -> DisplaySegmentAttempt {
    let segmenter = Segmenter::new(input, options, source_id);
    segmenter.segment_display_attempt()
}

/// Read the source through a cursor, including words that erasure removes.
#[requires(cursor_char <= input.len())]
#[ensures(true)]
pub(crate) fn display_source_at(
    input: &str,
    cursor_char: usize,
    options: &MorphologyOptions,
) -> Result<DisplaySource, MorphologyError> {
    let mut segmenter = Segmenter::new(input, options, None);
    segmenter.lexical_attempts = Some(Vec::new());
    let mut words = Vec::new();
    let reached_cursor = segmenter.read_display_words(&mut words, Some(cursor_char))?;
    Ok(new!(DisplaySource {
        words,
        reached_cursor,
        lexical_attempts: segmenter
            .lexical_attempts
            .take()
            .expect("a cursor read records attempts"),
    }))
}

/// A failed word operation stays erasable until the word pass ends.
#[invariant(span.char_start < span.char_end)]
#[invariant(matches!(error, MorphologyError::Invalid { char_start, char_end, .. } if span.char_start <= *char_start && *char_end <= span.char_end))]
#[derive(Debug, Clone, PartialEq, Eq)]
struct MagicWordFault {
    class: SAMatchTag,
    span: SourceSpan,
    error: MorphologyError,
}

#[invariant(crate::morphology_error_recovery_start(error).is_none_or(|start| region.char_start <= start && start <= region.char_end))]
#[derive(Debug)]
struct RecoveryFailure {
    error: MorphologyError,
    region: SourceSpan,
}

#[invariant(::Word(_) => true)]
#[invariant(::Fault(_) => true)]
#[derive(Debug, Clone, PartialEq, Eq)]
enum StreamUnit {
    Word(WordLike),
    Fault(MagicWordFault),
}

impl StreamUnit {
    #[requires(true)]
    #[ensures(ret.is_some() == matches!(self, Self::Word(_)))]
    fn word(&self) -> Option<&WordLike> {
        match self {
            Self::Word(word) => Some(word),
            Self::Fault(_) => None,
        }
    }

    #[requires(true)]
    #[ensures(ret == self.word().is_some_and(is_y_word))]
    fn is_y(&self) -> bool {
        self.word().is_some_and(is_y_word)
    }

    #[requires(true)]
    #[ensures(ret == self.word().is_some_and(is_su_boundary))]
    fn is_su_boundary(&self) -> bool {
        self.word().is_some_and(is_su_boundary)
    }

    #[requires(true)]
    #[ensures(matches!(self, Self::Word(word) if ret == sa_match_tag(word)) || matches!(self, Self::Fault(fault) if ret == Some(fault.class)))]
    fn sa_class(&self) -> Option<SAMatchTag> {
        match self {
            Self::Word(word) => sa_match_tag(word),
            Self::Fault(fault) => Some(fault.class),
        }
    }

    #[requires(true)]
    #[ensures(ret.start <= ret.end)]
    fn char_range(&self) -> std::ops::Range<usize> {
        match self {
            Self::Word(word) => {
                let (start, end) = word_like_char_range(word).expect("a word has a source span");
                start..end
            }
            Self::Fault(fault) => fault.span.char_start..fault.span.char_end,
        }
    }
}

#[requires(true)]
#[bityzba::expensive_requires(units.iter().any(|unit| matches!(unit, StreamUnit::Fault(_))) || {
    let mut order = crate::SourceAttributionOrder::new();
    for unit in &units {
        if let Some(word) = unit.word() {
            order.observe_word(word);
        }
    }
    order.conflict().is_none()
})]
#[ensures(ret.as_ref().is_ok_and(|words| words.len() <= old(units.len())) || ret.is_err())]
#[bityzba::expensive_ensures(ret.as_ref().map_or(true, |words| crate::words_have_ordered_source_attribution(words)))]
fn finish_stream(units: Vec<StreamUnit>) -> Result<Vec<WordLike>, MorphologyError> {
    units
        .into_iter()
        .map(|unit| match unit {
            StreamUnit::Word(word) => Ok(word),
            StreamUnit::Fault(fault) => Err(fault.into_data().error),
        })
        .collect()
}

#[derive(Debug, Clone, Copy)]
#[invariant(true)]
struct SourceChar {
    byte_offset: usize,
    value: char,
    /// First source position at or after this one that is not a comma.
    after_commas: usize,
}

#[invariant(true)]
#[derive(Debug)]
struct Segmenter<'a> {
    input: &'a str,
    options: &'a MorphologyOptions,
    source_id: Option<SourceId>,
    source_index: SourceRecognitionIndex,
    /// Caches a previous read filled, matched to each new region by spelling.
    ///
    /// One cache cannot serve every region of a longer text, so the previous
    /// pass hands over all of its regions and each new region reuses the one
    /// whose spelling it reads.
    warm_caches: Vec<MorphologyRecognitionCache>,
    index: usize,
    pending: Option<SaReplacement>,
    warnings: Vec<MorphologyWarning>,
    /// Source character positions actually consumed through the new tier.
    /// A dense flag vector keeps speculative revisits idempotent.
    ignored_character_flags: Vec<bool>,
    /// New ignored positions in a speculative replacement quote read.
    ignored_probe: Option<Vec<usize>>,
    /// Disabled only while probing for a ZOI closing delimiter. The closer
    /// search and the closing word stay independent of the permissive tier, so
    /// permissive mode keeps every closer of strict mode. Only the opening
    /// edge of a quote can eat a permissive boundary: the one that ended the
    /// opening delimiter word.
    boundary_mode: BoundaryMode,
    trace: TraceRecorder,
    source_spans: Option<Vec<SourceSpan>>,
    faho_terminator: Option<SourceSpan>,
    /// One recognition region for the current unspaced span.
    ///
    /// `lojban_word_starts_at` calls back into this search on the suffix.
    /// A separate cache for every suffix stays alive with its parents and
    /// repeats that suffix at every later word start. The region holds one
    /// cache for the span and the word found at each source index.
    word_regions: RefCell<Vec<ActiveWordRegion>>,
    /// Every region cache this read filled, in opening order.
    ///
    /// A new top-level read clears `word_regions`, so the live vector never
    /// holds every region. A later pass still reuses each region's tables,
    /// so a read that hands its regions over keeps every pushed region's
    /// cache here until the read ends. Each entry shares its tables instead
    /// of copying them. Reads that hand nothing over keep this empty, so
    /// region caches still die with their regions.
    past_regions: RefCell<Vec<WordRegionCache>>,
    /// Whether pushed regions are also kept in `past_regions`.
    ///
    /// Only reads whose regions travel to a later pass set this. Every other
    /// read frees each region cache when its region pops, which is what the
    /// payload lifetime accounting relies on.
    retain_regions: bool,
    word_region_depth: Cell<usize>,
    /// The nucleus check starts the converter anew at a source position.
    /// The two maps keep strict and permissive word boundaries separate.
    pause_required_nuclei: [RefCell<HashMap<SourcePosition, bool>>; 2],
    /// The spelling under the current failed read.
    ///
    /// A speculative read saves this value and restores it. A successful word
    /// clears it. A read that records attempts stores it beside the words.
    pending_attempt: Option<crate::LexicalAttempt>,
    /// Failed spellings for recovery and for a cursor read. Other reads do not
    /// record attempts.
    lexical_attempts: Option<Vec<crate::LexicalAttempt>>,
    /// Hesitation words that a quote reader skipped, in source order.
    ///
    /// Only a complete display read keeps them. The view writes them, but
    /// they are not words of the parse.
    noise_words: Option<Vec<Word>>,
}

#[invariant(expensive_snapshot.as_ref().is_none_or(|snapshot| {
    snapshot.words.len() == *word_count && snapshot.warnings.len() == *warning_count
}))]
#[derive(Debug, Clone)]
struct RecoveryCheckpoint {
    index: usize,
    word_count: usize,
    warning_count: usize,
    source_span_count: usize,
    expensive_snapshot: Option<RecoveryDeepSnapshot>,
}

#[invariant(warnings.iter().all(|warning| warning.char_start < warning.char_end))]
#[derive(Debug, Clone)]
struct RecoveryDeepSnapshot {
    words: Vec<StreamUnit>,
    warnings: Vec<MorphologyWarning>,
}

#[cfg(feature = "expensive_contracts")]
#[requires(true)]
#[ensures(ret.is_some())]
fn recovery_deep_snapshot(
    words: &[StreamUnit],
    warnings: &[MorphologyWarning],
) -> Option<RecoveryDeepSnapshot> {
    Some(new!(RecoveryDeepSnapshot {
        words: words.to_vec(),
        warnings: warnings.to_vec(),
    }))
}

#[cfg(not(feature = "expensive_contracts"))]
#[requires(true)]
#[ensures(ret.is_none())]
fn recovery_deep_snapshot(
    _words: &[StreamUnit],
    _warnings: &[MorphologyWarning],
) -> Option<RecoveryDeepSnapshot> {
    None
}

#[invariant(::Morphology => true)]
#[invariant(::Display => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SegmentMode {
    Morphology,
    Display,
}

impl SegmentMode {
    #[requires(true)]
    #[ensures(true)]
    fn trace_label(self) -> MorphologyTraceLabel {
        match self {
            Self::Morphology => MorphologyTraceLabel::Segment,
            Self::Display => MorphologyTraceLabel::DisplaySegment,
        }
    }
}

#[invariant(true)]
struct WordRegionGuard<'segment, 'input> {
    segmenter: &'segment Segmenter<'input>,
    pop_region: bool,
}

impl Drop for WordRegionGuard<'_, '_> {
    #[requires(self.segmenter.word_region_depth.get() > 0)]
    #[ensures(self.segmenter.word_region_depth.get() == old(self.segmenter.word_region_depth.get()) - 1)]
    #[ensures(self.segmenter.word_region_depth.get() > 0 || self.segmenter.word_regions.borrow().len() <= 1)]
    fn drop(&mut self) {
        let depth = &self.segmenter.word_region_depth;
        depth.set(depth.get() - 1);
        if self.pop_region {
            self.segmenter.word_regions.borrow_mut().pop();
        }
    }
}

impl WordRegionGuard<'_, '_> {
    #[requires(true)]
    #[ensures(true)]
    fn mark_word_start(&self, start: usize) -> WordStartGuard<'_> {
        let regions = &self.segmenter.word_regions;
        let start = SourcePosition(start);
        let open_regions = regions.borrow();
        let region_index = open_regions.len() - 1;
        let region = &open_regions[region_index];
        region
            .memo
            .borrow_mut()
            .insert(start, new!(WordStartMemo::Running));
        WordStartGuard {
            regions,
            region_index,
            start,
            finished: false,
        }
    }
}

#[invariant(true)]
struct WordStartGuard<'region> {
    regions: &'region RefCell<Vec<ActiveWordRegion>>,
    region_index: usize,
    start: SourcePosition,
    finished: bool,
}

impl WordStartGuard<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn finish(mut self, result: Option<Rc<StreamingWordCandidate>>) {
        let regions = self.regions.borrow();
        let region = &regions[self.region_index];
        region
            .memo
            .borrow_mut()
            .insert(self.start, new!(WordStartMemo::Done(result)));
        self.finished = true;
    }
}

impl Drop for WordStartGuard<'_> {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        if !self.finished {
            let regions = self.regions.borrow();
            let region = &regions[self.region_index];
            region.memo.borrow_mut().remove(&self.start);
        }
    }
}

#[invariant(::Done(candidate) => candidate.as_ref().is_none_or(|word| word.end > 0 && !word.phonemes.is_empty()))]
#[derive(Debug, Clone)]
enum WordStartMemo {
    Running,
    /// `None` is a finished index that is not a word.
    /// `Some` is a finished word, and that word consumed input.
    Done(Option<Rc<StreamingWordCandidate>>),
}

/// The outermost normalized span and the recognizer cache for its suffixes.
///
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum BoundaryMode {
    Strict,
    Permissive,
}

impl BoundaryMode {
    #[requires(true)]
    #[ensures(ret.is_permissive() == permissive)]
    fn from_permissive(permissive: bool) -> Self {
        if permissive {
            Self::Permissive
        } else {
            Self::Strict
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn is_permissive(self) -> bool {
        self == Self::Permissive
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialOrd, Ord, PartialEq, Eq, Hash)]
struct SourcePosition(usize);

#[invariant(start < end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct SourceQuery {
    start: SourcePosition,
    end: SourcePosition,
    mode: BoundaryMode,
}

/// One indicator query of a word region. Every view that the region accepts
/// shares its letters, so `at` and the shared offset of the letter at `at`
/// give the same letters and the same source positions to every view.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct IndicatorQuery {
    at: SourcePosition,
    shared_stripped_offset: usize,
}

/// A region holds the recognition cache of one view. It also serves every
/// view of the same conversion whose letters are a suffix of its letters and
/// whose boundary mode is the same. The word search uses the mode in
/// `candidate_end`.
#[invariant(recognition.normalized().source_char_count == source.end.0 - source.start.0)]
#[derive(Debug)]
struct ActiveWordRegion {
    source: SourceQuery,
    recognition: candidate::RegionRecognition,
    memo: RefCell<HashMap<SourcePosition, WordStartMemo>>,
    indicators: RefCell<HashMap<IndicatorQuery, bool>>,
}

// The suffix comparison reads every letter of the view, and a request calls
// this function once for each word start. Cheap contracts run in release
// builds, so only the length comparison is cheap (R1-H1 of #1253).
#[requires(normalized.source_char_count == query.end.0 - query.start.0)]
#[ensures(ret -> normalized.stripped_chars().len() <= region.recognition.normalized().stripped_chars().len())]
#[bityzba::expensive_ensures(ret -> region.recognition.normalized().stripped_chars().ends_with(normalized.stripped_chars()))]
fn region_accepts_suffix(
    region: &ActiveWordRegion,
    query: SourceQuery,
    normalized: &NormalizedCandidate,
) -> bool {
    region.source.mode == query.mode
        && query.end == region.source.end
        && query.start >= region.source.start
        && region.recognition.normalized().contains_view(normalized)
}

/// The offset of the first letter of `normalized` in the cache of `region`.
#[requires(region.recognition.normalized().contains_view(normalized))]
#[ensures(ret.0 <= region.recognition.cache().char_count())]
fn shared_stripped_offset(
    region: &ActiveWordRegion,
    normalized: &NormalizedCandidate,
) -> RecognitionPos {
    RecognitionPos(
        normalized.shared_stripped_start()
            - region.recognition.normalized().shared_stripped_start(),
    )
}

impl<'a> Segmenter<'a> {
    #[requires(true)]
    #[ensures(true)]
    fn chars(&self) -> &[SourceChar] {
        self.source_index.chars()
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(true)]
    fn emission_spelling(
        &self,
        start: usize,
        end: usize,
        normalized: &[NormalizedSourceChar],
    ) -> crate::segment::RecognitionSpelling {
        let regions = self.word_regions.borrow();
        let shared = regions.last().and_then(|region| {
            if region.source.mode != self.boundary_mode
                || start < region.source.start.0
                || end > region.source.end.0
            {
                return None;
            }
            let source_start = region.source.start.0;
            let view = region.recognition.normalized();
            let from = view.boundary_at(start - source_start)?.stripped_end();
            let to = view.boundary_at(end - source_start)?.stripped_end();
            crate::segment::RecognitionSpelling::matching(
                region.recognition.cache(),
                from..to,
                normalized,
            )
        });
        shared.unwrap_or_else(|| crate::segment::RecognitionSpelling::fresh(normalized))
    }

    #[requires(true)]
    #[ensures(ret.index == 0)]
    #[ensures(ret.chars().len() == input.chars().count())]
    #[bityzba::expensive_ensures(ret.chars().iter().enumerate().all(|(index, source)| {
        if source.value == ',' {
            source.after_commas == ret.chars().get(index + 1)
                .map_or(ret.chars().len(), |next| next.after_commas)
        } else {
            source.after_commas == index
        }
    }))]
    fn new(input: &'a str, options: &'a MorphologyOptions, source_id: Option<SourceId>) -> Self {
        let mut chars = input
            .char_indices()
            .inspect(|_| {
                count_recognition_work!(SourceCandidate, Read);
            })
            .map(|(byte_offset, value)| SourceChar {
                byte_offset,
                value,
                after_commas: 0,
            })
            .collect::<Vec<_>>();
        let mut after_commas = chars.len();
        for (index, source) in chars.iter_mut().enumerate().rev() {
            count_recognition_work!(SourceCandidate, Read);
            if source.value != ',' {
                after_commas = index;
            }
            source.after_commas = after_commas;
        }
        let ignored_character_flags = vec![false; chars.len()];
        let source_index = SourceRecognitionIndex::new(chars.into_boxed_slice());
        Self {
            input,
            options,
            source_id,
            source_index,
            warm_caches: Vec::new(),
            index: 0,
            pending: None,
            warnings: Vec::new(),
            ignored_character_flags,
            ignored_probe: None,
            boundary_mode: BoundaryMode::from_permissive(options.permissive_lexer),
            trace: TraceRecorder::new(options.trace.clone(), TracePhase::Morphology),
            source_spans: None,
            faho_terminator: None,
            word_regions: RefCell::new(Vec::new()),
            past_regions: RefCell::new(Vec::new()),
            retain_regions: false,
            word_region_depth: Cell::new(0),
            pause_required_nuclei: Default::default(),
            pending_attempt: None,
            lexical_attempts: None,
            noise_words: None,
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn segment_attempt(mut self) -> MorphologySegmentAttempt {
        self.trace_step(TraceLevel::Top, MorphologyTraceLabel::Strict, 0, 0, || None);
        let result = self.segment_words();
        self.push_ignored_characters_advice();
        let trace = self.trace.finish();
        new!(MorphologySegmentAttempt {
            result,
            warnings: self.warnings,
            trace,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn segment_recovered_attempt(mut self) -> RecoveredMorphologySegmentAttempt {
        self.trace_step(
            TraceLevel::Top,
            MorphologyTraceLabel::Recovered,
            0,
            0,
            || None,
        );
        let result = self.segment_words_recovered();
        let trace = self.trace.finish();
        new!(RecoveredMorphologySegmentAttempt { result, trace })
    }

    #[requires(true)]
    #[ensures(true)]
    fn segment_coverage(
        mut self,
    ) -> Result<(ModifierSegmentation, Vec<WordRegionCache>), MorphologyError> {
        self.source_spans = Some(Vec::new());
        let result = self.segment_words();
        self.push_ignored_characters_advice();
        let _ = self.trace.finish();
        let words = result?;
        let source_spans = self.source_spans.get_or_insert_with(Vec::new);
        source_spans.sort_by_key(|span| {
            (
                span.char_start,
                span.char_end,
                span.byte_start,
                span.byte_end,
            )
        });
        source_spans.dedup();
        Ok((
            new!(ModifierSegmentation {
                words,
                source_spans: self.source_spans.take().expect("coverage was enabled"),
                faho_terminator: self.faho_terminator,
            }),
            self.past_regions.take(),
        ))
    }

    #[requires(true)]
    #[ensures(true)]
    fn segment_display_attempt(mut self) -> DisplaySegmentAttempt {
        self.trace_step(TraceLevel::Top, MorphologyTraceLabel::Display, 0, 0, || {
            None
        });
        self.noise_words = Some(Vec::new());
        let result = self.segment_display().map(|words| {
            new!(DisplaySegmentation {
                words,
                noise_words: self
                    .noise_words
                    .take()
                    .expect("a display read keeps hesitation words"),
                faho_terminator: self.faho_terminator.take(),
            })
        });
        self.push_ignored_characters_advice();
        let trace = self.trace.finish();
        new!(DisplaySegmentAttempt {
            result,
            warnings: self.warnings,
            trace,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    #[bityzba::expensive_ensures(ret.as_ref().map_or(true, |words| crate::words_have_ordered_source_attribution(words)))]
    fn segment_words(&mut self) -> Result<Vec<WordLike>, MorphologyError> {
        let mut acc = Vec::new();
        let result: Result<(), MorphologyError> = (|| {
            let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
                "morphology.segment",
            ));
            while self.skip_magic_noise(true)? {
                if self.options.cancellation.is_cancelled_entry() {
                    return Err(MorphologyError::Interrupted);
                }
                if self.index == self.chars().len() {
                    break;
                }
                let segment = self.next_segment(SegmentMode::Morphology)?;
                self.process_segment(&mut acc, segment)?;
            }
            Ok(())
        })();
        match result {
            Ok(()) => {
                // The loop load sits after `skip_magic_noise` returns true, so
                // the exit where that call returns false never takes it. A
                // recognizer that only answered "no" because the flag was set
                // during the last word also arrives here with a normal
                // accumulator. Match the recovered path and refuse that result.
                if self.options.cancellation.is_cancelled_exit() {
                    Err(MorphologyError::Interrupted)
                } else {
                    finish_stream(acc)
                }
            }
            // A fault is an invalid word. An interrupt must not be replaced by one.
            Err(error) if error.is_interrupted() => Err(error),
            Err(error) => Err(acc
                .into_iter()
                .find_map(|unit| match unit {
                    StreamUnit::Fault(fault) => Some(fault.into_data().error),
                    StreamUnit::Word(_) => None,
                })
                .unwrap_or(error)),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn segment_words_recovered(&mut self) -> RecoveredMorphologySegmentation {
        self.lexical_attempts = Some(Vec::new());
        let mut words = Vec::new();
        let mut errors = Vec::new();
        let mut error_regions = Vec::new();
        let stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "morphology.recover",
        ));
        loop {
            // A handler can absorb a failed read and still return success.
            // Keep that spelling. The next read must not inherit it.
            self.retain_lexical_attempt();
            if self.options.cancellation.is_cancelled_entry() {
                return interrupted_segmentation(self.source_id.clone());
            }
            let checkpoint = self.recovery_checkpoint(&words);
            match self.skip_magic_noise(true) {
                Ok(true) => {}
                Ok(false) => break,
                Err(error) if error.is_interrupted() => {
                    return interrupted_segmentation(self.source_id.clone());
                }
                Err(error) => {
                    if !self.record_recovered_error(
                        checkpoint,
                        &mut words,
                        &mut errors,
                        &mut error_regions,
                        error,
                    ) {
                        break;
                    }
                    continue;
                }
            }
            if self.index == self.chars().len() {
                break;
            }
            let checkpoint = self.recovery_checkpoint(&words);
            let segment_result = match self.next_segment(SegmentMode::Morphology) {
                Ok(segment) => self.process_segment(&mut words, segment),
                Err(error) => Err(error),
            };
            match segment_result {
                Err(error) if error.is_interrupted() => {
                    return interrupted_segmentation(self.source_id.clone());
                }
                Err(error) => {
                    if !self.record_recovered_error(
                        checkpoint,
                        &mut words,
                        &mut errors,
                        &mut error_regions,
                        error,
                    ) {
                        break;
                    }
                }
                Ok(_) => {}
            }
        }
        drop(stage);
        self.push_ignored_characters_advice();
        let mut surviving_words = Vec::with_capacity(words.len());
        let mut failures: Vec<_> = errors
            .drain(..)
            .zip(error_regions.drain(..))
            .map(|(error, region)| new!(RecoveryFailure { error, region }))
            .collect();
        let application =
            crate::DialectApplication::new(&self.options.compiled_dialect, self.input);
        for unit in words {
            match unit {
                StreamUnit::Word(word) => {
                    if let Err(failure) = application.append_word(word, &mut surviving_words) {
                        let region = failure.span.clone();
                        failures.push(new!(RecoveryFailure {
                            error: MorphologyError::DialectExpansion(failure),
                            region,
                        }));
                    }
                }
                StreamUnit::Fault(fault) => {
                    let fault = fault.into_data();
                    failures.push(new!(RecoveryFailure {
                        error: fault.error,
                        region: fault.span
                    }));
                }
            }
        }
        self.append_recovered_failures(failures, &mut errors, &mut error_regions);
        if self.options.cancellation.is_cancelled_exit()
            || errors.iter().any(MorphologyError::is_interrupted)
        {
            return interrupted_segmentation(self.source_id.clone());
        }
        new!(RecoveredMorphologySegmentation {
            words: surviving_words,
            errors,
            error_regions,
            warnings: std::mem::take(&mut self.warnings),
            lexical_attempts: self
                .lexical_attempts
                .take()
                .expect("recovery records attempts"),
        })
    }

    #[requires(errors.is_empty() && error_regions.is_empty())]
    #[ensures(errors.len() == error_regions.len() && errors.len() <= self.options.max_recovery_errors.get())]
    #[bityzba::expensive_ensures(crate::recovered_morphology_errors_match_regions(
        errors,
        error_regions
    ))]
    fn append_recovered_failures(
        &self,
        mut failures: Vec<RecoveryFailure>,
        errors: &mut Vec<MorphologyError>,
        error_regions: &mut Vec<SourceSpan>,
    ) {
        failures.sort_by_key(|failure| failure.region.char_start);
        let mut failures = failures.into_iter().peekable();
        while let Some(first) = failures.next() {
            if errors.len() == self.options.max_recovery_errors.get() {
                break;
            }
            if failures
                .peek()
                .is_none_or(|next| first.region.char_end <= next.region.char_start)
            {
                let first = first.into_data();
                errors.push(first.error);
                error_regions.push(first.region);
                continue;
            }

            // A constructor can extend a fault across a skipped reader error.
            // Partition their combined coverage at diagnostic anchors. Keep
            // the original diagnostics and discard the complete fault unit.
            let mut start = first.region.char_start;
            let mut end = first.region.char_end;
            let mut group = vec![first];
            while failures
                .peek()
                .is_some_and(|next| next.region.char_start < end)
            {
                let next = failures.next().expect("an overlapping failure exists");
                end = end.max(next.region.char_end);
                group.push(next);
            }
            group.sort_by_key(|failure| {
                morphology_error_recovery_start(&failure.error).unwrap_or(failure.region.char_start)
            });
            let mut group = group.into_iter().peekable();
            while let Some(failure) = group.next() {
                if errors.len() == self.options.max_recovery_errors.get() {
                    break;
                }
                let boundary = group.peek().map_or(end, |next| {
                    morphology_error_recovery_start(&next.error).unwrap_or(next.region.char_start)
                });
                errors.push(failure.into_data().error);
                error_regions.push(self.recovery_source_span(start, boundary));
                start = boundary;
            }
        }
    }

    #[requires(true)]
    #[ensures(true)]
    #[bityzba::expensive_ensures(ret.as_ref().map_or(true, |words| crate::words_have_ordered_source_attribution(words)))]
    fn segment_display(&mut self) -> Result<Vec<WordLike>, MorphologyError> {
        let mut words = Vec::new();
        self.read_display_words(&mut words, None)?;
        Ok(words)
    }

    /// Read the words before word operations.
    ///
    /// Without a cursor, the first error ends the read and is the result.
    /// With a cursor, the read continues after an error that ends before it.
    /// If an error covers the cursor, keep the words read before that error.
    #[requires(true)]
    #[ensures(acc.len() >= old(acc.len()))]
    fn read_display_words(
        &mut self,
        acc: &mut Vec<WordLike>,
        cursor: Option<usize>,
    ) -> Result<bool, MorphologyError> {
        let stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
            "morphology.display",
        ));
        let mut skipped_errors = 0;
        loop {
            // A ZEI operand can fail while the read continues.
            self.retain_lexical_attempt();
            if self.options.cancellation.is_cancelled_entry() {
                return Err(MorphologyError::Interrupted);
            }
            self.skip_separators();
            if self.index == self.chars().len() || cursor.is_some_and(|cursor| self.index > cursor)
            {
                break;
            }
            let segment = match self.next_segment(SegmentMode::Display) {
                Ok(segment) => segment,
                Err(error) if error.is_interrupted() || cursor.is_none() => return Err(error),
                Err(error) => {
                    self.retain_lexical_attempt();
                    skipped_errors += 1;
                    if let Some(cursor) = cursor
                        && let Some(resume) = self.cursor_resume_index(&error, cursor)
                        && skipped_errors < self.options.max_recovery_errors.get()
                    {
                        self.index = resume;
                        continue;
                    }
                    return Ok(false);
                }
            };
            let reads_zei_operand =
                matches!(segment.as_slice(), [word] if word.cmavo() == Some(Cmavo::Zei));
            acc.extend(segment);
            if reads_zei_operand {
                self.read_display_zei_operand(acc)?;
            }
        }

        drop(stage);
        if self.options.cancellation.is_cancelled_exit() {
            return Err(MorphologyError::Interrupted);
        }
        Ok(cursor.is_none_or(|cursor| {
            self.faho_terminator
                .as_ref()
                .is_none_or(|end| cursor <= end.char_end)
        }))
    }

    /// Where a read for `cursor` continues after `error`.
    ///
    /// The normal recovery point comes first, so the read agrees with the
    /// parse. If the cursor lies before that point, no reader covers the text
    /// between the failed word and the cursor. The read then continues after
    /// the first separator, as in `mi klma.i`. A comma is not a separator, and
    /// a decimal point belongs to its number, so neither splits a word.
    #[requires(cursor <= self.chars().len())]
    #[ensures(ret.is_none_or(|resume| resume <= cursor))]
    #[ensures(ret.is_none_or(|resume| {
        morphology_error_recovery_start(error).is_some_and(|start| start < resume)
    }))]
    fn cursor_resume_index(&self, error: &MorphologyError, cursor: usize) -> Option<usize> {
        if matches!(error, MorphologyError::UnterminatedZoiQuote { .. }) {
            return None;
        }
        let start = morphology_error_recovery_start(error)?;
        self.recovery_resume_index(start)
            .filter(|resume| *resume <= cursor)
            .or_else(|| {
                ((start + 1)..cursor)
                    .find(|index| {
                        crate::is_separator_character(self.chars()[*index].value)
                            && !self.is_digit_sequence_point_at(*index)
                    })
                    .map(|index| index + 1)
            })
    }

    /// Read the words after a ZEI word in display mode.
    ///
    /// Morphology reads the word after ZEI as a plain word, after any Y
    /// words (see `handle_zei`). A quote opener or `fa'o` there is only the
    /// right part of the compound. Display reads the same words, so it reads
    /// the same text as the parse. Unlike morphology, display keeps the Y
    /// words, because the view writes them.
    #[requires(true)]
    #[ensures(acc.len() >= old(acc.len()))]
    #[ensures(self.index <= self.chars().len())]
    fn read_display_zei_operand(&mut self, acc: &mut Vec<WordLike>) -> Result<(), MorphologyError> {
        self.skip_y_words(Some(acc));
        let before_operand = self.index;
        match self.next_plain_word() {
            Ok(word) => acc.push(word),
            Err(error) if error.is_interrupted() => return Err(error),
            // The next pass of the display loop reads the operand again.
            Err(_) => self.index = before_operand,
        }
        Ok(())
    }

    #[requires(true)]
    #[ensures(ret.index == self.index)]
    #[ensures(ret.word_count == words.len())]
    #[ensures(ret.warning_count == self.warnings.len())]
    fn recovery_checkpoint(&self, words: &[StreamUnit]) -> RecoveryCheckpoint {
        new!(RecoveryCheckpoint {
            index: self.index,
            word_count: words.len(),
            warning_count: self.warnings.len(),
            source_span_count: self.source_span_count(),
            expensive_snapshot: recovery_deep_snapshot(words, &self.warnings),
        })
    }

    #[requires(checkpoint.index <= self.chars().len())]
    #[requires(words.len() >= checkpoint.word_count)]
    #[requires(errors.len() < self.options.max_recovery_errors.get())]
    #[ensures(self.index <= self.chars().len())]
    #[ensures(errors.len() <= self.options.max_recovery_errors.get())]
    fn record_recovered_error(
        &mut self,
        checkpoint: RecoveryCheckpoint,
        words: &mut Vec<StreamUnit>,
        errors: &mut Vec<MorphologyError>,
        error_regions: &mut Vec<SourceSpan>,
        error: MorphologyError,
    ) -> bool {
        self.retain_lexical_attempt();
        let checkpoint = checkpoint.into_data();
        let checkpoint_index = checkpoint.index;
        // No handler changes a unit before the checkpoint and then fails
        // (claim H1 of #1253): each one that can fail leaves `acc` as it
        // was on an error. So the words before the checkpoint are still the
        // words of the checkpoint, and the truncation restores them.
        words.truncate(checkpoint.word_count);
        self.warnings.truncate(checkpoint.warning_count);
        if let Some(spans) = self.source_spans.as_mut() {
            spans.truncate(checkpoint.source_span_count);
        }
        #[cfg(feature = "expensive_contracts")]
        if let Some(snapshot) = checkpoint.expensive_snapshot {
            assert_eq!(
                words.as_slice(),
                snapshot.words.as_slice(),
                "recovered morphology cheap word restore must match deep snapshot"
            );
            assert_eq!(
                self.warnings.as_slice(),
                snapshot.warnings.as_slice(),
                "recovered morphology cheap warning restore must match deep snapshot"
            );
        }
        self.index = checkpoint_index;

        let (region_end, should_continue) = match error {
            MorphologyError::UnterminatedZoiQuote { .. } => (self.chars().len(), false),
            _ => {
                let Some(error_start) = morphology_error_recovery_start(&error) else {
                    // SourceSpan errors should not arise from in-bounds segmentation, but
                    // recovery must still surface them instead of returning clean partial output.
                    error_regions
                        .push(self.recovery_source_span(checkpoint_index, checkpoint_index));
                    errors.push(error);
                    return false;
                };
                match self.recovery_resume_index(error_start) {
                    Some(resume) => (resume, true),
                    None => (self.chars().len(), false),
                }
            }
        };
        let region_start = checkpoint_index.min(region_end);
        error_regions.push(self.recovery_source_span(region_start, region_end));
        errors.push(error);
        self.index = region_end;
        should_continue && errors.len() < self.options.max_recovery_errors.get()
    }

    #[requires(error_start <= self.chars().len())]
    #[ensures(ret.is_none_or(|resume| resume > error_start && resume <= self.chars().len()))]
    fn recovery_resume_index(&self, error_start: usize) -> Option<usize> {
        ((error_start + 1)..self.chars().len())
            .find(|index| {
                count_recognition_work!(SourceCandidate, Read);
                self.chars()[*index].value.is_whitespace()
            })
            .map(|index| index + 1)
    }

    #[requires(true)]
    #[ensures(self.pending_attempt.is_none())]
    fn retain_lexical_attempt(&mut self) {
        if let Some(attempt) = self.pending_attempt.take() {
            self.lexical_attempts
                .as_mut()
                .expect("a pending attempt needs a record")
                .push(attempt);
        }
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(self.lexical_attempts.is_some() == self.pending_attempt.is_some())]
    fn note_lexical_attempt(&mut self, start: usize, end: usize, single_spelling: bool) {
        if self.lexical_attempts.is_some() {
            self.pending_attempt = Some(new!(LexicalAttempt {
                components: Vec::new(),
                span: self.recovery_source_span(start, end),
                single_spelling,
                quote: LexicalAttemptQuote::None,
            }));
        }
    }

    #[requires(!components.is_empty())]
    #[ensures(true)]
    fn attach_attempt_components(&mut self, components: Vec<WordLike>, quote: LexicalAttemptQuote) {
        if let Some(attempt) = self.pending_attempt.take() {
            self.pending_attempt =
                Some(attempt.with_data(data! { components: components, quote: quote }));
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn tag_attempt_marker(&mut self, marker: &WordLike, quote: LexicalAttemptQuote) {
        if self.pending_attempt.is_some()
            && let Some(word) = marker.bare_word()
        {
            self.attach_attempt_components(vec![WordLike::bare(word.clone())], quote);
        }
    }

    /// Keep the two words that a ZOI quote read before it failed.
    ///
    /// The quote has no body yet, so the empty attempt stands at `body_start`.
    /// The words after the marker keep their ordinary grammar.
    #[requires(marker.bare_word().is_some() && opening.span().char_end <= body_start)]
    #[requires(body_start <= self.chars().len())]
    #[ensures(self.lexical_attempts.is_some() == self.pending_attempt.is_some())]
    fn retain_opening_delimiter(&mut self, marker: &WordLike, opening: &Word, body_start: usize) {
        if self.lexical_attempts.is_none() {
            return;
        }
        let marker = marker.bare_word().expect("a checked ZOI marker");
        let components = vec![
            WordLike::bare(marker.clone()),
            WordLike::bare(opening.clone()),
        ];
        self.note_lexical_attempt(body_start, body_start, true);
        self.attach_attempt_components(components, LexicalAttemptQuote::None);
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(ret.char_start == start)]
    #[ensures(ret.char_end == end)]
    fn recovery_source_span(&self, start: usize, end: usize) -> SourceSpan {
        SourceSpan::new(
            self.source_id.clone(),
            self.byte_offset(start),
            self.byte_offset(end),
            start,
            end,
        )
        .expect("ordered in-bounds char offsets must produce a valid recovery span")
    }

    #[requires(start <= end)]
    #[ensures(true)]
    fn trace_step(
        &mut self,
        level: TraceLevel,
        label: MorphologyTraceLabel,
        start: usize,
        end: usize,
        detail: impl FnOnce() -> Option<String>,
    ) {
        let byte_start = self.byte_offset(start);
        let byte_end = self.byte_offset(end);
        self.trace.record_with_detail(
            level,
            TraceEventKind::MorphologyStep,
            label.name(),
            byte_start,
            byte_end,
            detail,
        );
    }

    #[requires(start <= end)]
    #[ensures(true)]
    fn trace_failure(
        &mut self,
        label: MorphologyTraceLabel,
        start: usize,
        end: usize,
        detail: impl FnOnce() -> Option<String>,
    ) {
        let byte_start = self.byte_offset(start);
        let byte_end = self.byte_offset(end);
        self.trace.record_with_detail(
            TraceLevel::Top,
            TraceEventKind::MorphologyFailure,
            label.name(),
            byte_start,
            byte_end,
            detail,
        );
    }

    #[requires(start <= end)]
    #[ensures(true)]
    fn trace_slice_detail(
        &self,
        level: TraceLevel,
        label: MorphologyTraceLabel,
        start: usize,
        end: usize,
    ) -> Option<String> {
        if self.trace.should_record(level, label.name()) {
            Some(self.slice(start, end).to_owned())
        } else {
            None
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn record_word_like_spans(&mut self, word: &WordLike) {
        if let Some(spans) = self.source_spans.as_mut() {
            spans.extend(word.source_spans().into_iter().cloned());
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn record_word_span(&mut self, word: &Word) {
        if let Some(spans) = self.source_spans.as_mut() {
            spans.push(word.span().clone());
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn source_span_count(&self) -> usize {
        self.source_spans.as_ref().map_or(0, Vec::len)
    }

    #[requires(self.index <= self.chars().len())]
    #[ensures(true)]
    fn next_segment(&mut self, mode: SegmentMode) -> Result<Vec<WordLike>, MorphologyError> {
        let words = self.next_segment_untracked(mode)?;
        if self.source_spans.is_some() {
            for word in &words {
                self.record_word_like_spans(word);
            }
        }
        Ok(words)
    }

    #[requires(self.index <= self.chars().len())]
    #[ensures(true)]
    fn next_segment_untracked(
        &mut self,
        mode: SegmentMode,
    ) -> Result<Vec<WordLike>, MorphologyError> {
        if let Some(pending) = self.pending.take() {
            let pending = pending.into_data();
            self.trace_step(
                TraceLevel::Detailed,
                mode.trace_label(),
                pending.start,
                pending.start,
                || None,
            );
            self.index = pending.end;
            return if pending.words.len() == 1 {
                self.finish_segment(
                    pending.words.into_iter().next().expect("one raw word"),
                    pending.start,
                )
            } else {
                Ok(pending.words)
            };
        }
        let mut words = self.next_lexical_segment(Some(mode.trace_label()))?;
        match words.len() {
            0 => Err(self.invalid_span(
                MorphologyErrorKind::ExpectedWord,
                self.index,
                self.index,
                None,
            )),
            1 => {
                let word = words.pop().expect("one lexical word");
                let start = word.span().char_start;
                self.finish_segment(WordLike::bare(word), start)
            }
            _ => Ok(words.into_iter().map(WordLike::bare).collect()),
        }
    }

    /// Read one lexical segment. A digit string can yield several words.
    #[requires(self.index <= self.chars().len())]
    #[ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|words|
        if words.is_empty() { self.index == self.chars().len() } else { self.index > old(self.index) }))]
    #[ensures(ret.is_err() || self.index <= self.chars().len())]
    fn next_lexical_segment(
        &mut self,
        trace_label: Option<MorphologyTraceLabel>,
    ) -> Result<SmallVec<[Word; 1]>, MorphologyError> {
        if self.options.cancellation.is_cancelled_entry() {
            return Err(MorphologyError::Interrupted);
        }
        self.skip_separators();
        if self.options.cancellation.is_cancelled_entry() {
            return Err(MorphologyError::Interrupted);
        }
        let start = self.index;
        if let Some(label) = trace_label {
            self.trace_step(TraceLevel::Detailed, label, start, start, || None);
        }
        if start == self.chars().len() {
            return Ok(SmallVec::new());
        }
        let candidate_end = self.candidate_end(start);
        if self.peek_char().is_some_and(|value| value.is_ascii_digit())
            && self.is_digit_sequence_candidate(start, candidate_end)
        {
            if trace_label.is_some() {
                let detail = self.trace_slice_detail(
                    TraceLevel::Detailed,
                    MorphologyTraceLabel::Digits,
                    start,
                    candidate_end,
                );
                self.trace_step(
                    TraceLevel::Detailed,
                    MorphologyTraceLabel::Digits,
                    start,
                    candidate_end,
                    move || detail,
                );
            }
            return self.digit_sequence();
        }
        self.read_lexical_word(candidate_end)
            .map(|word| smallvec![word])
    }

    #[requires(start <= self.index && self.index <= self.chars().len())]
    #[ensures(ret.is_err() || self.index <= self.chars().len())]
    fn finish_segment(
        &mut self,
        word: WordLike,
        start: usize,
    ) -> Result<Vec<WordLike>, MorphologyError> {
        let word_cmavo = word.cmavo();
        let quote_opener_kind = word_cmavo.and_then(Cmavo::quote_opener_kind);
        if quote_opener_kind == Some(QuoteOpenerKind::Replacement) {
            let word = self.replacement_quote_or_marker(word);
            if matches!(word.as_data(), data!(WordLike::ReplacementQuote { .. })) {
                self.trace_step(
                    TraceLevel::Detailed,
                    MorphologyTraceLabel::Replacement,
                    start,
                    self.index,
                    || None,
                );
            }
            return Ok(vec![word]);
        }
        if quote_opener_kind == Some(QuoteOpenerKind::QuotedWords) {
            self.trace_step(
                TraceLevel::Detailed,
                MorphologyTraceLabel::Lohu,
                start,
                self.index,
                || None,
            );
            return self.lohu_quote(word);
        }
        if quote_opener_kind == Some(QuoteOpenerKind::DelimitedNonLojban) {
            self.trace_step(
                TraceLevel::Detailed,
                MorphologyTraceLabel::Zoi,
                start,
                self.index,
                || None,
            );
            return self.zoi_quote(word);
        }
        if quote_opener_kind == Some(QuoteOpenerKind::SingleWord) {
            self.trace_step(
                TraceLevel::Detailed,
                MorphologyTraceLabel::SingleWord,
                start,
                self.index,
                || None,
            );
            return self.single_word_quote(word);
        }
        if quote_opener_kind == Some(QuoteOpenerKind::ParsedWord) {
            let trace_label = if word_cmavo == Some(Cmavo::Zo) {
                MorphologyTraceLabel::Zo
            } else {
                MorphologyTraceLabel::Mahoi
            };
            self.trace_step(TraceLevel::Detailed, trace_label, start, self.index, || {
                None
            });
            return self.parsed_word_quote(word);
        }
        // Both modes stop at `fa'o`. The text after it is not Lojban, so a
        // display pass that read on could fail on text that the parse accepts.
        if word_cmavo == Some(Cmavo::Faho) {
            self.trace_step(
                TraceLevel::Detailed,
                MorphologyTraceLabel::Faho,
                start,
                self.index,
                || None,
            );
            self.faho_terminator = word.source_spans().into_iter().next().cloned();
            self.index = self.chars().len();
            return Ok(vec![word]);
        }
        if self.index == start {
            return Err(self.invalid_span(
                MorphologyErrorKind::UnrecognizedWord,
                start,
                start,
                None,
            ));
        }
        Ok(vec![word])
    }

    #[requires(true)]
    #[ensures(ret.is_ok() || acc.len() == old(acc.len()))]
    #[bityzba::expensive_ensures(ret.is_ok() || *acc == old(acc.clone()))]
    fn process_segment(
        &mut self,
        acc: &mut Vec<StreamUnit>,
        segment: Vec<WordLike>,
    ) -> Result<(), MorphologyError> {
        if segment.len() != 1 {
            for word in segment {
                acc.push(StreamUnit::Word(word));
            }
            return Ok(());
        }
        let token = segment.into_iter().next().expect("length checked");
        self.process_token(acc, token)
    }

    #[requires(true)]
    #[ensures(ret.is_ok() || acc.len() == old(acc.len()))]
    #[bityzba::expensive_ensures(ret.is_ok() || *acc == old(acc.clone()))]
    fn process_token(
        &mut self,
        acc: &mut Vec<StreamUnit>,
        token: WordLike,
    ) -> Result<(), MorphologyError> {
        let token_cmavo = token.cmavo();
        if token.is_selmaho(Selmaho::Lohai) && !self.next_word_is_constructor() {
            let (start, end) = word_like_char_range(&token).expect("LOhAI has a source span");
            let error = self.invalid_span_with_detail(
                MorphologyErrorKind::ExpectedWord,
                end,
                end,
                self.context(MorphologyContextKind::ReplacementQuote, start, end),
                Some(new!(MorphologyErrorDetail::ExpectedWord {
                    expected: ExpectedWordDetailKind::ReplacementClose
                })),
            );
            acc.push(StreamUnit::Fault(new!(MagicWordFault {
                class: SAMatchTag::Cmavo(token_cmavo.expect("a bare LOhAI marker")),
                span: self.recovery_source_span(start, end),
                error,
            })));
            return Ok(());
        }
        if token_cmavo == Some(Cmavo::Lehu) {
            let (start, end) = word_like_char_range(&token).expect("LEhU has a source span");
            let error = self.invalid_span(MorphologyErrorKind::UnopenedQuote, start, end, None);
            acc.push(StreamUnit::Fault(new!(MagicWordFault {
                class: SAMatchTag::Cmavo(Cmavo::Lehu),
                span: self.recovery_source_span(start, end),
                error,
            })));
            return Ok(());
        }
        if token_cmavo == Some(Cmavo::Bu) {
            self.trace_step(
                TraceLevel::Detailed,
                MorphologyTraceLabel::Bu,
                self.index,
                self.index,
                || None,
            );
            self.handle_bu(acc, token);
            return Ok(());
        }
        if token_cmavo == Some(Cmavo::Si) {
            self.trace_step(
                TraceLevel::Detailed,
                MorphologyTraceLabel::Si,
                self.index,
                self.index,
                || None,
            );
            self.handle_si(acc);
            return Ok(());
        }
        if token_cmavo == Some(Cmavo::Faho) {
            return Ok(());
        }
        if token_cmavo == Some(Cmavo::Sa) {
            self.trace_step(
                TraceLevel::Detailed,
                MorphologyTraceLabel::Sa,
                self.index,
                self.index,
                || None,
            );
            return self.handle_sa(acc);
        }
        if token_cmavo == Some(Cmavo::Su) {
            self.trace_step(
                TraceLevel::Detailed,
                MorphologyTraceLabel::Su,
                self.index,
                self.index,
                || None,
            );
            self.handle_su(acc);
            return Ok(());
        }
        if token_cmavo == Some(Cmavo::Zei) {
            self.trace_step(
                TraceLevel::Detailed,
                MorphologyTraceLabel::Zei,
                self.index,
                self.index,
                || None,
            );
            return self.handle_zei(acc, token);
        }
        acc.push(StreamUnit::Word(token));
        Ok(())
    }

    #[requires(self.index == 0)]
    #[ensures(ret.as_ref().is_ok() || ret.as_ref().err().is_some_and(MorphologyError::is_interrupted))]
    fn lex_one(&mut self) -> Result<Option<Word>, MorphologyError> {
        let word = match self.next_lexical_segment(None) {
            Ok(mut words) if words.len() == 1 => words.pop(),
            Err(error) if error.is_interrupted() => return Err(error),
            _ => None,
        };
        self.skip_separators();
        // Recognition can finish after cancellation. Recheck before either Ok result.
        if self.options.cancellation.is_cancelled_exit() {
            return Err(MorphologyError::Interrupted);
        }
        if self.index != self.chars().len() {
            return Ok(None);
        }
        Ok(word)
    }

    #[requires(self.index == 0)]
    #[ensures(ret.is_err() || self.index == self.chars().len())]
    fn lex_words(&mut self) -> Result<Vec<ValsiUnit>, MorphologyError> {
        let mut words = Vec::new();
        loop {
            let segment = self.next_lexical_segment(None)?;
            if segment.is_empty() {
                return Ok(words);
            }
            for word in segment {
                words.push(self.read_valsi_unit(word)?);
            }
        }
    }

    #[requires(word.span().byte_len() > 0 && word.span().char_end <= self.index && self.index <= self.chars().len())]
    #[requires(!word.is_hesitation() || word.span().char_end == self.index)]
    #[ensures(ret.is_err() || self.index <= self.chars().len())]
    fn read_valsi_unit(&mut self, word: Word) -> Result<ValsiUnit, MorphologyError> {
        if word.is_hesitation() {
            self.read_y_or_letter(word)
        } else {
            Ok(new!(ValsiUnit::PlainWord(word)))
        }
    }

    #[requires(self.index <= self.chars().len())]
    #[ensures(ret.is_err() || self.index > old(self.index))]
    fn next_plain_word(&mut self) -> Result<WordLike, MorphologyError> {
        self.next_raw_word().map(WordLike::bare)
    }

    #[requires(self.index <= self.chars().len())]
    #[ensures(ret.is_err() || self.index > old(self.index))]
    fn next_raw_word(&mut self) -> Result<Word, MorphologyError> {
        if self.options.cancellation.is_cancelled_entry() {
            return Err(MorphologyError::Interrupted);
        }
        self.skip_separators();
        self.read_lexical_word(self.candidate_end(self.index))
    }

    #[requires(self.index <= candidate_end && candidate_end <= self.chars().len())]
    #[ensures(ret.is_err() || self.index > old(self.index))]
    #[ensures(ret.is_err() || self.index <= self.chars().len())]
    fn read_lexical_word(&mut self, candidate_end: usize) -> Result<Word, MorphologyError> {
        let start = self.index;
        if start == candidate_end {
            self.note_lexical_attempt(start, start, true);
            return Err(self.invalid_span(MorphologyErrorKind::ExpectedWord, start, start, None));
        }
        let normalized_candidate = self.checked_normalized_candidate(start, candidate_end);
        if let Some(normalized_candidate) = &normalized_candidate
            && let Some(candidate) =
                self.streaming_word_candidate(start, candidate_end, normalized_candidate)
        {
            let data!(StreamingWordCandidate {
                end,
                kind,
                phonemes
            }) = Rc::unwrap_or_clone(candidate).into_data();
            let raw = self.slice(start, end);
            self.index = end;
            self.trace_step(
                TraceLevel::Top,
                MorphologyTraceLabel::WordKind { kind },
                start,
                end,
                || Some(raw.to_owned()),
            );
            // A later check can still reject this candidate. Keep that spelling.
            return match self.build_word_with_candidate(
                start,
                end,
                kind,
                phonemes,
                Some(normalized_candidate),
            ) {
                Ok(word) => {
                    self.pending_attempt = None;
                    Ok(word)
                }
                Err(error) => {
                    self.note_lexical_attempt(start, end, true);
                    Err(error)
                }
            };
        }
        // A cancelled search returns no candidate. That is not an unrecognized word.
        if self.options.cancellation.is_cancelled_exit() {
            return Err(MorphologyError::Interrupted);
        }

        let error_end = self.trim_trailing_commas(start, candidate_end);
        if start == error_end {
            self.note_lexical_attempt(start, start, true);
            return Err(self.invalid_span(MorphologyErrorKind::ExpectedWord, start, start, None));
        }
        let raw = self.slice(start, error_end);
        if let Some((invalid_index, invalid_char)) =
            self.first_invalid_word_char(start, candidate_end)
        {
            self.trace_failure(
                MorphologyTraceLabel::Failure,
                invalid_index,
                invalid_index + 1,
                || Some(format!("unsupported character `{invalid_char}`")),
            );
            // A word character after the bad character is a separate suffix.
            // The highlight stays on the bad character.
            if self.lexical_attempts.is_some() {
                let single_spelling = !self.chars()[invalid_index + 1..error_end]
                    .iter()
                    .any(|source| crate::is_word_forming_character(source.value));
                self.note_lexical_attempt(start, error_end, single_spelling);
            }
            return Err(self.invalid_span_with_detail(
                MorphologyErrorKind::InvalidCharacter,
                invalid_index,
                invalid_index + 1,
                None,
                crate::phonotactic_error_detail(MorphologyErrorKind::InvalidCharacter),
            ));
        }
        let normalized = crate::segment::normalize_word_with_options(raw, self.options);
        if normalized.is_empty() {
            self.trace_failure(MorphologyTraceLabel::Failure, start, error_end, || {
                Some("no valid morphology characters".to_owned())
            });
            self.note_lexical_attempt(start, error_end, true);
            return Err(self.invalid_span(
                MorphologyErrorKind::UnrecognizedWord,
                start,
                error_end,
                None,
            ));
        }
        // The strict search failed. A whole-span lujvo guess can name a rafsi
        // that the stream already consumed. Keep the brivla that reached
        // post_word, then report the word that does not start.
        let failed_at = self.furthest_successful_word_end(start, candidate_end);
        let error_start = if failed_at > start && failed_at < error_end {
            failed_at
        } else {
            start
        };
        // The diagnostic can start later. The attempt keeps the whole candidate.
        // A later start means a suffix stayed unread.
        self.note_lexical_attempt(start, error_end, error_start == start);
        // `error_end` is already the trimmed candidate. `failed_at` is `start`
        // or an index strictly inside that span, so the span cannot be empty.
        let error = self.invalid_word_error(error_start, error_end);
        self.trace_failure(
            MorphologyTraceLabel::Failure,
            error_start,
            error_end,
            || Some(error.to_string()),
        );
        Err(error)
    }

    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[ensures(ret >= start && ret <= candidate_end)]
    fn furthest_successful_word_end(&self, start: usize, candidate_end: usize) -> usize {
        // Camxes reports the tail only after a completed brivla reaches
        // `post_word` and that check matches a following word shape.
        // `káibro` is that brivla. `dy` is that shape. The failure is `bra`.
        // `biryrka` never reaches `post_word` from `final_syllable`.
        // The lujvo failure stays on the whole span.
        // `bróda` is a complete gismu, but `'y` is not a word.
        // `post_word` matches no following word, so the lujvo failure stays.
        let Some(normalized) = self.checked_normalized_candidate(start, candidate_end) else {
            return start;
        };
        let brivla_end = {
            let _region = self.open_word_region(start, candidate_end, &normalized);
            self.relaxed_brivla_end(start, candidate_end, &normalized)
        };
        let Some(brivla_end) = brivla_end else {
            return start;
        };
        if brivla_end <= start || brivla_end >= candidate_end {
            return start;
        }
        let mut pos = brivla_end;
        let mut matched_following_word = false;
        while pos < candidate_end {
            if self.scan_is_cancelled() {
                return start;
            }
            let Some(next_normalized) = self.checked_normalized_candidate(pos, candidate_end)
            else {
                break;
            };
            let Some(next) = self.relaxed_word_end(pos, candidate_end, &next_normalized) else {
                break;
            };
            if next <= pos || next > candidate_end {
                break;
            }
            // The rest of the span is one word. The strict search still failed.
            // The original span stays the report.
            if next == candidate_end {
                return start;
            }
            pos = next;
            matched_following_word = true;
        }
        if matched_following_word { pos } else { start }
    }

    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[ensures(ret.is_none_or(|end| end > start && end <= candidate_end))]
    fn relaxed_word_end(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<usize> {
        let _region = self.open_word_region(start, candidate_end, normalized);
        self.relaxed_word_end_uncached(start, candidate_end, normalized)
    }

    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[ensures(ret.is_none_or(|end| end > start && end <= candidate_end))]
    fn relaxed_word_end_uncached(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<usize> {
        if let Some(end) = self.relaxed_cmevla_end(start, candidate_end, normalized) {
            return Some(end);
        }
        if let Some(end) = self.relaxed_cmavo_end(start, candidate_end, normalized) {
            return Some(end);
        }
        self.relaxed_brivla_end(start, candidate_end, normalized)
    }

    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(ret.is_none_or(|end| end > start && end <= candidate_end))]
    #[bityzba::expensive_ensures(crate::segment::reference_checks::compare(|| {
        let reference = self.relaxed_cmevla_end_over(start, normalized, normalized.word_ends());
        self.options.cancellation.is_cancelled_uninstrumented() || ret == reference
    }), "the end is the first end of the walk over every boundary")]
    fn relaxed_cmevla_end(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<usize> {
        self.relaxed_cmevla_end_over(
            start,
            normalized,
            self.cmevla_word_end(start, candidate_end, normalized),
        )
    }

    /// The first of `boundaries` where the relaxed reader accepts a cmevla.
    #[requires(true)]
    #[ensures(true)]
    fn relaxed_cmevla_end_over(
        &self,
        start: usize,
        normalized: &NormalizedCandidate,
        boundaries: impl IntoIterator<Item = UnitBoundary>,
    ) -> Option<usize> {
        for boundary in boundaries {
            count_recognition_work!(WordBoundary, VisitCandidate);
            let end = start + boundary.relative_end();
            if !self.pause_at(end) {
                continue;
            }
            if self.candidate_is_cmevla(start, normalized, boundary) {
                return Some(end);
            }
        }
        None
    }

    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(ret.is_none_or(|end| end > start && end <= candidate_end))]
    fn relaxed_cmavo_end(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<usize> {
        if let Some(done) = self.cmavo_candidate_prescan(start, candidate_end, normalized) {
            let candidate = done?;
            let data!(StreamingWordCandidate { end, .. }) = candidate.into_data();
            return Some(end);
        }
        self.relaxed_cmavo_splits(start, candidate_end, normalized)
    }

    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(ret.is_none_or(|end| end > start && end <= candidate_end))]
    #[bityzba::expensive_ensures(crate::segment::reference_checks::compare(|| {
        let reference = self.relaxed_cmavo_splits_over(
            start,
            candidate_end,
            normalized,
            self.every_cmavo_word_end(start, normalized, normalized.start_boundary()),
        );
        self.options.cancellation.is_cancelled_uninstrumented() || ret == reference
    }), "the end is the first end of the walk over every boundary")]
    fn relaxed_cmavo_splits(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<usize> {
        self.relaxed_cmavo_splits_over(
            start,
            candidate_end,
            normalized,
            self.cmavo_word_ends(
                start,
                candidate_end,
                normalized,
                normalized.start_boundary(),
            )
            .map(|(boundary, _)| boundary),
        )
    }

    /// The first of `boundaries` where the relaxed reader accepts the cmavo
    /// before it. Each of `boundaries` must end a cmavo form.
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[ensures(ret.is_none_or(|end| end > start && end <= candidate_end))]
    fn relaxed_cmavo_splits_over(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
        boundaries: impl Iterator<Item = UnitBoundary>,
    ) -> Option<usize> {
        for boundary in boundaries {
            count_recognition_work!(WordBoundary, VisitCandidate);
            if self.scan_is_cancelled() {
                return None;
            }
            let end = start + boundary.relative_end();
            if self.relaxed_cmavo_boundary_ok(start, end, candidate_end, boundary, normalized) {
                return Some(end);
            }
        }
        None
    }

    #[requires(prefix_start < prefix_end && prefix_end <= candidate_end && candidate_end <= self.chars().len())]
    #[requires(prefix_start + boundary.relative_end() == prefix_end)]
    #[ensures(true)]
    fn relaxed_cmavo_boundary_ok(
        &self,
        prefix_start: usize,
        prefix_end: usize,
        candidate_end: usize,
        boundary: UnitBoundary,
        normalized: &NormalizedCandidate,
    ) -> bool {
        if self.pause_at(prefix_end) {
            return true;
        }
        if normalized.repeats_diphthong_semivowel(normalized.start_boundary(), boundary) {
            return false;
        }
        if self.starts_with_pause_required_nucleus_at(prefix_end) {
            return self.indicator_cmavo_boundary_ok(
                normalized.start_boundary(),
                boundary,
                prefix_start,
                prefix_end,
                candidate_end,
                normalized,
            );
        }
        true
    }

    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(ret.is_none_or(|end| end > start && end <= candidate_end))]
    #[bityzba::expensive_ensures(crate::segment::reference_checks::compare(|| {
        let reference =
            self.relaxed_brivla_end_over(start, normalized, every_brivla_word_end(normalized));
        self.options.cancellation.is_cancelled_uninstrumented() || ret == reference
    }), "the end is the first end of the walk over every boundary")]
    fn relaxed_brivla_end(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<usize> {
        self.relaxed_brivla_end_over(
            start,
            normalized,
            self.brivla_word_ends(start, candidate_end, normalized),
        )
    }

    /// The first of `ends` where the relaxed reader accepts a brivla. Each
    /// end comes with the stress status of the letters before it.
    #[requires(true)]
    #[ensures(ret.is_none_or(|end| end > start))]
    fn relaxed_brivla_end_over(
        &self,
        start: usize,
        normalized: &NormalizedCandidate,
        ends: impl Iterator<Item = (UnitBoundary, ExplicitStress)>,
    ) -> Option<usize> {
        for (boundary, stress) in ends {
            count_recognition_work!(WordBoundary, VisitCandidate);
            if self.scan_is_cancelled() {
                return None;
            }
            if !crate::segment::ends_with_vocalic_nucleus(
                normalized.stripped_chars(),
                0,
                boundary.stripped_end(),
            ) {
                continue;
            }
            let end = start + boundary.relative_end();
            if !self.relaxed_brivla_boundary_ok(end, boundary, normalized, stress) {
                continue;
            }
            let classified = self.with_shared_cache(start, normalized, |offset, cache| {
                crate::segment::recognize_brivla(offset, offset + boundary.stripped_end(), cache)
            });
            if classified.is_some() {
                return Some(end);
            }
        }
        None
    }

    #[requires(end <= self.chars().len())]
    #[ensures(true)]
    fn relaxed_brivla_boundary_ok(
        &self,
        end: usize,
        boundary: UnitBoundary,
        normalized: &NormalizedCandidate,
        stress: ExplicitStress,
    ) -> bool {
        match stress {
            ExplicitStress::Unmarked => return self.pause_at(end),
            ExplicitStress::Misplaced => return false,
            ExplicitStress::Penultimate => {}
        }
        if self.pause_at(end) {
            return true;
        }
        if normalized.repeats_diphthong_semivowel(normalized.start_boundary(), boundary) {
            return false;
        }
        !self.starts_with_pause_required_nucleus_at(end)
    }

    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[ensures(ret.as_ref().is_none_or(|candidate| candidate.end > start && candidate.end <= candidate_end && !candidate.phonemes.is_empty()))]
    fn streaming_word_candidate(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<Rc<StreamingWordCandidate>> {
        let region = self.open_word_region(start, candidate_end, normalized);
        if let Some(cached) = self.finished_word_start(start) {
            return cached;
        }
        count_recognition_work!(WordBoundary, Evaluate);
        let word_start = region.mark_word_start(start);
        let result = self
            .streaming_word_candidate_uncached(start, candidate_end, normalized)
            .map(Rc::new);
        // A cancelled search did not prove that this index is not a word.
        // Leave the per-call memo without a Done(None) answer.
        if self.options.cancellation.is_cancelled_exit() {
            return None;
        }
        word_start.finish(result.clone());
        result
    }

    #[inline(never)]
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[ensures(ret.as_ref().is_none_or(|candidate| candidate.end > start && candidate.end <= candidate_end && !candidate.phonemes.is_empty()))]
    fn streaming_word_candidate_uncached(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<StreamingWordCandidate> {
        if let Some(candidate) = self.streaming_cmevla_candidate(start, candidate_end, normalized) {
            return Some(candidate);
        }
        if let Some(candidate) = self.streaming_cmavo_candidate(start, candidate_end, normalized) {
            return Some(candidate);
        }
        self.streaming_brivla_candidate(start, candidate_end, normalized)
    }

    /// Build or reuse the region, then return.
    ///
    /// Cache construction is about 10 KB of stack. The cmavo search that
    /// follows keeps this function's caller on the stack once per word.
    /// Returning first drops that frame before the search recurses. wasm32
    /// keeps that chain on the host stack, so the frame must not accumulate.
    #[inline(never)]
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(self.word_regions.borrow().last().is_some())]
    #[ensures(self.word_region_depth.get() == old(self.word_region_depth.get()) + 1)]
    fn open_word_region(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> WordRegionGuard<'_, 'a> {
        let parent_depth = self.word_region_depth.get();
        let query = new!(SourceQuery {
            start: SourcePosition(start),
            end: SourcePosition(candidate_end),
            mode: self.boundary_mode,
        });
        let reuse = self
            .word_regions
            .borrow()
            .last()
            .is_some_and(|region| region_accepts_suffix(region, query, normalized));
        if !reuse {
            // A relaxed parent can still be on the stack without a Running mark.
            // Keep its region alive while a child searches a different span.
            if parent_depth == 0 {
                self.word_regions.borrow_mut().clear();
            }
            self.push_word_region(query, normalized);
        }
        self.word_region_depth.set(parent_depth + 1);
        WordRegionGuard {
            segmenter: self,
            pop_region: !reuse && parent_depth > 0,
        }
    }

    #[inline(never)]
    #[requires(normalized.source_char_count == query.end.0 - query.start.0)]
    #[ensures(self.word_regions.borrow().last().is_some_and(|region| region.source == query))]
    fn push_word_region(&self, query: SourceQuery, normalized: &NormalizedCandidate) {
        let region = new!(ActiveWordRegion {
            source: query,
            recognition: candidate::RegionRecognition::new(
                normalized,
                &self.warm_caches,
                &self.options.cancellation,
            ),
            memo: RefCell::new(HashMap::new()),
            indicators: RefCell::new(HashMap::new()),
        });
        if self.retain_regions {
            // `SourceQuery` positions index characters, while region spans
            // are byte offsets, so convert before storing. Callers of
            // `warm_cache_for_span` pass UTF-8 spans; storing character
            // indices here would miss the cache on any non-ASCII query.
            self.past_regions.borrow_mut().push(new!(WordRegionCache {
                byte_start: self.byte_offset(query.start.0),
                byte_end: self.byte_offset(query.end.0),
                cache: region.recognition.cache().clone(),
            }));
        }
        self.word_regions.borrow_mut().push(region);
    }

    /// `Some` means this source index already finished inside the open region.
    /// The inner value is the word, or `None` when the index is not a word.
    #[requires(self.word_region_depth.get() > 0)]
    #[ensures(true)]
    fn finished_word_start(&self, start: usize) -> Option<Option<Rc<StreamingWordCandidate>>> {
        let regions = self.word_regions.borrow();
        let region = regions.last().expect("word region");
        match region
            .memo
            .borrow()
            .get(&SourcePosition(start))
            .map(WordStartMemo::as_data)
        {
            Some(data!(WordStartMemo::Done(result))) => Some(result.clone()),
            Some(data!(WordStartMemo::Running)) => {
                panic!("word-start recognition re-entered source index {start}")
            }
            None => None,
        }
    }

    #[requires(self.word_region_depth.get() > 0)]
    #[requires(normalized.source_char_count > 0 && start + normalized.source_char_count <= self.chars().len())]
    #[ensures(true)]
    fn with_shared_cache<R>(
        &self,
        start: usize,
        normalized: &NormalizedCandidate,
        body: impl FnOnce(usize, &MorphologyRecognitionCache) -> R,
    ) -> R {
        let regions = self.word_regions.borrow();
        let region = regions.last().expect("word region");
        let query = new!(SourceQuery {
            start: SourcePosition(start),
            end: SourcePosition(start + normalized.source_char_count),
            mode: self.boundary_mode,
        });
        assert!(region_accepts_suffix(region, query, normalized));
        let offset = shared_stripped_offset(region, normalized);
        body(offset.0, region.recognition.cache())
    }

    #[requires(from.stripped_end() <= to.stripped_end() && to.stripped_end() <= normalized.stripped_chars().len())]
    #[ensures(true)]
    fn with_stripped_cmavo<R>(
        &self,
        start: usize,
        normalized: &NormalizedCandidate,
        from: UnitBoundary,
        to: UnitBoundary,
        use_witness: impl FnOnce(crate::segment::cmavo_tail::Witness<'_>) -> R,
    ) -> Option<R> {
        self.with_shared_cache(start, normalized, |offset, cache| {
            crate::segment::cmavo_tail::form(
                cache,
                offset + from.stripped_end(),
                offset + to.stripped_end(),
                cache.char_count(),
            )
            .map(use_witness)
        })
    }

    #[inline(never)]
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(ret.as_ref().is_none_or(|candidate| candidate.end > start && candidate.end <= candidate_end && !candidate.phonemes.is_empty()))]
    #[bityzba::expensive_ensures(crate::segment::reference_checks::compare(|| {
        let reference = self.streaming_brivla_candidate_over(
            start,
            normalized,
            every_brivla_word_end(normalized),
        );
        self.options.cancellation.is_cancelled_uninstrumented() || ret == reference
    }), "the candidate is the first one of the walk over every boundary")]
    fn streaming_brivla_candidate(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<StreamingWordCandidate> {
        self.streaming_brivla_candidate_over(
            start,
            normalized,
            self.brivla_word_ends(start, candidate_end, normalized),
        )
    }

    /// The first of `ends` where the streaming reader accepts a brivla. Each
    /// end comes with the stress status of the letters before it.
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|candidate| candidate.end > start && !candidate.phonemes.is_empty()))]
    fn streaming_brivla_candidate_over(
        &self,
        start: usize,
        normalized: &NormalizedCandidate,
        ends: impl Iterator<Item = (UnitBoundary, ExplicitStress)>,
    ) -> Option<StreamingWordCandidate> {
        for (boundary, stress) in ends {
            count_recognition_work!(WordBoundary, VisitCandidate);
            if self.scan_is_cancelled() {
                return None;
            }
            if !crate::segment::ends_with_vocalic_nucleus(
                normalized.stripped_chars(),
                0,
                boundary.stripped_end(),
            ) {
                continue;
            }
            let end = start + boundary.relative_end();
            if !self.post_word_ok_for_brivla(end, boundary, normalized, stress) {
                continue;
            }
            let Some(kind) = self.with_shared_cache(start, normalized, |offset, cache| {
                crate::segment::recognize_brivla(offset, offset + boundary.stripped_end(), cache)
            }) else {
                continue;
            };
            let phonemes = normalized.render_prefix(boundary, true);
            // The rendering reads the prefix and writes one letter for each
            // letter of it. Each start renders at most one candidate.
            count_recognition_work!(Emission, Emit, phonemes.chars().count() as u64);
            return Some(new!(StreamingWordCandidate {
                end: end,
                kind: kind,
                phonemes: phonemes,
            }));
        }
        None
    }

    #[requires(end <= self.chars().len())]
    #[ensures(true)]
    fn post_word_ok_for_brivla(
        &self,
        end: usize,
        boundary: UnitBoundary,
        normalized: &NormalizedCandidate,
        stress: ExplicitStress,
    ) -> bool {
        match stress {
            ExplicitStress::Unmarked => self.pause_at(end),
            ExplicitStress::Misplaced => false,
            ExplicitStress::Penultimate => self.brivla_boundary_ok(end, boundary, normalized),
        }
    }

    #[requires(end <= self.chars().len())]
    #[ensures(true)]
    fn brivla_boundary_ok(
        &self,
        end: usize,
        boundary: UnitBoundary,
        normalized: &NormalizedCandidate,
    ) -> bool {
        if self.pause_at(end) {
            return true;
        }
        if normalized.repeats_diphthong_semivowel(normalized.start_boundary(), boundary) {
            return false;
        }
        self.post_word_at(end)
    }

    #[requires(boundary.stripped_end() <= normalized.stripped_chars().len())]
    #[ensures(true)]
    fn candidate_is_cmevla(
        &self,
        start: usize,
        normalized: &NormalizedCandidate,
        boundary: UnitBoundary,
    ) -> bool {
        // The stripped view omits commas. A written trailing comma still
        // prevents this boundary from ending a cmevla.
        if normalized.last_prefix_char(boundary) == Some(',') {
            return false;
        }
        self.with_shared_cache(start, normalized, |offset, cache| {
            crate::segment::is_cmevla_slice(offset, offset + boundary.stripped_end(), cache)
        })
    }

    #[inline(never)]
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(ret.as_ref().is_none_or(|candidate| candidate.end > start && candidate.end <= candidate_end && !candidate.phonemes.is_empty()))]
    #[bityzba::expensive_ensures(crate::segment::reference_checks::compare(|| {
        let reference =
            self.streaming_cmevla_candidate_over(start, normalized, normalized.word_ends());
        self.options.cancellation.is_cancelled_uninstrumented() || ret == reference
    }), "the candidate is the first one of the walk over every boundary")]
    fn streaming_cmevla_candidate(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<StreamingWordCandidate> {
        self.streaming_cmevla_candidate_over(
            start,
            normalized,
            self.cmevla_word_end(start, candidate_end, normalized),
        )
    }

    /// The first of `boundaries` where the streaming reader accepts a cmevla.
    #[requires(true)]
    #[ensures(ret.as_ref().is_none_or(|candidate| candidate.end > start && !candidate.phonemes.is_empty()))]
    fn streaming_cmevla_candidate_over(
        &self,
        start: usize,
        normalized: &NormalizedCandidate,
        boundaries: impl IntoIterator<Item = UnitBoundary>,
    ) -> Option<StreamingWordCandidate> {
        for boundary in boundaries {
            count_recognition_work!(WordBoundary, VisitCandidate);
            if self.scan_is_cancelled() {
                return None;
            }
            // The walk of a reference check is not a visit of the search.
            #[cfg(any(test, feature = "cmevla_boundary_counter"))]
            if !crate::segment::reference_checks::checking() {
                CMEVLA_BOUNDARIES.with(jbotci_budget::WorkCounter::charge);
            }
            let end = start + boundary.relative_end();
            if !self.pause_at(end) {
                continue;
            }
            if !self.candidate_is_cmevla(start, normalized, boundary) {
                continue;
            }
            let phonemes = normalized.render_prefix(boundary, false);
            // The rendering reads the prefix and writes one letter for each
            // letter of it. Each start renders at most one candidate.
            count_recognition_work!(Emission, Emit, phonemes.chars().count() as u64);
            return Some(new!(StreamingWordCandidate {
                end: end,
                kind: WordKind::Cmevla,
                phonemes: phonemes,
            }));
        }
        None
    }

    #[inline(never)]
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[ensures(ret.as_ref().is_none_or(|candidate| candidate.end > start && candidate.end <= candidate_end && !candidate.phonemes.is_empty()))]
    fn streaming_cmavo_candidate(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<StreamingWordCandidate> {
        // The shape check returns before the prefix search. The search is the
        // call that chains to the next word, so it must not keep that frame.
        if let Some(done) = self.cmavo_candidate_prescan(start, candidate_end, normalized) {
            return done;
        }
        self.streaming_cmavo_splits(start, candidate_end, normalized)
    }

    /// `Some` finishes the cmavo search. `None` means the prefix search still runs.
    ///
    /// The inner `None` means this span is not a cmavo. The shape check is
    /// about 10 KB of stack. A chain of `lo` keeps one search frame per word.
    /// This function returns before that search, so the 10 KB frame does not
    /// accumulate on the host stack. wasm32 cannot grow that stack.
    #[inline(never)]
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[ensures(ret.as_ref().is_none_or(|done| {
        done.as_ref()
            .is_none_or(|candidate| candidate.end > start && candidate.end <= candidate_end && !candidate.phonemes.is_empty())
    }))]
    fn cmavo_candidate_prescan(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<Option<StreamingWordCandidate>> {
        // The whole candidate ends at a boundary, so the scan needs no
        // lookup that could fail.
        let whole = normalized.end_boundary();
        let local_stripped_end = whole.stripped_end();
        let blocks_brivla = self.with_shared_cache(start, normalized, |offset, cache| {
            crate::segment::starts_with_cvcy_lujvo_chars_with_cache(
                offset,
                offset + local_stripped_end,
                cache,
            ) || crate::segment::recognize_brivla(offset, offset + local_stripped_end, cache)
                .is_some()
        });
        if blocks_brivla || self.candidate_is_cmevla(start, normalized, whole) {
            return Some(None);
        }
        let Some(stripped_prefix) = normalized.stripped_chars().get(..local_stripped_end) else {
            return Some(None);
        };
        if !stripped_prefix.is_empty()
            && self.with_shared_cache(start, normalized, |offset, cache| {
                cache.ranges().y_count(offset, offset + local_stripped_end) == local_stripped_end
            })
            && let Some(phonemes) = self.with_stripped_cmavo(
                start,
                normalized,
                normalized.start_boundary(),
                whole,
                |witness| witness.render(),
            )
        {
            return Some(Some(new!(StreamingWordCandidate {
                end: candidate_end,
                kind: WordKind::Cmavo,
                phonemes: phonemes,
            })));
        }
        None
    }

    #[inline(never)]
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(ret.as_ref().is_none_or(|candidate| candidate.end > start && candidate.end <= candidate_end && !candidate.phonemes.is_empty()))]
    #[bityzba::expensive_ensures(crate::segment::reference_checks::compare(|| {
        let reference = self.streaming_cmavo_splits_over(
            start,
            candidate_end,
            normalized,
            self.every_cmavo_word_end(start, normalized, normalized.start_boundary()),
        );
        self.options.cancellation.is_cancelled_uninstrumented() || ret == reference
    }), "the candidate is the first one of the walk over every boundary")]
    fn streaming_cmavo_splits(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<StreamingWordCandidate> {
        self.streaming_cmavo_splits_over(
            start,
            candidate_end,
            normalized,
            self.cmavo_word_ends(
                start,
                candidate_end,
                normalized,
                normalized.start_boundary(),
            )
            .map(|(boundary, _)| boundary),
        )
    }

    /// The first of `boundaries` where the streaming reader accepts the
    /// cmavo before it. Each of `boundaries` must end a cmavo form, so the
    /// loop renders only the form that it accepts.
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[ensures(ret.as_ref().is_none_or(|candidate| candidate.end > start && candidate.end <= candidate_end && !candidate.phonemes.is_empty()))]
    fn streaming_cmavo_splits_over(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
        boundaries: impl Iterator<Item = UnitBoundary>,
    ) -> Option<StreamingWordCandidate> {
        let word_start = normalized.start_boundary();
        for boundary in boundaries {
            count_recognition_work!(WordBoundary, VisitCandidate);
            if self.scan_is_cancelled() {
                return None;
            }
            let end = start + boundary.relative_end();
            if !self.cmavo_boundary_ok(start, word_start, end, boundary, candidate_end, normalized)
            {
                continue;
            }
            let phonemes =
                self.with_stripped_cmavo(start, normalized, word_start, boundary, |witness| {
                    witness.render()
                })?;
            return Some(new!(StreamingWordCandidate {
                end: end,
                kind: WordKind::Cmavo,
                phonemes: phonemes,
            }));
        }
        None
    }

    #[requires(true)]
    #[ensures(true)]
    fn parsed_word_quote(
        &mut self,
        marker_word_with_modifiers: WordLike,
    ) -> Result<Vec<WordLike>, MorphologyError> {
        let after_marker = self.index;
        self.skip_y_words(None);
        let quote_context = word_like_context(
            &marker_word_with_modifiers,
            MorphologyContextKind::QuotedWord,
        );
        // The skip ends only at another word or at an error. So this read
        // starts at the same position and never gives a Y.
        let word = match self.next_raw_word() {
            Ok(word) => word,
            Err(error) => {
                self.tag_attempt_marker(
                    &marker_word_with_modifiers,
                    LexicalAttemptQuote::UnfilteredWord,
                );
                return Err(if is_expected_word_error(&error) {
                    self.invalid_span_with_detail(
                        MorphologyErrorKind::ExpectedWord,
                        after_marker,
                        after_marker,
                        quote_context,
                        Some(new!(MorphologyErrorDetail::ExpectedWord {
                            expected: ExpectedWordDetailKind::QuoteTarget,
                        })),
                    )
                } else {
                    error_with_fallback_context(error, quote_context)
                });
            }
        };
        let Some(marker) = into_bare_word(marker_word_with_modifiers) else {
            return Err(self.invalid_span(
                MorphologyErrorKind::InvalidQuoteMarker,
                after_marker,
                after_marker,
                quote_context,
            ));
        };
        match marker.cmavo() {
            Some(Cmavo::Zo) => Ok(vec![WordLike::zo_quote(marker, word)]),
            Some(Cmavo::Mahoi) => Ok(vec![WordLike::mahoi_quote(marker, word)]),
            _ => Err(self.invalid_span(
                MorphologyErrorKind::InvalidQuoteMarker,
                after_marker,
                after_marker,
                quote_context,
            )),
        }
    }

    /// Read one `zoi` or `la'o` quote.
    ///
    /// `find_zoi_close` finds the closing delimiter first. That search is the
    /// same as before the quote-edge rule of #1132. Then the edge rule below
    /// finds the quote text between the two delimiter words.
    ///
    /// One word break ends the delimiter word in the current mode.
    /// The delimiter eats that one break on the side that faces the quote.
    /// Whitespace on the quote side of the break stays outside the quote.
    /// When the delimiters share one break, the quote is empty.
    /// When only whitespace stands between the delimiters, the quote is empty.
    /// A permissive boundary is a word break only in permissive mode.
    /// When no word break stands on the quote side of the word, nothing is eaten.
    /// The payload then meets the word. A comma is not a word break.
    /// When a comma has no word break beyond it, the comma stays in the payload.
    #[requires(true)]
    #[ensures(ret.as_ref().map_or(true, |words| zoi_quote_span_is_ordered(&self.chars(), words)))]
    #[bityzba::expensive_ensures(ret.as_ref().map_or(true, |words| {
        let chars = &self.chars();
        let permissive = self.boundary_mode.is_permissive();
        (|| {
            if !zoi_quote_span_is_ordered(chars, words) {
                return false;
            }
            let Some((open_end, quote_start, quote_end, close_start)) =
                zoi_quote_span_indexes(chars, words)
            else {
                return false;
            };
            // With no word break, the edge stays on the word.
            let opening = zoi_quote_edge(chars, open_end, true, permissive);
            if quote_start != opening.quote_bound
                || (opening.separator.is_none() && opening.quote_bound != open_end)
            {
                return false;
            }
            if close_start <= quote_start {
                return quote_end == quote_start;
            }
            let closing = zoi_quote_edge(chars, close_start, false, permissive);
            let closing_bound = if closing.separator.is_none() {
                if closing.quote_bound != close_start {
                    return false;
                }
                close_start
            } else {
                closing.quote_bound
            };
            quote_end == closing_bound.max(quote_start).min(close_start)
        })()
    }))]
    fn zoi_quote(
        &mut self,
        zoi_word_with_modifiers: WordLike,
    ) -> Result<Vec<WordLike>, MorphologyError> {
        let after_marker = self.index;
        self.skip_separators();
        let quote_context = word_like_context(
            &zoi_word_with_modifiers,
            MorphologyContextKind::DelimitedNonLojbanQuote,
        );
        let opening_word_with_modifiers = match self.next_plain_word() {
            Ok(opening_word_with_modifiers) => opening_word_with_modifiers,
            Err(error) if is_expected_word_error(&error) => {
                self.tag_attempt_marker(&zoi_word_with_modifiers, LexicalAttemptQuote::None);
                return Err(self.invalid_span_with_detail(
                    MorphologyErrorKind::InvalidZoiDelimiter,
                    after_marker,
                    after_marker,
                    quote_context,
                    Some(new!(MorphologyErrorDetail::InvalidZoiDelimiter {
                        reason: ZoiDelimiterDetailKind::Missing,
                    })),
                ));
            }
            Err(error) => {
                self.tag_attempt_marker(&zoi_word_with_modifiers, LexicalAttemptQuote::None);
                return Err(error_with_fallback_context(error, quote_context));
            }
        };
        if zoi_word_with_modifiers.bare_word().is_none() {
            return Err(self.invalid_span(
                MorphologyErrorKind::InvalidQuoteMarker,
                after_marker,
                after_marker,
                quote_context,
            ));
        }
        let delimiter_context = word_like_context(
            &opening_word_with_modifiers,
            MorphologyContextKind::DelimitedNonLojbanQuote,
        );
        let opening_delimiter = into_bare_word(opening_word_with_modifiers).ok_or_else(|| {
            self.invalid_span_with_detail(
                MorphologyErrorKind::InvalidZoiDelimiter,
                after_marker,
                self.index,
                delimiter_context,
                Some(new!(MorphologyErrorDetail::InvalidZoiDelimiter {
                    reason: ZoiDelimiterDetailKind::NotSingleWord,
                })),
            )
        })?;
        if opening_delimiter.is_hesitation() {
            self.retain_opening_delimiter(
                &zoi_word_with_modifiers,
                &opening_delimiter,
                opening_delimiter.span().char_end,
            );
            return Err(self.invalid_span_with_detail(
                MorphologyErrorKind::InvalidZoiDelimiter,
                opening_delimiter.span().char_start,
                opening_delimiter.span().char_end,
                self.context(
                    MorphologyContextKind::DelimitedNonLojbanQuote,
                    after_marker,
                    self.index,
                ),
                Some(new!(MorphologyErrorDetail::InvalidZoiDelimiter {
                    reason: ZoiDelimiterDetailKind::YWord,
                })),
            ));
        }
        let after_open = opening_delimiter.span().char_end;
        let open_edge = zoi_quote_edge(
            &self.chars(),
            after_open,
            true,
            self.boundary_mode.is_permissive(),
        );
        let quoted_start = open_edge.quote_bound;
        let Some(closing_preview) = self
            .find_zoi_close(&opening_delimiter, after_open)
            .into_data()
            .closer
        else {
            // A cancelled trial reads no word. The quote can still have a closer.
            if self.options.cancellation.is_cancelled_exit() {
                return Err(MorphologyError::Interrupted);
            }
            self.retain_opening_delimiter(
                &zoi_word_with_modifiers,
                &opening_delimiter,
                quoted_start,
            );
            return Err(MorphologyError::UnterminatedZoiQuote {
                char_offset: quoted_start,
                delimiter: opening_delimiter.phonemes().into_string(),
                context: self.context(
                    MorphologyContextKind::DelimitedNonLojbanQuote,
                    after_marker,
                    quoted_start,
                ),
            });
        };
        // The closer starts after the opening edge, because the opening edge
        // holds only commas, one word break and whitespace, and a closer trial
        // skips or rejects those characters. When the delimiters share one
        // break, the closing edge reaches back past `quoted_start`.
        let close_start = closing_preview.span().char_start;
        let close_edge = zoi_quote_edge(
            &self.chars(),
            close_start,
            false,
            self.boundary_mode.is_permissive(),
        );
        let quoted_end = close_edge.quote_bound.max(quoted_start);
        // An eaten permissive boundary is skipped text, so the advice counts
        // it, as `skip_separators` does. The closing edge always meets a
        // separator, because every candidate follows one, so in practice only
        // the opening edge can add a position here.
        for separator in [open_edge.separator, close_edge.separator]
            .into_iter()
            .flatten()
        {
            self.mark_permissive_ignorable(separator);
        }
        self.index = close_start;
        let closing = self.next_plain_word()?;
        let zoi =
            into_bare_word(zoi_word_with_modifiers).expect("ZOI marker was checked as a bare word");
        let closing_delimiter = into_bare_word(closing).unwrap_or(closing_preview);
        Ok(vec![WordLike::zoi_quote(
            zoi,
            opening_delimiter,
            self.verbatim(quoted_start, quoted_end)?,
            closing_delimiter,
        )])
    }

    #[requires(true)]
    #[ensures(true)]
    fn single_word_quote(
        &mut self,
        marker_word_with_modifiers: WordLike,
    ) -> Result<Vec<WordLike>, MorphologyError> {
        self.skip_separators();
        let start = self.index;
        let end = self.candidate_end(start);
        if start == end {
            self.note_lexical_attempt(start, end, true);
            self.tag_attempt_marker(
                &marker_word_with_modifiers,
                LexicalAttemptQuote::ForeignWord,
            );
            return Err(self.invalid_span(
                MorphologyErrorKind::ExpectedWord,
                start,
                start,
                word_like_context(
                    &marker_word_with_modifiers,
                    MorphologyContextKind::DelimitedWordQuote,
                ),
            ));
        }
        self.index = end;
        let marker_context = word_like_context(
            &marker_word_with_modifiers,
            MorphologyContextKind::DelimitedWordQuote,
        );
        let marker = into_bare_word(marker_word_with_modifiers).ok_or_else(|| {
            self.invalid_span(
                MorphologyErrorKind::InvalidQuoteMarker,
                start,
                start,
                marker_context,
            )
        })?;
        Ok(vec![WordLike::single_word_quote(
            marker,
            self.verbatim(start, end)?,
        )])
    }

    #[requires(word.is_selmaho(Selmaho::Lohai) || word.is_cmavo(Cmavo::Lehai))]
    #[requires(self.ignored_probe.is_none())]
    #[ensures(self.ignored_probe.is_none())]
    #[ensures(ret.quote_marker_cmavo().or(ret.cmavo()) == old(word.cmavo()))]
    #[ensures(ret.quote_marker_cmavo().is_some() || ret.is_selmaho(Selmaho::Lohai))]
    #[ensures(ret.quote_marker_cmavo().is_some() || self.noise_word_count() == old(self.noise_word_count()))]
    fn replacement_quote_or_marker(&mut self, word: WordLike) -> WordLike {
        let marker = into_bare_word(word).expect("a replacement marker is a raw word");
        if marker.is_cmavo(Cmavo::Lehai) {
            return WordLike::replacement_quote(Vec::new(), marker);
        }
        let saved_index = self.index;
        let saved_warnings = self.warnings.len();
        let saved_span_count = self.source_span_count();
        let saved_noise_count = self.noise_word_count();
        let saved_attempt = self.pending_attempt.take();
        self.ignored_probe = Some(Vec::new());
        let quote = self.read_replacement_quote(&marker);
        let ignored = self.ignored_probe.take().expect("replacement read journal");
        if let Some(quote) = quote {
            self.pending_attempt = None;
            return quote;
        }
        self.pending_attempt = saved_attempt;
        self.index = saved_index;
        self.warnings.truncate(saved_warnings);
        if let Some(spans) = self.source_spans.as_mut() {
            spans.truncate(saved_span_count);
        }
        if let Some(words) = self.noise_words.as_mut() {
            words.truncate(saved_noise_count);
        }
        for index in ignored {
            self.ignored_character_flags[index] = false;
        }
        WordLike::bare(marker)
    }

    #[requires(marker.is_selmaho(Selmaho::Lohai))]
    #[requires(self.ignored_probe.is_some())]
    #[ensures(ret.as_ref().is_none_or(|word| matches!(word.as_data(), data!(WordLike::ReplacementQuote { .. }))))]
    fn read_replacement_quote(&mut self, marker: &Word) -> Option<WordLike> {
        let mut runs = Vec::new();
        let mut marker = marker.clone();
        let mut words = Vec::new();
        loop {
            self.skip_magic_noise(true).ok()?;
            if self.index == self.chars().len() {
                return None;
            }
            if self.peek_char().is_some_and(|value| value.is_ascii_digit()) {
                let end = self.candidate_end(self.index);
                if self.is_digit_sequence_candidate(self.index, end) {
                    words.extend(self.digit_sequence().ok()?.into_iter().map(|word| {
                        new!(ReplacementQuoteWord {
                            word: WordLike::bare(word)
                        })
                    }));
                    continue;
                }
            }
            let word = into_bare_word(self.next_plain_word().ok()?)?;
            if word.is_cmavo(Cmavo::Lehai) {
                runs.push(new!(ReplacementQuoteRun { marker, words }));
                return Some(WordLike::replacement_quote(runs, word));
            }
            if word.is_selmaho(Selmaho::Lohai) {
                if !runs.is_empty() {
                    return None;
                }
                runs.push(new!(ReplacementQuoteRun { marker, words }));
                marker = word;
                words = Vec::new();
            } else if word.is_hesitation() {
                let data!(ValsiUnit::YLetterWord { word, .. }) =
                    self.read_y_or_letter(word).ok()?.into_data()
                else {
                    return None;
                };
                words.push(new!(ReplacementQuoteWord { word }));
            } else {
                words.push(new!(ReplacementQuoteWord {
                    word: WordLike::bare(word)
                }));
            }
        }
    }

    #[requires(self.ignored_probe.is_none())]
    #[ensures(self.ignored_probe.is_none())]
    #[ensures(self.index == old(self.index))]
    #[ensures(self.warnings.len() == old(self.warnings.len()))]
    #[bityzba::expensive_ensures(self.warnings == old(self.warnings.clone()))]
    #[bityzba::expensive_ensures(self.ignored_character_flags == old(self.ignored_character_flags.clone()))]
    fn next_word_is_constructor(&mut self) -> bool {
        let index = self.index;
        let warnings = self.warnings.len();
        let source_span_count = self.source_span_count();
        let saved_attempt = self.pending_attempt.take();
        self.ignored_probe = Some(Vec::new());
        let result = self.skip_magic_noise(true).is_ok()
            && self
                .next_plain_word()
                .ok()
                .is_some_and(|word| word.is_one_of_cmavo(&[Cmavo::Bu, Cmavo::Zei]));
        self.pending_attempt = saved_attempt;
        self.index = index;
        self.warnings.truncate(warnings);
        if let Some(spans) = self.source_spans.as_mut() {
            spans.truncate(source_span_count);
        }
        for position in self.ignored_probe.take().expect("constructor read journal") {
            self.ignored_character_flags[position] = false;
        }
        result
    }

    #[requires(true)]
    #[ensures(true)]
    fn lohu_quote(
        &mut self,
        lohu_word_with_modifiers: WordLike,
    ) -> Result<Vec<WordLike>, MorphologyError> {
        let lohu_context = word_like_context(
            &lohu_word_with_modifiers,
            MorphologyContextKind::QuotedWords,
        );
        let lohu = into_bare_word(lohu_word_with_modifiers).ok_or_else(|| {
            self.invalid_span(
                MorphologyErrorKind::InvalidQuoteMarker,
                self.index,
                self.index,
                lohu_context,
            )
        })?;
        let mut quoted_words = Vec::new();
        loop {
            self.skip_separators();
            if self.index == self.chars().len() {
                let mut words = vec![WordLike::bare(lohu)];
                words.extend(quoted_words.into_iter().map(WordLike::bare));
                return Ok(words);
            }
            let word = match self.next_plain_word() {
                Ok(word) => word,
                Err(error) if error.is_interrupted() => return Err(error),
                Err(error) => {
                    if self.pending_attempt.is_some() {
                        let mut components = vec![WordLike::bare(lohu)];
                        components.extend(quoted_words.into_iter().map(WordLike::bare));
                        self.attach_attempt_components(
                            components,
                            LexicalAttemptQuote::UnfilteredWords,
                        );
                    }
                    return Err(error);
                }
            };
            if word.cmavo() == Some(Cmavo::Lehu) {
                let lehu_context = word_like_context(&word, MorphologyContextKind::QuotedWords);
                let lehu = into_bare_word(word).ok_or_else(|| {
                    self.invalid_span(
                        MorphologyErrorKind::InvalidQuoteMarker,
                        self.index,
                        self.index,
                        lehu_context,
                    )
                })?;
                return Ok(vec![WordLike::lohu_quote(lohu, quoted_words, lehu)]);
            }
            if let Some(inner) = into_bare_word(word) {
                quoted_words.push(inner);
            }
        }
    }

    #[requires(bu_word_with_modifiers.is_cmavo(Cmavo::Bu))]
    #[ensures(acc.len() == old(acc.len()).max(1))]
    fn handle_bu(&self, acc: &mut Vec<StreamUnit>, bu_word_with_modifiers: WordLike) {
        let (start, end) =
            word_like_char_range(&bu_word_with_modifiers).expect("BU has a source span");
        let bu_context = word_like_context(&bu_word_with_modifiers, MorphologyContextKind::Bu);
        let bu = into_bare_word(bu_word_with_modifiers).expect("BU is a bare word");
        let unit = match acc.pop() {
            Some(StreamUnit::Word(base)) => StreamUnit::Word(WordLike::letter(base, bu)),
            Some(StreamUnit::Fault(fault)) => {
                let fault = fault.into_data();
                StreamUnit::Fault(new!(MagicWordFault {
                    class: SAMatchTag::Cmavo(Cmavo::By),
                    span: self.recovery_source_span(fault.span.char_start, end),
                    error: fault.error,
                }))
            }
            None => StreamUnit::Fault(new!(MagicWordFault {
                class: SAMatchTag::Cmavo(Cmavo::By),
                span: self.recovery_source_span(start, end),
                error: self.invalid_span_with_detail(
                    MorphologyErrorKind::ExpectedWord,
                    start,
                    end,
                    bu_context,
                    Some(new!(MorphologyErrorDetail::ExpectedWord {
                        expected: ExpectedWordDetailKind::BuOperand,
                    })),
                ),
            })),
        };
        acc.push(unit);
    }

    #[requires(true)]
    #[ensures(acc.len() <= old(acc.len()))]
    fn handle_si(&self, acc: &mut Vec<StreamUnit>) {
        drop(pop_previous_word_skipping_y(acc));
    }

    /// The handler changes `acc` only on success, so a failure leaves the
    /// words before the recovery checkpoint as they were.
    #[requires(true)]
    #[ensures(self.index <= self.chars().len())]
    #[ensures(ret.is_ok() || acc.len() == old(acc.len()))]
    #[bityzba::expensive_ensures(ret.is_ok() || *acc == old(acc.clone()))]
    fn handle_sa(&mut self, acc: &mut Vec<StreamUnit>) -> Result<(), MorphologyError> {
        let mut sa_count = NonZeroUsize::MIN;
        loop {
            self.skip_magic_noise(true)?;
            if self.index == self.chars().len() {
                acc.clear();
                return Ok(());
            }
            let replacement = self.next_sa_base_segment()?;
            if matches!(replacement.words.as_slice(), [word] if word.cmavo() == Some(Cmavo::Sa)) {
                sa_count = sa_count
                    .checked_add(1)
                    .expect("SA count fits the source length");
                continue;
            }
            let retained = replacement
                .key
                .and_then(|key| find_nth_matching_word_index(sa_count, key, acc))
                .unwrap_or_default();
            acc.truncate(retained);
            // The next stream step owns construction and its recovery checkpoint.
            // A failed replacement reader cannot restore this erased prefix.
            self.index = replacement.start;
            self.pending = Some(replacement);
            return Ok(());
        }
    }

    #[requires(true)]
    #[ensures(ret.is_err() || self.index <= self.chars().len())]
    fn next_sa_base_segment(&mut self) -> Result<SaReplacement, MorphologyError> {
        self.skip_separators();
        let start = self.index;
        if self.peek_char().is_some_and(|value| value.is_ascii_digit()) {
            let candidate_end = self.candidate_end(self.index);
            if self.is_digit_sequence_candidate(self.index, candidate_end) {
                let words = self
                    .digit_sequence()?
                    .into_iter()
                    .map(WordLike::bare)
                    .collect::<Vec<_>>();
                for word in &words {
                    self.record_word_like_spans(word);
                }
                let key = sa_match_tag(words.first().expect("a digit sequence contains a word"));
                let end = self.index;
                return Ok(new!(SaReplacement {
                    key,
                    words,
                    start,
                    end
                }));
            }
        }
        let word = self.next_plain_word()?;
        self.record_word_like_spans(&word);
        // skip_magic_noise keeps Y here only when BU follows it. The shared
        // Y+BU exception supplies BY before SA chooses the erased span.
        let key = if is_y_word(&word) {
            Some(SAMatchTag::Cmavo(Cmavo::By))
        } else {
            sa_match_tag(&word)
        };
        let end = self.index;
        let words = vec![word];
        Ok(new!(SaReplacement {
            key,
            words,
            start,
            end
        }))
    }

    #[requires(true)]
    #[ensures(acc.len() <= old(acc.len()))]
    fn handle_su(&self, acc: &mut Vec<StreamUnit>) {
        acc.truncate(su_retained_prefix_len(acc));
    }

    /// The handler changes `acc` only on success, so a failure leaves the
    /// words before the recovery checkpoint as they were.
    #[requires(zei_word_with_modifiers.is_cmavo(Cmavo::Zei))]
    #[ensures(self.index <= self.chars().len())]
    #[ensures(ret.is_ok() || acc.len() == old(acc.len()))]
    #[bityzba::expensive_ensures(ret.is_ok() || *acc == old(acc.clone()))]
    fn handle_zei(
        &mut self,
        acc: &mut Vec<StreamUnit>,
        zei_word_with_modifiers: WordLike,
    ) -> Result<(), MorphologyError> {
        self.skip_y_words(None);
        let (start, marker_end) =
            word_like_char_range(&zei_word_with_modifiers).expect("ZEI has a source span");
        let context = word_like_context(&zei_word_with_modifiers, MorphologyContextKind::Zei);
        // Read the next word before the scan of `acc`. A failure then returns
        // before the scan, so the scan runs only on the path that truncates
        // the scanned `y` units, and its cost is amortized. The test
        // `!acc.is_empty()` is the same test as `previous.is_some()` (see the
        // contract of `previous_word_skipping_y_index`). The order of reads
        // from the source does not change, because the scan reads only `acc`.
        let next = self.next_plain_word();
        if next.is_err() {
            self.tag_attempt_marker(&zei_word_with_modifiers, LexicalAttemptQuote::None);
        }
        if !acc.is_empty()
            && let Err(error) = &next
            && !is_expected_word_error(error)
        {
            return Err(error_with_fallback_context(next.unwrap_err(), context));
        }
        let previous = previous_word_skipping_y_index(acc);
        let left = previous.map(|index| {
            acc.truncate(index + 1);
            acc.pop().expect("the previous unit exists")
        });
        let right = next.ok().and_then(into_bare_word);
        if let Some(word) = &right {
            self.record_word_span(word);
        }
        let end = right
            .as_ref()
            .map_or(marker_end, |word| word.span().char_end);
        let error = || {
            self.invalid_span_with_detail(
                MorphologyErrorKind::ExpectedWord,
                start,
                marker_end,
                context.clone(),
                Some(new!(MorphologyErrorDetail::ExpectedWord {
                    expected: ExpectedWordDetailKind::ZeiOperand,
                })),
            )
        };
        let unit = match (left, right) {
            (Some(StreamUnit::Word(left)), Some(right)) => {
                let zei = into_bare_word(zei_word_with_modifiers).expect("ZEI is a bare word");
                StreamUnit::Word(WordLike::zei_lujvo(left, zei, right))
            }
            (Some(StreamUnit::Fault(fault)), _) => {
                let fault = fault.into_data();
                StreamUnit::Fault(new!(MagicWordFault {
                    class: SAMatchTag::Brivla,
                    span: self.recovery_source_span(fault.span.char_start, end),
                    error: fault.error,
                }))
            }
            (left, _) => {
                let unit_start = left.as_ref().map_or(start, |unit| unit.char_range().start);
                StreamUnit::Fault(new!(MagicWordFault {
                    class: SAMatchTag::Brivla,
                    span: self.recovery_source_span(unit_start, end),
                    error: error(),
                }))
            }
        };
        acc.push(unit);
        Ok(())
    }

    /// Find the closing delimiter word of a `zoi` or `la'o` quote.
    ///
    /// This search selects the same closers as main, in strict and in
    /// permissive mode. The quote edges are found after the closer.
    ///
    /// A candidate is the first character after a run of
    /// `segment::is_separator` characters. The search tries the candidates in
    /// order. The first candidate that reads as the delimiter word closes the
    /// quote. A permissive boundary is not a break for this search, and the
    /// closing word is read in strict mode, so permissive mode keeps every
    /// closer of strict mode (#1132). `zoi gy a #gy b gy` and
    /// `zoi gy a gy# b gy` both quote everything up to the last `gy`.
    ///
    /// A trial depends only on where its strict word starts, so each word start
    /// is tried at most once. `ZoiCloseLookahead` holds the shared lookahead.
    ///
    /// `examined` counts three scans: the skip walk to each word start, the
    /// walk of each strict word run, and the window of each trial, which the
    /// word reader walks to find the end of its candidate. The count is linear
    /// in the length of the text after the opening word. It does not count the
    /// other work inside the strict word reader. The `SourceCandidate` and
    /// `WordBoundary` counters include that work. The pause-scan regression
    /// test covers the comma run of #1143.
    #[requires(after_open <= self.chars().len())]
    #[ensures(ret.examined <= 3 * (self.chars().len() - after_open))]
    #[ensures(ret.closer.as_ref().is_none_or(|word| after_open < word.span().char_start && word.span().char_end <= self.chars().len()))]
    fn find_zoi_close(&mut self, opening_delimiter: &Word, after_open: usize) -> ZoiCloseSearch {
        let opening_delimiter_canonical = canonicalize_text(opening_delimiter.phonemes().as_str());
        let mut lookahead = None;
        let mut cursor = after_open;
        while cursor < self.chars().len() {
            let mut saw_break = false;
            while cursor < self.chars().len() && self.is_strict_word_separator_at(cursor) {
                saw_break = true;
                cursor += 1;
            }
            if saw_break
                && cursor < self.chars().len()
                && let Some(closer) =
                    self.zoi_close_trial(&opening_delimiter_canonical, cursor, &mut lookahead)
            {
                return zoi_close_search(Some(closer), lookahead);
            }
            cursor += 1;
        }
        zoi_close_search(None, lookahead)
    }

    /// Try the closer candidate at `candidate`.
    ///
    /// The strict word read skips commas and separators first. So the trial at
    /// `candidate` is the trial at the first character after them, the word
    /// start. When that word start was tried before, that trial failed, and it
    /// is not repeated.
    ///
    /// `lookahead` is replaced by the lookahead for this candidate. Each skip
    /// walk starts after the last one, and each strict word run is walked by
    /// at most one trial, because a candidate follows a separator.
    #[requires(candidate <= self.chars().len())]
    #[requires(lookahead.is_none_or(|previous| previous.skip_from <= candidate))]
    #[ensures(lookahead.is_some_and(|next| next.skip_from <= candidate && candidate <= next.word_start))]
    #[ensures(lookahead.is_some_and(|next| next.examined >= old(lookahead.map_or(0, |previous| previous.examined))))]
    #[ensures(ret.as_ref().is_none_or(|word| lookahead.is_some_and(|next| word.span().char_start == next.word_start)))]
    fn zoi_close_trial(
        &mut self,
        opening_delimiter_canonical: &str,
        candidate: usize,
        lookahead: &mut Option<ZoiCloseLookahead>,
    ) -> Option<Word> {
        count_recognition_work!(Quote, VisitCandidate);
        let previous = *lookahead;
        if let Some(previous) = previous
            && candidate <= previous.word_start
        {
            // The read skips every character in `skip_from..word_start`, so this
            // candidate has the same word start. That trial already ran and failed.
            return None;
        }
        let mut examined = previous.map_or(0, |previous| previous.examined);
        let word_start = zoi_close_word_start(&self.chars(), candidate);
        examined += word_start - candidate;
        let run_end = zoi_close_run_end(&self.chars(), word_start);
        // One walk here, and one walk by the reader to the same end.
        examined += 2 * (run_end - word_start);
        *lookahead = Some(new!(ZoiCloseLookahead {
            skip_from: candidate,
            word_start,
            examined,
        }));
        if word_start < self.chars().len() {
            self.zoi_closing_word_at(opening_delimiter_canonical, word_start)
        } else {
            None
        }
    }

    #[requires(cursor <= self.chars().len())]
    #[ensures(true)]
    fn zoi_closing_word_at(
        &mut self,
        opening_delimiter_canonical: &str,
        cursor: usize,
    ) -> Option<Word> {
        let saved = self.index;
        self.index = cursor;
        let warning_count = self.warnings.len();
        let previous_boundary_mode = self.boundary_mode;
        let saved_attempt = self.pending_attempt.take();
        self.boundary_mode = BoundaryMode::Strict;
        let maybe_word = self.next_plain_word();
        self.boundary_mode = previous_boundary_mode;
        self.pending_attempt = saved_attempt;
        self.warnings.truncate(warning_count);
        self.index = saved;
        if let Ok(word_with_modifiers) = maybe_word
            && let Some(closing_word) = word_with_modifiers.bare_word().cloned()
            && canonical_text_eq(
                closing_word.phonemes().as_str(),
                opening_delimiter_canonical,
            )
        {
            return Some(closing_word);
        }
        None
    }

    #[requires(true)]
    #[ensures(self.noise_words.is_some() || ret == 0)]
    fn noise_word_count(&self) -> usize {
        self.noise_words.as_ref().map_or(0, Vec::len)
    }

    /// Drop a hesitation word that a reader has passed.
    ///
    /// The word leaves the parse. A complete display read keeps it apart from
    /// the parse words, because the view still writes it. Call this only when
    /// the reader moves past the word. A reader that goes back later must also
    /// remove the word from `noise_words`, or the view gets it twice.
    #[requires(is_y_word(&word))]
    #[requires(word.byte_range().is_some_and(|range| range.end <= self.byte_offset(self.index)))]
    #[ensures(self.noise_words.is_some() == old(self.noise_words.is_some()))]
    #[ensures(self.noise_word_count() == old(self.noise_word_count()) + usize::from(self.noise_words.is_some()))]
    fn discard_hesitation(&mut self, word: WordLike) {
        if let Some(words) = self.noise_words.as_mut() {
            words.push(into_bare_word(word).expect("a hesitation is a bare word"));
        }
    }

    /// Skip Y words.
    ///
    /// The display read of a ZEI operand passes `kept`, because the skipped
    /// words stay words of that read. Without `kept`, the words are discarded.
    #[requires(true)]
    #[ensures(self.index <= self.chars().len())]
    fn skip_y_words(&mut self, mut kept: Option<&mut Vec<WordLike>>) {
        loop {
            self.skip_separators();
            let saved = self.index;
            let warning_count = self.warnings.len();
            let saved_attempt = self.pending_attempt.take();
            match self.next_plain_word() {
                Ok(word) if is_y_word(&word) => {
                    self.pending_attempt = saved_attempt;
                    self.record_word_like_spans(&word);
                    match kept.as_deref_mut() {
                        Some(kept) => kept.push(word),
                        None => self.discard_hesitation(word),
                    }
                }
                _ => {
                    self.pending_attempt = saved_attempt;
                    self.index = saved;
                    self.warnings.truncate(warning_count);
                    break;
                }
            }
        }
    }

    /// Read BU immediately after a Y run, with the normal word separators.
    #[requires(self.index <= self.chars().len())]
    #[ensures(ret.as_ref().is_ok_and(|bu| bu.as_ref().is_none_or(|word| word.is_cmavo(Cmavo::Bu))) || ret.is_err())]
    #[ensures(match ret.as_ref() {
        Ok(Some(_)) => self.index > old(self.index),
        _ => self.index == old(self.index),
    })]
    fn read_bu_after_y(&mut self) -> Result<Option<Word>, MorphologyError> {
        let after_y = self.index;
        let warning_count = self.warnings.len();
        let saved_attempt = self.pending_attempt.take();
        let result = match self.next_raw_word() {
            Ok(word) if word.is_cmavo(Cmavo::Bu) => {
                self.pending_attempt = saved_attempt;
                return Ok(Some(word));
            }
            Err(error) if error.is_interrupted() => Err(error),
            _ => Ok(None),
        };
        self.pending_attempt = saved_attempt;
        self.index = after_y;
        self.warnings.truncate(warning_count);
        result
    }

    /// Join Y and BU in the raw reader, before any word operation.
    #[requires(y.is_hesitation() && y.span().byte_len() > 0 && y.span().char_end == self.index && self.index <= self.chars().len())]
    #[ensures(ret.as_ref().is_ok_and(|unit| unit.span().char_end == self.index) || ret.is_err())]
    fn read_y_or_letter(&mut self, y: Word) -> Result<ValsiUnit, MorphologyError> {
        let Some(bu) = self.read_bu_after_y()? else {
            return Ok(ValsiUnit::from_hesitation(y));
        };
        let span = Arc::new(self.source_span(y.span().char_start, bu.span().char_end)?);
        let word = WordLike::letter(WordLike::bare(y), bu);
        Ok(new!(ValsiUnit::YLetterWord { word, span }))
    }

    #[requires(self.index <= self.chars().len())]
    #[ensures(ret.is_err() || self.index <= self.chars().len())]
    fn skip_magic_noise(&mut self, keep_y_before_bu: bool) -> Result<bool, MorphologyError> {
        if self.pending.is_some() {
            return Ok(true);
        }
        loop {
            let before = self.index;
            self.skip_separators();
            let saved = self.index;
            let word_warning_count = self.warnings.len();
            let saved_attempt = self.pending_attempt.take();
            let word = self.next_plain_word();
            self.pending_attempt = saved_attempt;
            match word {
                Ok(word) if is_y_word(&word) => {
                    self.record_word_like_spans(&word);
                    let after_y = self.index;
                    let bu_warning_count = self.warnings.len();
                    let followed_by_bu = self.read_bu_after_y()?.is_some();
                    self.warnings.truncate(bu_warning_count);
                    if keep_y_before_bu && followed_by_bu {
                        // The next read starts at this Y again and joins it
                        // with BU, so it is not discarded.
                        self.index = saved;
                    } else {
                        self.index = after_y;
                        self.discard_hesitation(word);
                    }
                }
                _ => {
                    self.index = saved;
                    self.warnings.truncate(word_warning_count);
                }
            }
            if self.index == before {
                return Ok(true);
            }
        }
    }

    #[requires(true)]
    #[ensures(self.index <= self.chars().len())]
    fn skip_separators(&mut self) {
        while self.index < self.chars().len() && self.is_magic_noise_at(self.index) {
            count_recognition_work!(SourceCandidate, Read);
            self.mark_permissive_ignorable(self.index);
            self.index += 1;
        }
    }

    /// Count a skipped permissive boundary for the ignored-characters advice.
    ///
    /// A speculative read journals the position in `ignored_probe`, so a
    /// failed read can undo the flag.
    #[requires(index < self.chars().len())]
    #[ensures(!self.is_new_permissive_ignorable_at(index) || self.ignored_character_flags[index])]
    fn mark_permissive_ignorable(&mut self, index: usize) {
        if self.is_new_permissive_ignorable_at(index) && !self.ignored_character_flags[index] {
            if let Some(positions) = &mut self.ignored_probe {
                positions.push(index);
            }
            self.ignored_character_flags[index] = true;
        }
    }

    #[requires(!self.warnings.iter().any(|warning| warning.kind == MorphologyWarningKind::IgnoredCharacters))]
    #[bityzba::expensive_ensures(self.warnings.iter().filter(|warning| warning.kind == MorphologyWarningKind::IgnoredCharacters).count() == usize::from(self.ignored_character_flags.iter().any(|ignored| *ignored)))]
    fn push_ignored_characters_advice(&mut self) {
        let Some(first_index) = self
            .ignored_character_flags
            .iter()
            .position(|ignored| *ignored)
        else {
            return;
        };
        let ignored_character_count = self
            .ignored_character_flags
            .iter()
            .filter(|ignored| **ignored)
            .count();
        self.warnings.push(MorphologyWarning::ignored_characters(
            first_index,
            first_index + 1,
            self.slice(first_index, first_index + 1).to_owned(),
            ignored_character_count,
        ));
    }

    #[requires(start <= self.chars().len())]
    #[ensures(ret >= start && ret <= self.chars().len())]
    fn candidate_end(&self, start: usize) -> usize {
        self.source_index
            .candidate_end(SourcePosition(start), self.boundary_mode)
            .0
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(ret >= start && ret <= end)]
    fn trim_trailing_commas(&self, start: usize, end: usize) -> usize {
        self.source_index
            .trim_commas(SourcePosition(start), SourcePosition(end))
            .0
    }

    #[requires(start < end && end <= self.chars().len())]
    #[ensures(ret.is_none_or(|(index, _)| index >= start && index < end))]
    fn first_invalid_word_char(&self, start: usize, end: usize) -> Option<(usize, char)> {
        let error = self.normalized_candidate(start, end).err()?;
        Some((start + error.source_index, error.source_value))
    }

    #[requires(start < end && end <= self.chars().len())]
    #[ensures(ret.as_ref().is_none_or(|candidate| candidate.source_char_count == end - start))]
    fn checked_normalized_candidate(
        &self,
        start: usize,
        end: usize,
    ) -> Option<NormalizedCandidate> {
        self.normalized_candidate(start, end).ok()
    }

    /// The conversion of `start..end`.
    ///
    /// The source index keeps one whole conversion for each end and mode. A
    /// later start inside it gets a view of that conversion instead of a new
    /// conversion. A start before it, a start inside a unit that needs its
    /// own conversion, and a slice whose conversion fails convert the slice
    /// itself. A successful conversion that starts before the kept one
    /// replaces it.
    #[requires(start < end && end <= self.chars().len())]
    #[ensures(ret.as_ref().is_ok_and(|candidate| candidate.source_char_count == end - start) || ret.is_err())]
    #[bityzba::expensive_ensures(crate::segment::reference_checks::compare(|| {
        let fresh = crate::segment::normalize_source_chars_checked(
            self.slice(start, end).chars().enumerate(),
            self.options,
        )
        .map(|chars| NormalizedCandidate::from_normalized_source_chars(end - start, chars));
        match (&ret, &fresh) {
            (Ok(view), Ok(fresh)) => view.reads_as(fresh),
            (Err(left), Err(right)) => left == right,
            _ => false,
        }
    }), "a view reads as a new conversion of its slice")]
    fn normalized_candidate(
        &self,
        start: usize,
        end: usize,
    ) -> Result<NormalizedCandidate, crate::segment::NormalizationError> {
        let query = new!(SourceQuery {
            start: SourcePosition(start),
            end: SourcePosition(end),
            mode: self.boundary_mode,
        });
        self.source_index.candidate(query, || {
            if let Some(whole) = self.source_index.whole_conversion(query)
                && let Some(view) = whole
                    .suffix_view(start - (end - whole.source_char_count), |head| {
                        self.head_has_no_letters(start, start + head.len())
                    })
            {
                return Ok(view);
            }
            let normalized = crate::segment::normalize_source_chars_checked(
                self.slice(start, end).chars().enumerate().inspect(|_| {
                    count_recognition_work!(SourceCandidate, Read);
                }),
                self.options,
            )?;
            let whole = NormalizedCandidate::from_normalized_source_chars(end - start, normalized);
            self.source_index.record_whole_conversion(query, &whole);
            Ok(whole)
        })
    }

    /// Whether the source characters `start..end` convert without an error
    /// and give no letter. A view can then start at `end` for a word that
    /// starts at `start`.
    #[requires(start < end && end <= self.chars().len())]
    #[ensures(true)]
    fn head_has_no_letters(&self, start: usize, end: usize) -> bool {
        crate::segment::normalize_source_chars_checked(
            self.slice(start, end).chars().enumerate().inspect(|_| {
                count_recognition_work!(SourceCandidate, Read);
            }),
            self.options,
        )
        .is_ok_and(|letters| letters.is_empty())
    }

    /// Whether a cmavo from `from` to `to` can end at the source position
    /// `prefix_end`. `start` is the source position of the candidate, the
    /// frame of every boundary of `normalized`.
    #[requires(start + to.relative_end() == prefix_end && from.relative_end() <= to.relative_end())]
    #[requires(prefix_end <= candidate_end && candidate_end <= self.chars().len())]
    #[ensures(true)]
    fn cmavo_boundary_ok(
        &self,
        start: usize,
        from: UnitBoundary,
        prefix_end: usize,
        to: UnitBoundary,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> bool {
        if self.pause_at(prefix_end) {
            return true;
        }
        if normalized.repeats_diphthong_semivowel(from, to) {
            return false;
        }
        let pause_required = self.starts_with_pause_required_nucleus_at(prefix_end);
        if pause_required
            && !self.indicator_cmavo_boundary_ok(
                from,
                to,
                start,
                prefix_end,
                candidate_end,
                normalized,
            )
        {
            return false;
        }
        self.lojban_word_starts_at(prefix_end)
    }

    #[requires(start <= prefix_end && prefix_end <= candidate_end && candidate_end <= self.chars().len())]
    #[ensures(true)]
    fn indicator_cmavo_boundary_ok(
        &self,
        from: UnitBoundary,
        to: UnitBoundary,
        start: usize,
        prefix_end: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> bool {
        let prefix = &normalized.stripped_chars()[from.stripped_end()..to.stripped_end()];
        prefix.len() <= indicator_word_max_length()
            && is_indicator_cmavo_text(&prefix.iter().collect::<String>())
            && self.camxes_non_nucleus_word_start_at(start, prefix_end, candidate_end, normalized)
            && self.indicator_cmavo_starts_at(start, prefix_end, candidate_end, normalized)
    }

    /// `start` is the source position of the candidate, the frame of every
    /// boundary of `normalized`. A position inside a unit starts no word.
    #[requires(start <= index && index <= candidate_end && candidate_end <= self.chars().len())]
    #[ensures(true)]
    fn camxes_non_nucleus_word_start_at(
        &self,
        start: usize,
        index: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> bool {
        let index = self.skip_commas_index(index);
        if index >= candidate_end || self.is_word_separator_at(index) {
            return false;
        }
        normalized.boundary_at(index - start).is_some_and(|from| {
            self.with_shared_cache(start, normalized, |offset, cache| {
                let nuclei = cache.nuclei();
                !nuclei.starts(offset + from.stripped_end())
            })
        })
    }

    /// Whether an indicator cmavo starts at `index` and ends at a boundary.
    /// `start` is the source position of the candidate, the frame of every
    /// boundary of `normalized`.
    #[requires(start <= index && index <= candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(true)]
    #[bityzba::expensive_ensures(crate::segment::reference_checks::compare(|| {
        let reference = normalized.boundary_at(index - start).is_some_and(|from| {
            index < candidate_end
                && self.every_indicator_cmavo_end(start, from, candidate_end, normalized)
        });
        self.options.cancellation.is_cancelled_uninstrumented() || ret == reference
    }), "the answer is the walk over every boundary")]
    fn indicator_cmavo_starts_at(
        &self,
        start: usize,
        index: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> bool {
        if index >= candidate_end {
            return false;
        }
        let Some(from) = normalized.boundary_at(index - start) else {
            return false;
        };
        let key = IndicatorQuery {
            at: SourcePosition(index),
            shared_stripped_offset: normalized.shared_stripped_start() + from.stripped_end(),
        };
        {
            let regions = self.word_regions.borrow();
            let region = regions.last().expect("word region");
            if let Some(answer) = region.indicators.borrow().get(&key).copied() {
                return answer;
            }
        }
        count_recognition_work!(IndicatorBoundary, Evaluate);
        // The canonical length of a form grows with its end, so the forms
        // after the first long one are long too.
        let answer = self
            .cmavo_word_ends(start, candidate_end, normalized, from)
            .take_while(|(_, found)| found.canonical_len <= indicator_word_max_length())
            .any(|(to, _)| {
                self.indicator_cmavo_ends_at(start, from, to, candidate_end, normalized)
            });
        if !self.options.cancellation.is_cancelled_exit() {
            let regions = self.word_regions.borrow();
            let region = regions.last().expect("word region");
            region.indicators.borrow_mut().insert(key, answer);
        }
        answer
    }

    /// The answer of `indicator_cmavo_starts_at` at every boundary after
    /// `from`, without the memo. The contracts compare with it.
    #[requires(start <= candidate_end && candidate_end <= self.chars().len())]
    #[ensures(true)]
    fn every_indicator_cmavo_end(
        &self,
        start: usize,
        from: UnitBoundary,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> bool {
        normalized.boundaries_after(from).any(|to| {
            self.with_stripped_cmavo(start, normalized, from, to, |witness| {
                crate::canonical_text_chars(&witness.render()).count()
                    <= indicator_word_max_length()
            })
            .unwrap_or(false)
                && self.indicator_cmavo_ends_at(start, from, to, candidate_end, normalized)
        })
    }

    /// Whether the cmavo form from `from` to `to`, which is short enough, is
    /// an indicator and ends at a boundary that a cmavo can end at.
    #[requires(start <= candidate_end && candidate_end <= self.chars().len())]
    #[ensures(true)]
    fn indicator_cmavo_ends_at(
        &self,
        start: usize,
        from: UnitBoundary,
        to: UnitBoundary,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> bool {
        count_recognition_work!(IndicatorBoundary, VisitCandidate);
        self.with_stripped_cmavo(start, normalized, from, to, |witness| {
            is_indicator_cmavo_text(&witness.render())
        })
        .unwrap_or(false)
            && self.cmavo_boundary_ok(
                start,
                from,
                start + to.relative_end(),
                to,
                candidate_end,
                normalized,
            )
    }

    /// P, the end of the run without its trailing commas, from `start`.
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[ensures(ret <= candidate_end - start)]
    fn trimmed_relative_end(&self, start: usize, candidate_end: usize) -> usize {
        self.trim_trailing_commas(start, candidate_end) - start
    }

    /// The only boundary where a cmevla can end: P, the end of the run
    /// without its trailing commas. A cmevla needs a pause after it, and
    /// only the boundaries at or after P have one (claim A0 of #1253). A
    /// boundary after P ends after a comma, and a cmevla cannot end there
    /// (claim A1).
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(ret.is_none_or(|boundary| boundary.relative_end() > 0))]
    fn cmevla_word_end(
        &self,
        start: usize,
        candidate_end: usize,
        normalized: &NormalizedCandidate,
    ) -> Option<UnitBoundary> {
        let trimmed = self.trimmed_relative_end(start, candidate_end);
        (trimmed > 0)
            .then(|| normalized.boundary_at(trimmed))
            .flatten()
    }

    /// The boundaries where a brivla from `start` can end, in source order,
    /// each with the stress status of the letters before it.
    ///
    /// These are the groups of the ends in the list of
    /// `penultimate_stress_ends`, with status Penultimate. Claims K0, K and
    /// K2 of #1253 show that no other end with a mark before it passes. If the
    /// run has no mark, every status is Unmarked (claim S2), and only an end
    /// with a pause after it passes (claim A2). So the groups at the end of
    /// the run are the only other ones to visit.
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(true)]
    fn brivla_word_ends<'s>(
        &'s self,
        start: usize,
        candidate_end: usize,
        normalized: &'s NormalizedCandidate,
    ) -> impl Iterator<Item = (UnitBoundary, ExplicitStress)> + 's {
        let len = normalized.stripped_chars().len();
        let trimmed = self.trimmed_relative_end(start, candidate_end);
        let (offset, ends, unmarked) =
            self.with_shared_cache(start, normalized, |offset, cache| {
                (
                    offset,
                    cache.penultimate_stress_ends(offset),
                    !cache.ranges().has_stress(offset, offset + len),
                )
            });
        ends.into_ends()
            .map(move |end| (end - offset, ExplicitStress::Penultimate))
            .chain((unmarked && len > 0).then_some((len, ExplicitStress::Unmarked)))
            .flat_map(move |(stripped_end, stress)| {
                normalized
                    .word_end_group(stripped_end, trimmed)
                    .into_iter()
                    .flatten()
                    .map(move |boundary| (boundary, stress))
            })
    }

    /// The boundaries where a cmavo form from `from` ends, in source order,
    /// with the form end that each one reads. The cursor of the form ends
    /// reads one memoized chain step at a time, and the loops stop at their
    /// first accepted end.
    #[requires(from.relative_end() <= normalized.source_char_count)]
    #[requires(start < candidate_end && candidate_end <= self.chars().len())]
    #[requires(normalized.source_char_count == candidate_end - start)]
    #[ensures(true)]
    fn cmavo_word_ends<'s>(
        &'s self,
        start: usize,
        candidate_end: usize,
        normalized: &'s NormalizedCandidate,
        from: UnitBoundary,
    ) -> impl Iterator<Item = (UnitBoundary, crate::segment::cmavo_tail::FormEnd)> + 's {
        let trimmed = self.trimmed_relative_end(start, candidate_end);
        let (offset, mut cursor) = self.with_shared_cache(start, normalized, |offset, cache| {
            let form_start = offset + from.stripped_end();
            let limit = cache.char_count();
            (
                offset,
                (form_start < limit).then(|| {
                    crate::segment::cmavo_tail::FormEndCursor::new(cache, form_start, limit)
                }),
            )
        });
        std::iter::from_fn(move || {
            let (found, next) =
                self.with_shared_cache(start, normalized, |_, cache| cursor?.next(cache))?;
            cursor = Some(next);
            Some(found)
        })
        .flat_map(move |found| {
            normalized
                .word_end_group(found.end - offset, trimmed)
                .into_iter()
                .flatten()
                .map(move |boundary| (boundary, found))
        })
    }

    /// Every boundary after `from` where a cmavo form from `from` ends. The
    /// contracts compare the loops with a walk over these.
    #[requires(from.relative_end() <= normalized.source_char_count)]
    #[ensures(true)]
    fn every_cmavo_word_end<'s>(
        &'s self,
        start: usize,
        normalized: &'s NormalizedCandidate,
        from: UnitBoundary,
    ) -> impl Iterator<Item = UnitBoundary> + 's {
        // The cluster after a stressed final nucleus can start in the next
        // word, so the form reads to the end of the letters.
        normalized.boundaries_after(from).filter(move |to| {
            self.with_stripped_cmavo(start, normalized, from, *to, |_| ())
                .is_some()
        })
    }

    #[requires(index <= self.chars().len())]
    #[ensures(true)]
    fn post_word_at(&self, index: usize) -> bool {
        self.pause_at(index)
            || (!self.starts_with_pause_required_nucleus_at(index)
                && self.lojban_word_starts_at(index))
    }

    /// One acquire load for a scan. A reference walk reads the flag without
    /// stage, counting, or trip instrumentation.
    #[requires(true)]
    #[ensures(true)]
    fn scan_is_cancelled(&self) -> bool {
        #[cfg(feature = "expensive_contracts")]
        if crate::segment::reference_checks::checking() {
            return self.options.cancellation.is_cancelled_uninstrumented();
        }
        self.options.cancellation.is_cancelled()
    }

    #[requires(index <= self.chars().len())]
    #[ensures(true)]
    fn pause_at(&self, index: usize) -> bool {
        let index = self.skip_commas_index(index);
        index == self.chars().len() || self.is_word_separator_at(index)
    }

    #[requires(index <= self.chars().len())]
    #[ensures(true)]
    fn starts_with_pause_required_nucleus_at(&self, index: usize) -> bool {
        let index = self.skip_commas_index(index);
        if index >= self.chars().len() || self.is_word_separator_at(index) {
            return false;
        }
        let mut memo = self.pause_required_nuclei[usize::from(self.boundary_mode.is_permissive())]
            .borrow_mut();
        *memo.entry(SourcePosition(index)).or_insert_with(|| {
            let end = self.candidate_end(index);
            self.checked_normalized_candidate(index, end)
                .is_some_and(|normalized| normalized.starts_with_nucleus())
        })
    }

    #[requires(index <= self.chars().len())]
    #[ensures(true)]
    fn lojban_word_starts_at(&self, index: usize) -> bool {
        let recognize = || {
            if self.scan_is_cancelled() {
                return false;
            }
            let Some((index, candidate_end, normalized)) = self.normalized_word_start(index) else {
                return false;
            };
            self.streaming_word_candidate(index, candidate_end, &normalized)
                .is_some()
        };
        // One unspaced cmavo chain keeps this call on the stack once per word.
        // Grow the native stack when less than 64 KiB remains. wasm32 has no
        // auxiliary stack, so the same call stays on the host stack.
        #[cfg(not(target_arch = "wasm32"))]
        {
            return stacker::maybe_grow(64 * 1024, 1024 * 1024, recognize);
        }
        #[cfg(target_arch = "wasm32")]
        {
            recognize()
        }
    }

    /// Normalize one candidate, then return.
    ///
    /// A cmavo boundary calls `lojban_word_starts_at` on the next word, and
    /// that call stays on the stack until the rest of the chain resolves.
    /// One chain of `lo` is one frame per word. The normalizer frame is about
    /// 10 KB. This function owns that frame and returns before the next word
    /// is recognized, so the frame does not stay on the chain. wasm32 keeps
    /// the chain on the host stack. A native target grows the stack in
    /// `lojban_word_starts_at`.
    #[inline(never)]
    #[requires(index <= self.chars().len())]
    #[ensures(ret.as_ref().is_none_or(|(word_index, candidate_end, candidate)| {
        *word_index >= index
            && *word_index < *candidate_end
            && *candidate_end <= self.chars().len()
            && candidate.source_char_count == *candidate_end - *word_index
    }))]
    fn normalized_word_start(&self, index: usize) -> Option<(usize, usize, NormalizedCandidate)> {
        let index = self.skip_commas_index(index);
        if index >= self.chars().len() || self.is_word_separator_at(index) {
            return None;
        }
        let candidate_end = self.candidate_end(index);
        let normalized = self.checked_normalized_candidate(index, candidate_end)?;
        Some((index, candidate_end, normalized))
    }

    #[requires(index <= self.chars().len())]
    #[ensures(ret >= index && ret <= self.chars().len())]
    fn skip_commas_index(&self, index: usize) -> usize {
        count_recognition_work!(SourceCandidate, Read);
        self.chars()
            .get(index)
            .map_or(self.chars().len(), |source| source.after_commas)
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[requires(!phonemes.is_empty())]
    #[ensures(true)]
    fn build_word(
        &mut self,
        start: usize,
        end: usize,
        kind: WordKind,
        phonemes: String,
    ) -> Result<Word, MorphologyError> {
        self.build_word_with_candidate(start, end, kind, phonemes, None)
    }

    #[requires(start <= end && end <= self.chars().len() && !phonemes.is_empty())]
    #[ensures(true)]
    fn build_word_with_candidate(
        &mut self,
        start: usize,
        end: usize,
        kind: WordKind,
        phonemes: String,
        candidate: Option<&NormalizedCandidate>,
    ) -> Result<Word, MorphologyError> {
        let mut normalized = self.normalized_source_chars(start, end);
        let marks = crate::segment::read_breves(
            &mut normalized,
            candidate.and_then(|c| c.shared_marks(end - start)),
        );
        if let Some(mark) = marks.iter().find(|m| m.failed()) {
            let range = &mark.source;
            return Err(self.invalid_span_with_detail(
                MorphologyErrorKind::BreveNotGlide,
                range.source_start,
                range.source_end,
                self.context(word_context_kind(kind), start, end),
                crate::phonotactic_error_detail(MorphologyErrorKind::BreveNotGlide),
            ));
        }
        let span = self.source_span(start, end)?;
        let phonemes = Phonemes::from_canonical(phonemes).map_err(|_| {
            self.invalid_span(
                MorphologyErrorKind::UnrecognizedWord,
                start,
                end,
                self.context(word_context_kind(kind), start, end),
            )
        })?;
        let word = if kind == WordKind::Lujvo {
            let spelling = self.emission_spelling(start, end, &normalized);
            let parts = crate::segment::lujvo_parts_with_cache(&spelling, phonemes.as_str())
                .ok_or_else(|| {
                    let detail = crate::segment::invalid_lujvo_error_detail(&spelling);
                    self.invalid_span_with_detail(
                        lujvo_detail_kind(detail.as_ref()),
                        start,
                        end,
                        self.context(MorphologyContextKind::Lujvo, start, end),
                        detail,
                    )
                })?;
            Word::lujvo(parts, span)
        } else {
            Word::from_kind(kind, phonemes, span)
        };
        self.warn_word_morphology(start, end, kind, &normalized, &marks);
        Ok(word)
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(true)]
    fn normalized_source_chars(
        &self,
        start: usize,
        end: usize,
    ) -> Vec<crate::segment::NormalizedSourceChar> {
        crate::segment::normalize_source_chars(
            self.chars()[start..end]
                .iter()
                .inspect(|_| {
                    count_recognition_work!(SourceCandidate, Read);
                })
                .enumerate()
                .map(|(offset, source_char)| (start + offset, source_char.value)),
            self.options,
        )
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(true)]
    fn warn_word_morphology(
        &mut self,
        start: usize,
        end: usize,
        kind: WordKind,
        normalized: &[crate::segment::NormalizedSourceChar],
        marks: &[crate::segment::Breve],
    ) {
        for (warning_kind, range) in crate::segment::word_warnings(normalized, marks) {
            self.warnings.push(MorphologyWarning::new(
                warning_kind,
                range.start,
                range.end,
                self.slice(range.start, range.end).to_owned(),
                self.context(word_context_kind(kind), start, end),
            ));
        }
    }

    #[requires(index < self.chars().len())]
    #[ensures(true)]
    fn is_digit_sequence_point_at(&self, index: usize) -> bool {
        let chars = &self.chars();
        crate::is_digit_sequence_point(
            index.checked_sub(1).map(|previous| chars[previous].value),
            chars[index].value,
            chars.get(index + 1).map(|next| next.value),
        )
    }

    #[requires(self.peek_char().is_some_and(|value| value.is_ascii_digit()))]
    #[ensures(ret.as_ref().is_ok_and(|words| !words.is_empty() && self.index > old(self.index)) || ret.is_err())]
    fn digit_sequence(&mut self) -> Result<SmallVec<[Word; 1]>, MorphologyError> {
        let mut words = SmallVec::new();
        while self.index < self.chars().len() {
            let start = self.index;
            let value = self.chars()[start].value;
            if value.is_ascii_digit() {
                self.index += 1;
                let phonemes = crate::segment::digit_to_cmavo(value).ok_or_else(|| {
                    self.invalid_span(
                        MorphologyErrorKind::UnrecognizedWord,
                        start,
                        start + 1,
                        self.context(MorphologyContextKind::Cmavo, start, start + 1),
                    )
                })?;
                words.push(self.build_word(
                    start,
                    self.index,
                    WordKind::Cmavo,
                    phonemes.to_owned(),
                )?);
            } else if self.is_digit_sequence_point_at(start) {
                self.index += 1;
                words.push(self.build_word(start, self.index, WordKind::Cmavo, "pi".to_owned())?);
            } else if value == ','
                && self
                    .chars()
                    .get(start + 1)
                    .is_some_and(|next| next.value.is_ascii_digit())
            {
                self.index += 2;
                let digit = self.chars()[start + 1].value;
                let phonemes = crate::segment::digit_to_cmavo(digit).ok_or_else(|| {
                    self.invalid_span(
                        MorphologyErrorKind::UnrecognizedWord,
                        start + 1,
                        start + 2,
                        self.context(MorphologyContextKind::Cmavo, start, start + 2),
                    )
                })?;
                words.push(self.build_word(
                    start,
                    self.index,
                    WordKind::Cmavo,
                    phonemes.to_owned(),
                )?);
            } else {
                break;
            }
        }
        Ok(words)
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(true)]
    fn is_digit_sequence_candidate(&self, start: usize, end: usize) -> bool {
        self.source_index
            .is_digit_run(SourcePosition(start), SourcePosition(end))
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|span| span.byte_start <= span.byte_end && span.char_start <= span.char_end))]
    fn source_span(&self, start: usize, end: usize) -> Result<SourceSpan, MorphologyError> {
        SourceSpan::new(
            self.source_id.clone(),
            self.byte_offset(start),
            self.byte_offset(end),
            start,
            end,
        )
        .map_err(MorphologyError::SourceSpan)
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(ret.is_err() || ret.as_ref().is_ok_and(|verbatim| verbatim.span.char_start == start && verbatim.span.char_end == end))]
    fn verbatim(&self, start: usize, end: usize) -> Result<Verbatim, MorphologyError> {
        count_recognition_work!(Emission, Emit, (end - start) as u64);
        Ok(Verbatim::new(
            self.source_span(start, end)?,
            self.slice(start, end).to_owned(),
        ))
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(true)]
    fn slice(&self, start: usize, end: usize) -> &'a str {
        &self.input[self.byte_offset(start)..self.byte_offset(end)]
    }

    #[requires(index <= self.chars().len())]
    #[ensures(ret <= self.input.len())]
    fn byte_offset(&self, index: usize) -> usize {
        self.chars()
            .get(index)
            .map_or(self.input.len(), |source_char| source_char.byte_offset)
    }

    #[requires(true)]
    #[ensures(true)]
    fn peek_char(&self) -> Option<char> {
        self.chars()
            .get(self.index)
            .map(|source_char| source_char.value)
    }

    #[requires(index <= self.chars().len())]
    #[ensures(true)]
    fn is_word_separator_at(&self, index: usize) -> bool {
        self.is_strict_word_separator_at(index) || self.is_new_permissive_ignorable_at(index)
    }

    #[requires(index <= self.chars().len())]
    #[ensures(true)]
    fn is_strict_word_separator_at(&self, index: usize) -> bool {
        self.chars()
            .get(index)
            .is_some_and(|source_char| crate::segment::is_separator(source_char.value))
    }

    #[requires(index <= self.chars().len())]
    #[ensures(!ret || self.options.permissive_lexer)]
    fn is_new_permissive_ignorable_at(&self, index: usize) -> bool {
        self.boundary_mode.is_permissive()
            && self.chars().get(index).is_some_and(|source_char| {
                !crate::segment::is_separator(source_char.value)
                    && crate::is_permissive_ignorable_character(source_char.value)
            })
    }

    #[requires(index <= self.chars().len())]
    #[ensures(true)]
    fn is_magic_noise_at(&self, index: usize) -> bool {
        self.chars()
            .get(index)
            .is_some_and(|source_char| self.is_word_separator_at(index) || source_char.value == ',')
    }

    #[requires(start < end && end <= self.chars().len())]
    #[ensures(true)]
    fn invalid_word_error(&self, start: usize, end: usize) -> MorphologyError {
        let query = new!(SourceQuery {
            start: SourcePosition(start),
            end: SourcePosition(end),
            mode: self.boundary_mode,
        });
        self.source_index.diagnostic(query, || {
            let mut normalized = self.normalized_source_chars(start, end);
            let marks = crate::segment::read_breves(&mut normalized, None);
            match crate::segment::diagnose_word(&normalized, &marks, || {
                self.emission_spelling(start, end, &normalized)
            }) {
                crate::segment::WordDiagnosis::Phonotactic(violation) => {
                    let (source_start, source_end) = match violation.source {
                        Ok(range) => (range.start, range.end),
                        Err(insertion) => (insertion.position, insertion.position),
                    };
                    let detail = if violation.kind == MorphologyErrorKind::Slinkuhi {
                        Some(new!(MorphologyErrorDetail::Slinkuhi))
                    } else {
                        crate::phonotactic_error_detail(violation.kind)
                    };
                    self.invalid_span_with_detail(
                        violation.kind,
                        source_start,
                        source_end,
                        self.context(context_kind_for_violation(violation.kind), start, end),
                        detail,
                    )
                }
                crate::segment::WordDiagnosis::Lujvo(detail) => self.invalid_span_with_detail(
                    lujvo_detail_kind(Some(&detail)),
                    start,
                    end,
                    self.context(MorphologyContextKind::Lujvo, start, end),
                    Some(detail),
                ),
                crate::segment::WordDiagnosis::FuhivlaContainsY => self.invalid_span_with_detail(
                    MorphologyErrorKind::UnrecognizedWord,
                    start,
                    end,
                    self.context(MorphologyContextKind::Fuhivla, start, end),
                    Some(new!(MorphologyErrorDetail::FuhivlaContainsY)),
                ),
                crate::segment::WordDiagnosis::Unrecognized => {
                    self.invalid_span(MorphologyErrorKind::UnrecognizedWord, start, end, None)
                }
            }
        })
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(true)]
    fn invalid_span(
        &self,
        kind: MorphologyErrorKind,
        start: usize,
        end: usize,
        context: Option<MorphologyContext>,
    ) -> MorphologyError {
        self.invalid_span_with_detail(kind, start, end, context, None)
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(true)]
    fn invalid_span_with_detail(
        &self,
        kind: MorphologyErrorKind,
        start: usize,
        end: usize,
        context: Option<MorphologyContext>,
        detail: Option<MorphologyErrorDetail>,
    ) -> MorphologyError {
        MorphologyError::Invalid {
            kind,
            char_start: start,
            char_end: end,
            text: self.slice(start, end).to_owned(),
            context,
            detail,
        }
    }

    #[requires(start <= end && end <= self.chars().len())]
    #[ensures(ret.as_ref().is_none_or(|context| context.char_start == start && context.char_end == end))]
    fn context(
        &self,
        kind: MorphologyContextKind,
        start: usize,
        end: usize,
    ) -> Option<MorphologyContext> {
        (start < end).then(|| MorphologyContext::new(kind, start, end))
    }
}

#[requires(true)]
#[ensures(true)]
fn is_expected_word_error(error: &MorphologyError) -> bool {
    matches!(
        error,
        MorphologyError::Invalid {
            kind: MorphologyErrorKind::ExpectedWord,
            ..
        }
    )
}

#[requires(true)]
#[ensures(true)]
fn error_with_fallback_context(
    error: MorphologyError,
    fallback_context: Option<MorphologyContext>,
) -> MorphologyError {
    match error {
        MorphologyError::Invalid {
            kind,
            char_start,
            char_end,
            text,
            context: None,
            detail,
        } => MorphologyError::Invalid {
            kind,
            char_start,
            char_end,
            text,
            context: fallback_context,
            detail,
        },
        MorphologyError::UnterminatedZoiQuote {
            char_offset,
            delimiter,
            context: None,
        } => MorphologyError::UnterminatedZoiQuote {
            char_offset,
            delimiter,
            context: fallback_context,
        },
        error => error,
    }
}

#[requires(true)]
#[ensures(true)]
fn word_context_kind(kind: WordKind) -> MorphologyContextKind {
    match kind {
        WordKind::Cmavo => MorphologyContextKind::Cmavo,
        WordKind::Gismu => MorphologyContextKind::Gismu,
        WordKind::Lujvo => MorphologyContextKind::Lujvo,
        WordKind::Fuhivla => MorphologyContextKind::Fuhivla,
        WordKind::Cmevla => MorphologyContextKind::Cmevla,
    }
}

#[requires(true)]
#[ensures(true)]
fn lujvo_detail_kind(detail: Option<&MorphologyErrorDetail>) -> MorphologyErrorKind {
    if detail.is_some_and(MorphologyErrorDetail::is_incomplete_lujvo) {
        MorphologyErrorKind::IncompleteLujvo
    } else {
        MorphologyErrorKind::InvalidLujvo
    }
}

#[requires(true)]
#[ensures(true)]
fn context_kind_for_violation(kind: MorphologyErrorKind) -> MorphologyContextKind {
    match kind {
        MorphologyErrorKind::Slinkuhi => MorphologyContextKind::Fuhivla,
        MorphologyErrorKind::InvalidLujvo | MorphologyErrorKind::IncompleteLujvo => {
            MorphologyContextKind::Lujvo
        }
        MorphologyErrorKind::InvalidZoiDelimiter => MorphologyContextKind::DelimitedNonLojbanQuote,
        MorphologyErrorKind::InvalidQuoteMarker => MorphologyContextKind::QuotedWord,
        _ => MorphologyContextKind::Fuhivla,
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|context| context.char_start < context.char_end))]
fn word_like_context(
    word_like: &WordLike,
    kind: MorphologyContextKind,
) -> Option<MorphologyContext> {
    let spans = word_like.source_spans();
    let first = spans.first()?;
    let last = spans.last()?;
    (first.char_start < last.char_end)
        .then(|| MorphologyContext::new(kind, first.char_start, last.char_end))
}

#[requires(true)]
#[ensures(ret.is_none_or(|(start, end)| start <= end))]
fn word_like_char_range(word_like: &WordLike) -> Option<(usize, usize)> {
    let spans = word_like.source_spans();
    let first = spans.first()?;
    let last = spans.last()?;
    Some((first.char_start, last.char_end))
}

/// Every boundary of `normalized` after its start, with the stress status of
/// the letters before it. The contracts compare the brivla loops with a walk
/// over these.
#[requires(true)]
#[ensures(true)]
fn every_brivla_word_end(
    normalized: &NormalizedCandidate,
) -> impl Iterator<Item = (UnitBoundary, ExplicitStress)> + '_ {
    let stress = crate::segment::ExplicitStressPrefixes::new(normalized.stripped_chars());
    normalized
        .word_ends()
        .map(move |boundary| (boundary, stress.at(boundary.stripped_end())))
}

#[invariant(self.end > 0, "streaming word candidates must consume input")]
#[invariant(!self.phonemes.is_empty(), "streaming word candidates must have phonemes")]
#[derive(Debug, Clone, PartialEq, Eq)]
struct StreamingWordCandidate {
    end: usize,
    kind: WordKind,
    phonemes: String,
}

/// The normalized candidate of one source slice and its unit boundaries.
///
/// The child module keeps the fields of `UnitBoundary` private, so only a
/// `NormalizedCandidate` can make a boundary.
mod candidate {
    use super::*;

    /// Owns the normalized view and the cache for exactly its stripped spelling.
    #[invariant(cache.char_count() == normalized.stripped_chars().len())]
    #[bityzba::expensive_invariant(cache.chars() == normalized.stripped_chars())]
    #[derive(Debug)]
    pub(super) struct RegionRecognition {
        normalized: NormalizedCandidate,
        cache: MorphologyRecognitionCache,
    }

    impl RegionRecognition {
        #[requires(true)]
        #[ensures(ret.normalized().same_view(normalized))]
        #[ensures(ret.cache().polls(cancellation))]
        pub(super) fn new(
            normalized: &NormalizedCandidate,
            warm: &[MorphologyRecognitionCache],
            cancellation: &jbotci_interrupt::CancellationToken,
        ) -> Self {
            let chars = normalized.stripped_chars();
            // A shared cache keeps its stored results. It must still poll
            // the token of this request, so reuse always rebinds the token.
            let cache = warm
                .iter()
                .find(|cache| cache.chars() == chars)
                .map(|cache| cache.with_cancellation_of(cancellation))
                .unwrap_or_else(|| {
                    MorphologyRecognitionCache::with_cancellation(chars, cancellation.clone())
                });
            new!(RegionRecognition {
                normalized: normalized.clone(),
                cache,
            })
        }

        #[requires(true)]
        #[ensures(true)]
        pub(super) fn normalized(&self) -> &NormalizedCandidate {
            &self.normalized
        }

        #[requires(true)]
        #[ensures(true)]
        pub(super) fn cache(&self) -> &MorphologyRecognitionCache {
            &self.cache
        }
    }

    /// A source position of a `NormalizedCandidate` where a word can start or
    /// end, with the length of the normalized prefix that ends there.
    ///
    /// Only a `NormalizedCandidate` makes one, for a position that is not inside
    /// an atomic converter unit. The fields are private to this module, so no
    /// other code can build one. So a value of this type is always a real
    /// boundary: code that holds one cannot step onto a unit interior. The
    /// lengths count the text in bytes, the normalized letters, and the letters
    /// without commas.
    #[invariant(text_end >= normalized_end && normalized_end >= stripped_end, "bytes, letters, letters without commas")]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct UnitBoundary {
        relative_end: usize,
        text_end: usize,
        normalized_end: usize,
        stripped_end: usize,
    }

    /// The normalized text of one source slice, with the boundary at each source
    /// position.
    ///
    /// A source position inside an atomic converter unit is no boundary (`None`):
    /// no word can start or end there. Such a position lies inside a base letter
    /// and its combining marks, a unit and its postfix stress marks, or a
    /// Zbalermorna shorthand and its payload. A position after a character that
    /// gives no letter, such as an ignored mark, is a boundary with the prefix
    /// before it. The table is private: code reads it only through
    /// `boundary_at`, `boundaries_after` and the slices of a `UnitBoundary`, so
    /// "inside a unit" never shares a type with "past the end".
    #[invariant(!boundaries.is_empty())]
    #[expensive_invariant(marks.iter().all(|mark| normalized_chars.get(mark.position)==Some(&mark.effective()))
        && marks.windows(2).all(|pair|pair[0].position<pair[1].position))]
    #[invariant(boundaries[0].is_some_and(|start| start.relative_end() == 0 && start.text_end == 0 && start.normalized_end == 0 && start.stripped_end() == 0))]
    #[invariant(boundaries.last().is_some_and(Option::is_some))]
    #[expensive_invariant(
        boundaries.iter().enumerate().all(|(position, boundary)| boundary.is_none_or(|boundary| {
            boundary.relative_end() == position
                && boundary.text_end <= text.len()
                && boundary.normalized_end <= normalized_chars.len()
                && boundary.stripped_end() <= stripped.chars().len()
        })),
        "each boundary sits at its own position and inside the text"
    )]
    #[expensive_invariant(
        boundaries.iter().flatten().zip(boundaries.iter().flatten().skip(1)).all(|(left, right)| {
            left.text_end <= right.text_end
                && left.normalized_end <= right.normalized_end
                && left.stripped_end() <= right.stripped_end()
        }),
        "prefixes grow with the position"
    )]
    #[expensive_invariant(
        synthetic_apostrophes.windows(2).all(|pair| pair[0].normalized < pair[1].normalized)
            && synthetic_apostrophes.iter().all(|apostrophe| {
                text.as_bytes().get(apostrophe.text) == Some(&b'\'')
                    && normalized_chars.get(apostrophe.normalized) == Some(&'\'')
                    && stripped.chars().get(apostrophe.stripped) == Some(&'\'')
            }),
        "the inserted apostrophes are in order and each one is an apostrophe in all three texts"
    )]
    #[invariant(first_with_stripped.len() == stripped.chars().len() + 1)]
    #[invariant(next_boundary.len() == boundaries.len())]
    #[expensive_invariant(
        boundaries.iter().enumerate().all(|(position, boundary)| boundary.is_none_or(|boundary| {
            first_with_stripped[boundary.stripped_end()].is_some_and(|first| first <= position)
        })) && first_with_stripped.iter().enumerate().all(|(stripped_end, first)| {
            first.is_none_or(|first| {
                boundaries[first].is_some_and(|boundary| boundary.stripped_end() == stripped_end)
            })
        }),
        "the first boundary with each stripped end"
    )]
    #[expensive_invariant(
        next_boundary.iter().enumerate().all(|(position, next)| {
            *next == if boundaries[position].is_some() { position } else { next_boundary[position + 1] }
        }),
        "the first boundary at or after each position"
    )]
    #[derive(Debug)]
    struct CandidateText {
        text: String,
        normalized_chars: Vec<char>,
        marks: Vec<crate::segment::Breve>,
        stripped: IndexedNuclei<Box<[char]>>,
        boundaries: Vec<Option<UnitBoundary>>,
        synthetic_apostrophes: Vec<SyntheticApostrophe>,
        /// The position of the first boundary with each number of letters
        /// without commas. The word-end loops visit only this boundary of
        /// each group (claim G of #1253).
        first_with_stripped: Box<[Option<usize>]>,
        /// The first boundary at or after each position.
        next_boundary: Box<[usize]>,
    }

    impl PartialEq for CandidateText {
        #[requires(true)]
        #[ensures(true)]
        fn eq(&self, other: &Self) -> bool {
            self.text == other.text
                && self.marks == other.marks
                && self.normalized_chars == other.normalized_chars
                && self.stripped.chars() == other.stripped.chars()
                && self.boundaries == other.boundaries
                && self.synthetic_apostrophes == other.synthetic_apostrophes
        }
    }

    impl Eq for CandidateText {}

    /// An apostrophe that the converter inserted between two Cyrillic vowels.
    ///
    /// A conversion that starts after the vowel before it does not insert it,
    /// so a suffix view that starts there leaves it out. The offsets give its
    /// place in the text (bytes), in the letters, and in the letters without
    /// commas.
    #[invariant(text >= normalized && normalized >= stripped, "bytes, letters, letters without commas")]
    #[derive(Debug, Clone, Copy, PartialEq, Eq)]
    pub(super) struct SyntheticApostrophe {
        text: usize,
        normalized: usize,
        stripped: usize,
    }

    #[invariant(true)]
    #[derive(Debug)]
    struct CandidateBacking {
        candidate: CandidateText,
        #[cfg(test)]
        _allocation: crate::segment::recognition_payload::PayloadAllocation,
    }

    impl PartialEq for CandidateBacking {
        #[requires(true)]
        #[ensures(true)]
        fn eq(&self, other: &Self) -> bool {
            self.candidate == other.candidate
        }
    }

    impl Eq for CandidateBacking {}

    impl std::ops::Deref for CandidateBacking {
        type Target = CandidateText;

        #[requires(true)]
        #[ensures(true)]
        fn deref(&self) -> &CandidateText {
            &self.candidate
        }
    }

    /// The normalized text of one source slice: a view of the conversion of a
    /// longer slice with the same end.
    ///
    /// The conversion of a suffix that starts at a unit boundary of the longer
    /// slice gives the same letters and boundaries as the longer conversion
    /// after that boundary, with one exception. The converter inserts an
    /// apostrophe between two Cyrillic vowels, and a conversion that starts
    /// between them does not insert it. In that case the view leaves out
    /// `dropped`, the inserted apostrophe that is the first letter after
    /// `origin`.
    ///
    /// `head` counts the source characters before `origin` that give no letter
    /// in a conversion of the suffix. They are postfix stress marks after a
    /// comma: the longer conversion joins them to the comma unit, and a word
    /// can start after the comma (`skip_commas_index`). The longer conversion
    /// has no boundary there, so the view starts at the end of that unit and
    /// puts a boundary without letters at each of these characters.
    #[invariant(origin.relative_end() + source_char_count + 1 == text.boundaries.len() + *head)]
    #[invariant(text.boundaries[origin.relative_end()] == Some(*origin))]
    #[invariant(dropped.is_none_or(|apostrophe| apostrophe.stripped == origin.stripped_end()), "only the first letter after the origin can be left out")]
    #[derive(Debug, Clone, PartialEq, Eq)]
    pub(super) struct NormalizedCandidate {
        pub(super) source_char_count: usize,
        text: Rc<CandidateBacking>,
        origin: UnitBoundary,
        head: usize,
        dropped: Option<SyntheticApostrophe>,
    }

    #[requires(true)]
    #[ensures(ret.relative_end() == 0)]
    fn unit_start_boundary() -> UnitBoundary {
        new!(UnitBoundary {
            relative_end: 0,
            text_end: 0,
            normalized_end: 0,
            stripped_end: 0,
        })
    }

    impl UnitBoundary {
        /// The source position of this boundary, counted from the start of its
        /// candidate.
        #[requires(true)]
        #[ensures(ret == self.relative_end)]
        pub(super) fn relative_end(&self) -> usize {
            self.relative_end
        }

        /// The number of letters without commas before this boundary.
        #[requires(true)]
        #[ensures(ret == self.stripped_end)]
        pub(super) fn stripped_end(&self) -> usize {
            self.stripped_end
        }
    }

    impl NormalizedCandidate {
        #[requires(source_char_count > 0)]
        #[ensures(ret.source_char_count == source_char_count)]
        pub(super) fn from_normalized_source_chars(
            source_char_count: usize,
            mut chars: Vec<NormalizedSourceChar>,
        ) -> Self {
            let marks = crate::segment::read_breves(&mut chars, None);
            let mut text = String::new();
            let mut normalized_chars = Vec::with_capacity(chars.len());
            let mut stripped_chars = Vec::with_capacity(chars.len());
            // The prefix that ends after each unit, at the unit's source end.
            let mut unit_ends = vec![None::<UnitBoundary>; source_char_count + 1];
            unit_ends[0] = Some(unit_start_boundary());
            // `inside[position]` is true when a unit covers the source characters
            // on both sides of `position`.
            let mut inside = vec![false; source_char_count + 1];
            let mut unit_start = None::<usize>;

            let mut synthetic_apostrophes = Vec::new();
            for source_char in chars {
                count_recognition_work!(SourceCandidate, Read);
                let start = unit_start.map_or(source_char.source_start, |start| {
                    start.min(source_char.source_start)
                });
                unit_start = Some(start);
                // Only an inserted apostrophe has an empty source range.
                if source_char.source_start == source_char.source_end {
                    synthetic_apostrophes.push(new!(SyntheticApostrophe {
                        text: text.len(),
                        normalized: normalized_chars.len(),
                        stripped: stripped_chars.len(),
                    }));
                }
                text.push(source_char.value);
                normalized_chars.push(source_char.value);
                if source_char.value != ',' {
                    stripped_chars.push(source_char.value);
                }
                // A word can end only after the last letter of a converter unit.
                // A prefix that ended inside one would split a Zbalermorna
                // diphthong, a shorthand and its payload, or an implicit
                // apostrophe and its vowel.
                if source_char.ends_unit {
                    let end = source_char.source_end.min(source_char_count);
                    for position in &mut inside[(start + 1).min(end)..end] {
                        count_recognition_work!(SourceCandidate, Read);
                        *position = true;
                    }
                    unit_start = None;
                    if source_char.source_end <= source_char_count {
                        unit_ends[source_char.source_end] = Some(new!(UnitBoundary {
                            relative_end: source_char.source_end,
                            text_end: text.len(),
                            normalized_end: normalized_chars.len(),
                            stripped_end: stripped_chars.len(),
                        }));
                    }
                }
            }

            // A position inside a unit is no boundary. Any other position keeps
            // the prefix before it, because the characters between give no
            // letters.
            let mut current = unit_ends[0].expect("the empty prefix is a boundary");
            let boundaries = unit_ends
                .into_iter()
                .zip(inside)
                .enumerate()
                .map(|(position, (unit_end, inside))| {
                    if let Some(unit_end) = unit_end {
                        current = unit_end;
                    }
                    (!inside).then(|| {
                        new!(UnitBoundary {
                            relative_end: position,
                            text_end: current.text_end,
                            normalized_end: current.normalized_end,
                            stripped_end: current.stripped_end(),
                        })
                    })
                })
                .collect::<Vec<_>>();
            let mut first_with_stripped = vec![None; stripped_chars.len() + 1];
            for (position, boundary) in boundaries.iter().enumerate() {
                if let Some(boundary) = boundary {
                    first_with_stripped[boundary.stripped_end()].get_or_insert(position);
                }
            }
            // The last position ends the slice, so it is always a boundary.
            let mut next_boundary = vec![source_char_count; boundaries.len()];
            for position in (0..boundaries.len()).rev() {
                count_recognition_work!(SourceCandidate, Read);
                if boundaries[position].is_none() {
                    next_boundary[position] = next_boundary[position + 1];
                } else {
                    next_boundary[position] = position;
                }
            }
            let origin = unit_start_boundary();
            #[cfg(test)]
            let allocation = crate::segment::recognition_payload::PayloadAllocation::new(
                crate::segment::recognition_payload::PayloadCounts {
                    normalized_bytes: text.capacity()
                        + (normalized_chars.capacity() + stripped_chars.capacity())
                            * std::mem::size_of::<char>()
                        + boundaries.capacity() * std::mem::size_of::<Option<UnitBoundary>>()
                        + first_with_stripped.capacity() * std::mem::size_of::<Option<usize>>()
                        + next_boundary.capacity() * std::mem::size_of::<usize>(),
                    ..Default::default()
                },
            );
            new!(NormalizedCandidate {
                source_char_count: source_char_count,
                text: Rc::new(CandidateBacking {
                    candidate: new!(CandidateText {
                        text: text,
                        normalized_chars: normalized_chars,
                        marks,
                        stripped: IndexedNuclei::from_boxed(stripped_chars.into_boxed_slice()),
                        boundaries: boundaries,
                        synthetic_apostrophes: synthetic_apostrophes,
                        first_with_stripped: first_with_stripped.into_boxed_slice(),
                        next_boundary: next_boundary.into_boxed_slice(),
                    }),
                    #[cfg(test)]
                    _allocation: allocation,
                }),
                origin: origin,
                head: 0,
                dropped: None,
            })
        }

        /// Whether this candidate is a whole conversion, not a view of a
        /// longer one.
        #[requires(true)]
        #[ensures(ret -> self.source_char_count + 1 == self.text.boundaries.len())]
        pub(super) fn is_whole(&self) -> bool {
            self.origin.relative_end() == 0 && self.head == 0 && self.dropped.is_none()
        }

        /// The view of the suffix that starts at `relative_start`, or `None`
        /// when the suffix needs its own conversion.
        ///
        /// At a unit boundary, the view starts at that boundary. Inside a
        /// unit, `head_has_no_letters` gets the source range from the start
        /// to the end of the unit. It returns true only when that range
        /// converts without an error and gives no letter. Then the conversion
        /// of the suffix is the conversion after the unit end, and the view
        /// starts there. In both cases the view leaves out an inserted
        /// apostrophe that is the first letter after its origin, because a
        /// conversion of the suffix does not insert it.
        #[requires(self.is_whole())]
        #[requires(relative_start < self.source_char_count)]
        #[ensures(ret.as_ref().is_none_or(|view| view.source_char_count == self.source_char_count - relative_start))]
        #[ensures(ret.as_ref().is_none_or(|view| Rc::ptr_eq(&view.text, &self.text)))]
        pub(super) fn suffix_view(
            &self,
            relative_start: usize,
            head_has_no_letters: impl FnOnce(std::ops::Range<usize>) -> bool,
        ) -> Option<Self> {
            let (origin, head) = match self.text.boundaries[relative_start] {
                Some(boundary) => (boundary, 0),
                None => {
                    // The last boundary is the end of the slice, so a unit
                    // end always follows.
                    let (unit_end, boundary) = self.text.boundaries[relative_start + 1..]
                        .iter()
                        .enumerate()
                        .find_map(|(offset, boundary)| {
                            count_recognition_work!(SourceCandidate, Read);
                            boundary.map(|boundary| (relative_start + 1 + offset, boundary))
                        })
                        .expect("the slice ends at a boundary");
                    if !head_has_no_letters(relative_start..unit_end) {
                        return None;
                    }
                    (boundary, unit_end - relative_start)
                }
            };
            let synthetic = &self.text.synthetic_apostrophes;
            let dropped = synthetic
                .binary_search_by_key(&origin.stripped_end(), |apostrophe| apostrophe.stripped)
                .ok()
                .map(|index| synthetic[index]);
            // An off-glide can lose its partner at the left edge.
            // No other letter loses a neighbor when the end stays fixed.
            let first = origin.stripped_end() + usize::from(dropped.is_some());
            let letters = self.text.stripped.chars();
            if first > 0
                && matches!(letters.get(first), Some('ĭ' | 'ŭ'))
                && !self.text.stripped.read().starts(first + 1)
                && crate::segment::diphthong_semivowel(letters[first - 1], letters[first]).is_some()
            {
                return None;
            }
            Some(new!(NormalizedCandidate {
                source_char_count: self.source_char_count - relative_start,
                text: Rc::clone(&self.text),
                origin: origin,
                head: head,
                dropped: dropped,
            }))
        }

        #[requires(end.normalized_end<=self.text.normalized_chars.len()-self.origin.normalized_end)]
        #[ensures(true)]
        pub(super) fn render_prefix(&self, end: UnitBoundary, brivla: bool) -> String {
            let start = self.origin.normalized_end;
            let letters = &self.text.normalized_chars;
            if let Some(drop) = self.dropped
                && drop.normalized < start + end.normalized_end
            {
                // Only commas can precede the inserted apostrophe.
                let copy = crate::segment::text_chars(&self.prefix_text(end));
                return crate::segment::render_spelling(&copy, &self.text.marks, start + 1, brivla);
            }
            crate::segment::render_spelling(
                &letters[start..start + end.normalized_end],
                &self.text.marks,
                start,
                brivla,
            )
        }

        #[requires(end <= self.source_char_count)]
        #[ensures(true)]
        pub(super) fn shared_marks(&self, end: usize) -> Option<(&[crate::segment::Breve], usize)> {
            if self.text.marks.is_empty() {
                return None;
            }
            let boundary = self.boundary_at(end)?;
            let after = self.shared_stripped_start() + boundary.stripped_end();
            if self
                .text
                .stripped
                .chars()
                .get(after)
                .is_some_and(|&c| crate::segment::single_vowel(c))
            {
                return None;
            }
            Some((
                &self.text.marks,
                self.origin.normalized_end + usize::from(self.dropped.is_some()),
            ))
        }

        /// Whether two candidates give the same text, letters and boundaries.
        /// The contracts compare a view with a new conversion of its slice.
        #[requires(true)]
        #[ensures(true)]
        pub(super) fn reads_as(&self, other: &Self) -> bool {
            self.source_char_count == other.source_char_count
                && self.prefix_text(self.end_boundary()) == other.prefix_text(other.end_boundary())
                && self.stripped_chars() == other.stripped_chars()
                && (0..=self.source_char_count).all(|at| {
                    self.boundary_at(at) == other.boundary_at(at)
                        && self.boundary_at(at).is_none_or(|boundary| {
                            self.last_prefix_char(boundary) == other.last_prefix_char(boundary)
                        })
                })
        }

        #[requires(true)]
        #[ensures(true)]
        pub(super) fn same_view(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.text, &other.text)
                && self.origin == other.origin
                && self.head == other.head
                && self.dropped == other.dropped
        }

        /// The offset of the first letter of this view in the letters without
        /// commas that it shares with the other views of its conversion.
        #[requires(true)]
        #[ensures(ret <= self.text.stripped.chars().len())]
        pub(super) fn shared_stripped_start(&self) -> usize {
            self.origin.stripped_end() + usize::from(self.dropped.is_some())
        }

        /// Whether `other` is a view of the same conversion, and its letters are
        /// a suffix of the letters of this view.
        ///
        /// The suffix comparison reads every letter of `other`, so it is an
        /// expensive contract, and the cheap one compares the lengths
        /// (R1-H1 of #1253).
        #[requires(true)]
        #[ensures(ret -> other.stripped_chars().len() <= self.stripped_chars().len())]
        #[bityzba::expensive_ensures(ret -> self.stripped_chars().ends_with(other.stripped_chars()))]
        pub(super) fn contains_view(&self, other: &Self) -> bool {
            Rc::ptr_eq(&self.text, &other.text)
                && self.shared_stripped_start() <= other.shared_stripped_start()
        }

        /// Whether a nucleus starts at the first letter of the view.
        ///
        /// The nucleus at a letter depends only on the letters after it, so
        /// the shared index of the whole conversion gives the answer.
        #[requires(true)]
        #[ensures(true)]
        #[bityzba::expensive_ensures(ret == crate::segment::starts_with_nucleus(self.stripped_chars(), 0))]
        pub(super) fn starts_with_nucleus(&self) -> bool {
            self.text
                .stripped
                .read()
                .starts(self.shared_stripped_start())
        }

        #[requires(from.stripped_end() <= to.stripped_end() && to.stripped_end() <= self.stripped_chars().len())]
        #[ensures(true)]
        pub(super) fn repeats_diphthong_semivowel(
            &self,
            from: UnitBoundary,
            to: UnitBoundary,
        ) -> bool {
            // The boundary predicate skips commas on both sides. The stripped
            // span already supplies its previous and next letters.
            let chars = self.stripped_chars();
            boundary_repeats_diphthong_semivowel_chars(
                &chars[from.stripped_end()..to.stripped_end()],
                &chars[to.stripped_end()..],
            )
        }

        #[requires(true)]
        #[ensures(true)]
        pub(super) fn stripped_chars(&self) -> &[char] {
            &self.text.stripped.chars()[self.shared_stripped_start()..]
        }

        /// The number of letters in the view that come before `boundary`, a
        /// boundary of the whole conversion at or after the origin, and the
        /// same count of the whole conversion. They differ by one after a left
        /// out apostrophe.
        #[requires(boundary.relative_end() >= self.origin.relative_end())]
        #[ensures(ret <= 1)]
        fn dropped_before(&self, boundary: UnitBoundary) -> usize {
            usize::from(
                self.dropped
                    .is_some_and(|apostrophe| boundary.normalized_end > apostrophe.normalized),
            )
        }

        #[requires(boundary.relative_end() >= self.origin.relative_end())]
        #[requires(boundary.text_end >= self.origin.text_end)]
        #[requires(boundary.normalized_end >= self.origin.normalized_end)]
        #[requires(boundary.stripped_end() >= self.origin.stripped_end())]
        #[ensures(ret.relative_end() == boundary.relative_end() - self.origin.relative_end() + self.head)]
        fn rebase(&self, boundary: UnitBoundary) -> UnitBoundary {
            let dropped = self.dropped_before(boundary);
            new!(UnitBoundary {
                relative_end: boundary.relative_end() - self.origin.relative_end() + self.head,
                text_end: boundary.text_end - self.origin.text_end - dropped,
                normalized_end: boundary.normalized_end - self.origin.normalized_end - dropped,
                stripped_end: boundary.stripped_end() - self.origin.stripped_end() - dropped,
            })
        }

        /// The boundary at `relative_end`, or `None` inside a unit. The position
        /// must be inside the slice, so `None` has this one meaning.
        #[requires(relative_end <= self.source_char_count)]
        #[ensures(ret.is_none_or(|boundary| boundary.relative_end() == relative_end))]
        pub(super) fn boundary_at(&self, relative_end: usize) -> Option<UnitBoundary> {
            if relative_end < self.head {
                // The head gives no letters, so every position in it is a
                // boundary with an empty prefix.
                return Some(new!(UnitBoundary {
                    relative_end: relative_end,
                    text_end: 0,
                    normalized_end: 0,
                    stripped_end: 0,
                }));
            }
            self.text.boundaries[self.origin.relative_end() + relative_end - self.head]
                .map(|boundary| self.rebase(boundary))
        }

        /// The boundary at the end of the slice.
        #[requires(true)]
        #[ensures(ret.relative_end() == self.source_char_count)]
        pub(super) fn end_boundary(&self) -> UnitBoundary {
            self.boundary_at(self.source_char_count)
                .expect("the whole slice ends at a boundary")
        }

        /// The boundaries after `from`, in order. Every word-end loop runs over
        /// these, so no loop can stop or test at a unit interior.
        #[requires(from.relative_end() <= self.source_char_count)]
        #[ensures(true)]
        pub(super) fn boundaries_after(
            &self,
            from: UnitBoundary,
        ) -> impl Iterator<Item = UnitBoundary> + '_ {
            (from.relative_end() + 1..=self.source_char_count).filter_map(|relative_end| {
                count_recognition_work!(WordBoundary, Read);
                self.boundary_at(relative_end)
            })
        }

        /// The boundaries after the start of the slice, in order.
        #[requires(true)]
        #[ensures(true)]
        pub(super) fn word_ends(&self) -> impl Iterator<Item = UnitBoundary> + '_ {
            self.boundaries_after(self.start_boundary())
        }

        /// The first boundary of the view with `stripped_end` letters without
        /// commas, in source order.
        ///
        /// Every boundary of the whole conversion with more letters than the
        /// shared start of the view lies after the origin, so the first one of
        /// the whole conversion is also the first one of the view.
        #[requires(stripped_end >= 1 && stripped_end <= self.stripped_chars().len())]
        #[ensures(ret.is_none_or(|boundary| boundary.stripped_end() == stripped_end))]
        #[bityzba::expensive_ensures(crate::segment::reference_checks::compare(|| {
            ret == self.word_ends().find(|boundary| boundary.stripped_end() == stripped_end)
        }))]
        fn first_boundary_with(&self, stripped_end: usize) -> Option<UnitBoundary> {
            let position =
                self.text.first_with_stripped[stripped_end + self.shared_stripped_start()]?;
            let boundary = self.text.boundaries[position].expect("the table points at a boundary");
            Some(self.rebase(boundary))
        }

        /// The first boundary of the view at or after `relative_end`.
        #[requires(relative_end <= self.source_char_count)]
        #[ensures(ret.relative_end() >= relative_end)]
        #[bityzba::expensive_ensures(crate::segment::reference_checks::compare(|| {
            Some(ret) == (relative_end..=self.source_char_count).find_map(|at| self.boundary_at(at))
        }))]
        fn first_boundary_at_or_after(&self, relative_end: usize) -> UnitBoundary {
            if relative_end < self.head {
                return self
                    .boundary_at(relative_end)
                    .expect("each position of the head is a boundary");
            }
            let position =
                self.text.next_boundary[self.origin.relative_end() + relative_end - self.head];
            let boundary = self.text.boundaries[position].expect("the table points at a boundary");
            self.rebase(boundary)
        }

        /// The boundaries that a word-end loop visits for the words with
        /// `stripped_end` letters without commas, in source order.
        ///
        /// `trimmed_end` is P, the end of the slice without its trailing
        /// commas. The boundaries with the same number of letters form one
        /// group before P and, for the whole view, one more group at or after
        /// P. Claim G of #1253 shows that the boundaries of one group give the
        /// same answer in every word-end loop. So the loops visit only the
        /// first boundary of each group: the first one before P, then the
        /// first one at or after P. The characters from P to the end are
        /// commas, so every boundary at or after P has all the letters.
        #[requires(stripped_end >= 1 && stripped_end <= self.stripped_chars().len())]
        #[requires(trimmed_end <= self.source_char_count)]
        #[ensures(ret.iter().flatten().all(|boundary| boundary.stripped_end() == stripped_end))]
        #[ensures(ret[0].is_none_or(|before| before.relative_end() < trimmed_end))]
        #[ensures(ret[1].is_none_or(|after| after.relative_end() >= trimmed_end))]
        pub(super) fn word_end_group(
            &self,
            stripped_end: usize,
            trimmed_end: usize,
        ) -> [Option<UnitBoundary>; 2] {
            [
                self.first_boundary_with(stripped_end)
                    .filter(|boundary| boundary.relative_end() < trimmed_end),
                (stripped_end == self.stripped_chars().len())
                    .then(|| self.first_boundary_at_or_after(trimmed_end)),
            ]
        }

        /// The boundary at the start of the slice.
        #[requires(true)]
        #[ensures(ret.relative_end() == 0)]
        pub(super) fn start_boundary(&self) -> UnitBoundary {
            unit_start_boundary()
        }

        /// The text of the view before `end`. It is one slice of the shared
        /// text, except after a left out apostrophe, where it is a copy.
        #[requires(end.relative_end() <= self.source_char_count)]
        #[requires(self.boundary_at(end.relative_end()) == Some(end))]
        #[ensures(ret.len() == end.text_end)]
        pub(super) fn prefix_text(&self, end: UnitBoundary) -> std::borrow::Cow<'_, str> {
            let start = self.origin.text_end;
            let text = &self.text.text;
            match self.dropped {
                Some(apostrophe)
                    if end.normalized_end > apostrophe.normalized - self.origin.normalized_end =>
                {
                    let mut copy = String::with_capacity(end.text_end);
                    copy.push_str(&text[start..apostrophe.text]);
                    copy.push_str(&text[apostrophe.text + 1..start + end.text_end + 1]);
                    std::borrow::Cow::Owned(copy)
                }
                _ => std::borrow::Cow::Borrowed(&text[start..start + end.text_end]),
            }
        }

        #[cfg(test)]
        #[requires(from.text_end <= to.text_end)]
        #[requires(self.boundary_at(to.relative_end()) == Some(to))]
        #[ensures(true)]
        pub(super) fn text_between(&self, from: UnitBoundary, to: UnitBoundary) -> String {
            self.prefix_text(to)[from.text_end..].to_owned()
        }

        /// The last letter of the view before `end`, commas included.
        #[requires(end.relative_end() <= self.source_char_count)]
        #[requires(self.boundary_at(end.relative_end()) == Some(end))]
        #[ensures(ret.is_some() == (end.normalized_end > 0))]
        pub(super) fn last_prefix_char(&self, end: UnitBoundary) -> Option<char> {
            let last = end.normalized_end.checked_sub(1)?;
            let mut index = self.origin.normalized_end + last;
            if self
                .dropped
                .is_some_and(|apostrophe| index >= apostrophe.normalized)
            {
                index += 1;
            }
            Some(self.text.normalized_chars[index])
        }
    }

    /// The number of normalized letters before each source prefix end, as the
    /// word candidates see them, or `None` inside a unit. Tests use it to check
    /// that no prefix ends inside a converter unit.
    #[cfg(test)]
    #[requires(source_char_count > 0)]
    #[ensures(ret.len() == source_char_count + 1)]
    pub(crate) fn normalized_prefix_letter_counts(
        source_char_count: usize,
        chars: Vec<NormalizedSourceChar>,
    ) -> Vec<Option<usize>> {
        let candidate = NormalizedCandidate::from_normalized_source_chars(source_char_count, chars);
        (0..=source_char_count)
            .map(|at| {
                candidate
                    .boundary_at(at)
                    .map(|boundary| boundary.normalized_end)
            })
            .collect()
    }
}

#[cfg(test)]
pub(crate) use candidate::normalized_prefix_letter_counts;
use candidate::{NormalizedCandidate, UnitBoundary};

#[invariant(::Cmavo(_) => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SAMatchTag {
    Cmavo(Cmavo),
    Brivla,
    Cmevla,
}

#[invariant(!words.is_empty())]
#[invariant(start < end)]
#[derive(Debug)]
struct SaReplacement {
    key: Option<SAMatchTag>,
    words: Vec<WordLike>,
    start: usize,
    end: usize,
}

#[requires(true)]
#[ensures(true)]
fn into_bare_word(word: WordLike) -> Option<Word> {
    match word.into_data() {
        data!(WordLike::PlainWord(word)) => Some(word),
        _ => None,
    }
}

#[requires(true)]
#[ensures(!ret || word.bare_word().is_some_and(|word| word.kind() == WordKind::Cmavo))]
fn is_y_word(word: &WordLike) -> bool {
    word.bare_word().is_some_and(Word::is_hesitation)
}

/// The result of one closer search.
///
/// `closer` is the closing delimiter word, when the search found one.
/// `examined` counts the characters that the lookahead and the trials walked,
/// as `Segmenter::find_zoi_close` describes. It does not count work inside the
/// word reader.
/// A closer comes only from a trial, and a trial walks at least the first
/// character of its word, so a found closer means a nonzero count.
#[invariant(closer.is_none() || *examined > 0)]
#[derive(Debug)]
struct ZoiCloseSearch {
    closer: Option<Word>,
    examined: usize,
}

/// The lookahead that the closer trials of one quote share.
///
/// `word_start` is where the last trial read its strict word. Every character
/// in `skip_from..word_start` is a comma or a `segment::is_separator`
/// character, so a later candidate in that range has the same word start.
/// `examined` counts the characters that the search walked so far.
#[invariant(*skip_from <= *word_start)]
#[derive(Debug, Clone, Copy)]
struct ZoiCloseLookahead {
    skip_from: usize,
    word_start: usize,
    examined: usize,
}

#[requires(closer.is_none() || lookahead.is_some_and(|lookahead| lookahead.examined > 0))]
#[ensures(ret.closer.is_some() == old(closer.is_some()))]
#[ensures(ret.examined == lookahead.map_or(0, |lookahead| lookahead.examined))]
fn zoi_close_search(closer: Option<Word>, lookahead: Option<ZoiCloseLookahead>) -> ZoiCloseSearch {
    new!(ZoiCloseSearch {
        closer,
        examined: lookahead.map_or(0, |lookahead| lookahead.examined),
    })
}

/// Where a closer trial at `from` starts its strict word.
///
/// The strict read skips commas and `segment::is_separator` characters first.
#[requires(from <= chars.len())]
#[ensures(from <= ret && ret <= chars.len())]
#[ensures(chars.get(ret).is_none_or(|source_char| source_char.value != ',' && !crate::segment::is_separator(source_char.value)))]
#[bityzba::expensive_ensures(chars[from..ret].iter().all(|source_char| source_char.value == ',' || crate::segment::is_separator(source_char.value)))]
fn zoi_close_word_start(chars: &[SourceChar], from: usize) -> usize {
    let mut index = from;
    while chars.get(index).is_some_and(|source_char| {
        source_char.value == ',' || crate::segment::is_separator(source_char.value)
    }) {
        index += 1;
    }
    index
}

/// The end of the strict word run that starts at `start`.
///
/// A closer trial reads a strict word, and that read stops at the next
/// `segment::is_separator` character.
#[requires(start <= chars.len())]
#[ensures(start <= ret && ret <= chars.len())]
#[ensures(chars.get(ret).is_none_or(|source_char| crate::segment::is_separator(source_char.value)))]
#[bityzba::expensive_ensures(chars[start..ret].iter().all(|source_char| !crate::segment::is_separator(source_char.value)))]
fn zoi_close_run_end(chars: &[SourceChar], start: usize) -> usize {
    let mut end = start;
    while chars
        .get(end)
        .is_some_and(|source_char| !crate::segment::is_separator(source_char.value))
    {
        end += 1;
    }
    end
}

/// One side of a delimited quote.
///
/// `forward` is the opening side. `separator` is the one word break that
/// this side eats. `separator` is absent when the word has no break character.
/// `quote_bound` is the quote edge. On the opening side the quote starts at
/// `quote_bound`. On the closing side the quote ends at `quote_bound`.
#[invariant(separator.as_ref().is_none_or(|separator| (!*forward || *separator < *quote_bound) && (*forward || *quote_bound <= *separator)))]
#[derive(Debug)]
struct ZoiQuoteEdge {
    forward: bool,
    separator: Option<usize>,
    quote_bound: usize,
}

/// The quote boundary on one side of a `zoi` or `la'o` quote.
///
/// The delimiter eats one word break on the side that faces the quote.
/// A word break is the character that ended the delimiter word in this mode.
/// `segment::is_separator` is a word break in every mode. The set holds
/// whitespace, period characters, and silent separators such as `;` and `!`.
/// In permissive mode a permissive boundary such as `@` is a word break too.
/// A comma is not a word break. Commas between the word and a word break stay
/// with the delimiter. Whitespace on the quote side of that break stays
/// outside the quote.
///
/// When the morphology ends the word and no word break stands there, nothing
/// is eaten. `separator` is absent and `quote_bound` stays at `origin`.
/// A comma with no word break beyond it stays in the payload. The opening side
/// and the closing side both use this walk. `forward` chooses the direction.
///
/// `origin` is the first character after the opening delimiter word, or the
/// first character of the closing delimiter word. `forward` is true on the
/// opening side.
#[requires(origin <= chars.len())]
#[ensures(ret.forward == forward
    && ret.quote_bound <= chars.len()
    && ((forward && origin <= ret.quote_bound) || (!forward && ret.quote_bound <= origin))
    && (ret.separator.is_some() || ret.quote_bound == origin)
    && ret.separator.is_none_or(|separator| separator < chars.len()
        && ((forward && origin <= separator && separator < ret.quote_bound)
            || (!forward && ret.quote_bound <= separator && separator < origin))))]
#[bityzba::expensive_ensures({
    let edge = &ret;
    (|| {
        if edge.forward != forward || edge.quote_bound > chars.len() {
            return false;
        }
        let Some(separator) = edge.separator else {
            // A word break stands after the commas on this side.
            let mut cursor = origin;
            let breaks = loop {
                match quote_edge_char(chars, cursor, forward) {
                    Some(',') => cursor = step_quote_edge(cursor, forward),
                    other => break other.is_some_and(|value| is_quote_word_break(value, permissive)),
                }
            };
            return edge.quote_bound == origin && !breaks;
        };
        if separator >= chars.len() || !is_quote_word_break(chars[separator].value, permissive) {
            return false;
        }
        if forward {
            return separator >= origin
                && chars[origin..separator]
                    .iter()
                    .all(|source_char| source_char.value == ',')
                && chars[separator + 1..edge.quote_bound]
                    .iter()
                    .all(|source_char| source_char.value.is_whitespace())
                && (edge.quote_bound == chars.len() || !chars[edge.quote_bound].value.is_whitespace());
        }
        separator < origin
            && edge.quote_bound <= separator
            && chars[separator + 1..origin]
                .iter()
                .all(|source_char| source_char.value == ',')
            && chars[edge.quote_bound..separator]
                .iter()
                .all(|source_char| source_char.value.is_whitespace())
            && (edge.quote_bound == 0 || !chars[edge.quote_bound - 1].value.is_whitespace())
    })()
})]
fn zoi_quote_edge(
    chars: &[SourceChar],
    origin: usize,
    forward: bool,
    permissive: bool,
) -> ZoiQuoteEdge {
    let mut cursor = origin;
    loop {
        let Some(value) = quote_edge_char(chars, cursor, forward) else {
            return adjacent_zoi_quote_edge(forward, origin);
        };
        if value == ',' {
            cursor = step_quote_edge(cursor, forward);
            continue;
        }
        if !is_quote_word_break(value, permissive) {
            return adjacent_zoi_quote_edge(forward, origin);
        }
        let separator = if forward { cursor } else { cursor - 1 };
        cursor = step_quote_edge(cursor, forward);
        while quote_edge_char(chars, cursor, forward).is_some_and(char::is_whitespace) {
            cursor = step_quote_edge(cursor, forward);
        }
        return new!(ZoiQuoteEdge {
            forward,
            separator: Some(separator),
            quote_bound: cursor,
        });
    }
}

/// True when `value` ends a delimiter word in this mode.
#[requires(true)]
#[ensures(!permissive -> ret == crate::segment::is_separator(value))]
#[ensures(crate::segment::is_separator(value) -> ret)]
#[ensures(value == ',' -> !ret, "a comma is never a word break")]
fn is_quote_word_break(value: char, permissive: bool) -> bool {
    crate::segment::is_separator(value)
        || (permissive && crate::is_permissive_ignorable_character(value))
}

/// The character the edge walk inspects at `cursor`.
#[requires(cursor <= chars.len())]
#[ensures(ret.is_none() || ((forward && cursor < chars.len()) || (!forward && cursor > 0)))]
fn quote_edge_char(chars: &[SourceChar], cursor: usize, forward: bool) -> Option<char> {
    if forward {
        chars.get(cursor).map(|source_char| source_char.value)
    } else if cursor == 0 {
        None
    } else {
        chars.get(cursor - 1).map(|source_char| source_char.value)
    }
}

/// Move one character away from the delimiter word.
#[requires(forward || cursor > 0)]
#[requires(!forward || cursor < usize::MAX)]
#[ensures((forward && ret == cursor + 1) || (!forward && ret + 1 == cursor))]
fn step_quote_edge(cursor: usize, forward: bool) -> usize {
    if forward { cursor + 1 } else { cursor - 1 }
}

/// An edge that eats no word break. The payload bound stays on the word.
#[requires(true)]
#[ensures(ret.separator.is_none() && ret.quote_bound == origin && ret.forward == forward)]
fn adjacent_zoi_quote_edge(forward: bool, origin: usize) -> ZoiQuoteEdge {
    new!(ZoiQuoteEdge {
        forward,
        separator: None,
        quote_bound: origin,
    })
}

/// True when the quote spans sit in order and do not keep edge whitespace.
#[requires(true)]
#[ensures(true)]
fn zoi_quote_span_is_ordered(chars: &[SourceChar], words: &[WordLike]) -> bool {
    let Some((open_end, quote_start, quote_end, close_start)) =
        zoi_quote_span_indexes(chars, words)
    else {
        return false;
    };
    open_end <= quote_start
        && quote_start <= quote_end
        && quote_end <= close_start
        && close_start <= chars.len()
        && (quote_start == quote_end
            || (!chars[quote_start].value.is_whitespace()
                && !chars[quote_end - 1].value.is_whitespace()))
}

/// The stored quote indexes, or nothing when `words` is not one delimited quote.
#[requires(true)]
#[ensures(ret.is_none_or(|(open_end, quote_start, quote_end, close_start)| {
    open_end <= chars.len()
        && quote_start <= chars.len()
        && quote_end <= chars.len()
        && close_start <= chars.len()
}))]
fn zoi_quote_span_indexes(
    chars: &[SourceChar],
    words: &[WordLike],
) -> Option<(usize, usize, usize, usize)> {
    let [word] = words else {
        return None;
    };
    let data!(WordLike::DelimitedNonLojbanQuote {
        opening_delimiter,
        quoted_text,
        closing_delimiter,
        ..
    }) = word.as_data()
    else {
        return None;
    };
    let open_end = opening_delimiter.span().char_end;
    let quote_start = quoted_text.span.char_start;
    let quote_end = quoted_text.span.char_end;
    let close_start = closing_delimiter.span().char_start;
    if open_end > chars.len()
        || quote_start > chars.len()
        || quote_end > chars.len()
        || close_start > chars.len()
    {
        return None;
    }
    Some((open_end, quote_start, quote_end, close_start))
}

#[requires(true)]
#[ensures(true)]
fn pop_previous_word_skipping_y(acc: &mut Vec<StreamUnit>) -> Option<StreamUnit> {
    let mut last_y = None;
    while acc.last().is_some_and(StreamUnit::is_y) {
        last_y = acc.pop();
    }
    acc.pop().or(last_y)
}

#[requires(true)]
#[ensures(ret.is_some() == !acc.is_empty())]
#[ensures(ret.is_none_or(|index| index < acc.len() && acc[index + 1..].iter().all(StreamUnit::is_y)))]
fn previous_word_skipping_y_index(acc: &[StreamUnit]) -> Option<usize> {
    let mut last_y_index = None;
    for (index, token) in acc.iter().enumerate().rev() {
        count_recognition_work!(Eraser, Follow);
        if !token.is_y() {
            return Some(index);
        }
        last_y_index = Some(index);
    }
    last_y_index
}

// The BPFK proposal defines these as selma'o boundaries, so NIhO deliberately
// covers both ni'o and no'i. The boundary word itself remains in the prefix.
const SU_BOUNDARY_SELMAHO: [Selmaho; 4] = [Selmaho::Niho, Selmaho::Lu, Selmaho::Tuhe, Selmaho::To];

#[requires(true)]
#[ensures(ret == word.is_one_of_selmaho(&SU_BOUNDARY_SELMAHO))]
fn is_su_boundary(word: &WordLike) -> bool {
    word.is_one_of_selmaho(&SU_BOUNDARY_SELMAHO)
}

#[requires(true)]
#[ensures(ret <= acc.len())]
#[ensures(ret == 0 || acc[ret - 1].is_su_boundary(), "a nonempty retained prefix ends with the preserved SU boundary")]
#[bityzba::expensive_ensures(ret == acc.iter().rposition(StreamUnit::is_su_boundary).map_or(0, |index| index + 1), "SU retains exactly through the nearest structural boundary")]
fn su_retained_prefix_len(acc: &[StreamUnit]) -> usize {
    for (index, token) in acc.iter().enumerate().rev() {
        count_recognition_work!(Eraser, Follow);
        if token.is_su_boundary() {
            return index + 1;
        }
    }
    0
}

#[requires(true)]
#[ensures((ret == Some(SAMatchTag::Cmevla)) == matches!(word.as_data(), data!(WordLike::PlainWord(word)) if word.kind() == WordKind::Cmevla))]
fn sa_match_tag(word: &WordLike) -> Option<SAMatchTag> {
    match word.as_data() {
        data!(WordLike::PlainWord(word)) => match word.kind() {
            WordKind::Cmavo => word.cmavo().and_then(cmavo_sa_match_tag),
            WordKind::Gismu | WordKind::Lujvo | WordKind::Fuhivla => Some(SAMatchTag::Brivla),
            WordKind::Cmevla => Some(SAMatchTag::Cmevla),
        },
        data!(WordLike::QuotedWord { .. }) | data!(WordLike::SelmahoQuotedWord { .. }) => {
            cmavo_sa_match_tag(Cmavo::Zo)
        }
        data!(WordLike::DelimitedNonLojbanQuote { zoi, .. }) => {
            zoi.cmavo().and_then(cmavo_sa_match_tag)
        }
        data!(WordLike::QuotedWords { .. }) => cmavo_sa_match_tag(Cmavo::Lohu),
        data!(WordLike::ReplacementQuote { runs, .. }) => cmavo_sa_match_tag(
            runs.first()
                .and_then(|run| run.marker.cmavo())
                .unwrap_or(Cmavo::Lehai),
        ),
        data!(WordLike::DelimitedWordQuote { marker, .. }) => {
            marker.cmavo().and_then(cmavo_sa_match_tag)
        }
        data!(WordLike::LerfuWord { .. }) => cmavo_sa_match_tag(Cmavo::By),
        data!(WordLike::ZeiCompound { .. }) => Some(SAMatchTag::Brivla),
    }
}

#[requires(true)]
#[ensures(ret.is_some() == cmavo.primary_selmaho().is_some())]
fn cmavo_sa_match_tag(cmavo: Cmavo) -> Option<SAMatchTag> {
    cmavo.primary_selmaho().map(|_| SAMatchTag::Cmavo(cmavo))
}

#[requires(true)]
#[ensures(ret.is_none_or(|index| index < acc.len() && match (target, acc[index].sa_class()) {
    (SAMatchTag::Cmavo(key), Some(SAMatchTag::Cmavo(candidate))) => Selmaho::ALL.iter().any(|class| class.contains(key) && class.contains(candidate)),
    (_, Some(class)) => class == target,
    _ => false,
}))]
fn find_nth_matching_word_index(
    count: NonZeroUsize,
    target: SAMatchTag,
    acc: &[StreamUnit],
) -> Option<usize> {
    let mut remaining = count.get();
    let mut class_counts = [count.get(); Selmaho::ALL.len()];
    for (index, token) in acc.iter().enumerate().rev() {
        count_recognition_work!(Eraser, Follow);
        match (target, token.sa_class()) {
            (SAMatchTag::Cmavo(key), Some(SAMatchTag::Cmavo(candidate))) => {
                // Each counted reach must share one class with every other
                // reach. Separate PA and SE matches cannot add to one count.
                for (class, left) in Selmaho::ALL.iter().zip(&mut class_counts) {
                    if class.contains(key) && class.contains(candidate) {
                        *left -= 1;
                        if *left == 0 {
                            return Some(index);
                        }
                    }
                }
            }
            (_, Some(class)) if class == target => {
                remaining -= 1;
                if remaining == 0 {
                    return Some(index);
                }
            }
            _ => {}
        }
    }
    None
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn boundary_repeats_diphthong_semivowel_chars(
    prefix: &[char],
    remainder: &[char],
) -> bool {
    let Some(next_index) = next_non_comma_index(remainder, 0) else {
        return false;
    };
    let Some((last_index, last)) = previous_non_comma(prefix, prefix.len()) else {
        return false;
    };
    let semivowel = match base_vowel(last) {
        Some('i') => 'ĭ',
        Some('u') => 'ŭ',
        _ => return false,
    };
    if !matches_diphthong_semivowel(remainder[next_index], semivowel) {
        return false;
    }
    previous_non_comma(prefix, last_index).is_some_and(|(_, previous)| {
        matches!(
            (base_vowel(previous), semivowel),
            (Some('a'), 'ĭ') | (Some('e'), 'ĭ') | (Some('o'), 'ĭ') | (Some('a'), 'ŭ')
        )
    })
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
pub(crate) fn explicit_brivla_stress_is_valid_chars(chars: &[char]) -> bool {
    // A falling diphthong is one nucleus. An acute on either vowel marks it.
    let nuclei = stressable_nucleus_spans(chars);
    let stressed = nuclei
        .iter()
        .filter(|range| syllable_has_explicit_stress(chars, range.start, range.end))
        .map(|range| range.start)
        .collect::<Vec<_>>();
    nuclei
        .iter()
        .rev()
        .nth(1)
        .map(|range| range.start)
        .is_some_and(|penultimate| stressed.as_slice() == [penultimate])
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret.iter().all(|range| range.start < range.end && range.end <= chars.len()))]
fn stressable_nucleus_spans(chars: &[char]) -> Vec<Range<usize>> {
    let mut spans = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == ',' {
            index += 1;
            continue;
        }
        if let Some((stressable, end)) = parse_explicit_stress_nucleus_end(chars, index) {
            if stressable {
                spans.push(index..end);
            }
            index = end;
        } else {
            index += 1;
        }
    }
    spans
}

#[requires(index <= chars.len())]
#[ensures(ret.as_ref().is_none_or(|(found, _)| *found < old(index) && *found < chars.len()))]
fn previous_non_comma(chars: &[char], mut index: usize) -> Option<(usize, char)> {
    while index > 0 {
        index -= 1;
        if chars[index] != ',' {
            return Some((index, chars[index]));
        }
    }
    None
}

#[requires(true)]
#[ensures(ret > 0)]
fn indicator_word_max_length() -> usize {
    static MAX_LENGTH: jbotci_process_table::ProcessTable<usize> =
        jbotci_process_table::ProcessTable::new(|| {
            Cmavo::ALL
                .iter()
                .filter(|cmavo| cmavo.indicator_selmaho().is_some())
                .map(|cmavo| crate::canonical_text_chars(cmavo.canonical_text()).count())
                .max()
                .expect("the cmavo table contains indicators")
        });
    *MAX_LENGTH
}

#[requires(true)]
#[ensures(true)]
fn is_indicator_cmavo_text(text: &str) -> bool {
    Cmavo::from_text(text).is_some_and(|cmavo| cmavo.indicator_selmaho().is_some())
}

#[cfg(test)]
mod tests {

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn breve_views_follow_both_word_edges() {
        let options = MorphologyOptions::default();
        let reader = Segmenter::new("caĭbrĭvla", &options, None);
        let run = reader.checked_normalized_candidate(0, 9).unwrap();
        assert_eq!(run.prefix_text(run.end_boundary()), "caĭbrivla");
        let suffix = reader.checked_normalized_candidate(2, 9).unwrap();
        assert_eq!(suffix.prefix_text(suffix.end_boundary()), "ibrivla");
        let compound = reader.checked_normalized_candidate(3, 9).unwrap();
        assert!(run.contains_view(&compound));
        assert_eq!(compound.prefix_text(compound.end_boundary()), "brivla");
    }
    use super::*;
    use crate::LujvoParseExpectation;
    use crate::PhonotacticDetailKind;
    use bityzba::requires;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recognition_payload_follows_region_lifetimes() {
        use crate::segment::recognition_payload::live;

        let before = live();
        {
            let options = MorphologyOptions::default();
            let segmenter = Segmenter::new("аа mi", &options, None);
            let source_parent = segmenter.checked_normalized_candidate(0, 2).unwrap();
            let source_child = segmenter.checked_normalized_candidate(1, 2).unwrap();
            let replacement_source = segmenter.checked_normalized_candidate(3, 5).unwrap();
            let source_bytes = live().normalized_bytes;
            let char_bytes = std::mem::size_of::<char>();

            let parent = segmenter.open_word_region(0, 2, &source_parent);
            assert_eq!(live().normalized_bytes, source_bytes + 3 * char_bytes);
            // The child is a view of the parent conversion without the
            // inserted apostrophe, so it reads the parent region.
            let child = segmenter.open_word_region(1, 2, &source_child);
            assert!(!child.pop_region);
            assert_eq!(live().normalized_bytes, source_bytes + 3 * char_bytes);
            drop(child);
            assert_eq!(live().normalized_bytes, source_bytes + 3 * char_bytes);
            drop(parent);
            assert_eq!(live().normalized_bytes, source_bytes + 3 * char_bytes);

            let _replacement = segmenter.open_word_region(3, 5, &replacement_source);
            assert_eq!(live().normalized_bytes, source_bytes + 2 * char_bytes);
        }
        assert_eq!(live(), before);

        let _ = crate::segment_words_with_modifiers_recovered("mi klama");
        assert_eq!(live(), before);
    }

    #[test]
    #[should_panic(expected = "region_accepts_suffix(region, query, normalized)")]
    #[requires(true)]
    #[ensures(true)]
    fn shared_cache_rejects_a_different_same_length_view() {
        let options = MorphologyOptions::default();
        let segmenter = Segmenter::new("lo,ba, ku,", &options, None);
        let full = segmenter.checked_normalized_candidate(0, 6).unwrap();
        let suffix = segmenter.checked_normalized_candidate(3, 6).unwrap();
        let unrelated = segmenter.checked_normalized_candidate(7, 10).unwrap();
        let _frame = segmenter.open_word_region(0, 6, &full);
        segmenter.with_shared_cache(3, &suffix, |_, _| ());
        segmenter.with_shared_cache(3, &unrelated, |_, _| ());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn identical_normalized_suffix_retains_the_parent_storage() {
        let options = MorphologyOptions::default();
        let segmenter = Segmenter::new("lo,ba,", &options, None);
        let normalized = segmenter.checked_normalized_candidate(0, 6).unwrap();
        let _region = segmenter.open_word_region(0, 6, &normalized);
        let suffix = segmenter.checked_normalized_candidate(3, 6).unwrap();
        assert!(normalized.contains_view(&suffix));
        assert_eq!(suffix.shared_stripped_start(), 2);
        assert_eq!(suffix.stripped_chars(), &['b', 'a']);
        assert_eq!(suffix.prefix_text(suffix.end_boundary()), "ba,");
        assert_eq!(
            segmenter.checked_normalized_candidate(3, 6).unwrap(),
            suffix
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_child_after_an_inserted_apostrophe_is_a_view_of_the_parent() {
        let options = MorphologyOptions::default();
        let segmenter = Segmenter::new("аа", &options, None);
        let parent_normalized = segmenter.checked_normalized_candidate(0, 2).unwrap();
        let child_normalized = segmenter.checked_normalized_candidate(1, 2).unwrap();
        assert_eq!(parent_normalized.stripped_chars(), &['a', '\'', 'a']);
        // A conversion from the second vowel inserts no apostrophe, so the
        // view leaves it out.
        assert_eq!(child_normalized.stripped_chars(), &['a']);
        assert_eq!(
            child_normalized.prefix_text(child_normalized.end_boundary()),
            "a"
        );
        assert!(parent_normalized.contains_view(&child_normalized));

        let parent = segmenter.open_word_region(0, 2, &parent_normalized);
        let child = segmenter.open_word_region(1, 2, &child_normalized);
        assert!(!child.pop_region);
        segmenter.with_shared_cache(1, &child_normalized, |offset, cache| {
            assert_eq!(cache.chars(), &['a', '\'', 'a']);
            assert_eq!(offset, 2);
        });
        drop(child);
        drop(parent);
        assert_eq!(segmenter.word_region_depth.get(), 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn child_of_another_span_keeps_the_relaxed_parent_region() {
        let options = MorphologyOptions::default();
        let segmenter = Segmenter::new("аа mi", &options, None);
        let parent_normalized = segmenter.checked_normalized_candidate(0, 2).unwrap();
        let child_normalized = segmenter.checked_normalized_candidate(3, 5).unwrap();

        let parent = segmenter.open_word_region(0, 2, &parent_normalized);
        let child = segmenter.open_word_region(3, 5, &child_normalized);
        assert!(child.pop_region);
        drop(child);
        segmenter.with_shared_cache(0, &parent_normalized, |offset, cache| {
            assert_eq!(cache.chars(), &['a', '\'', 'a']);
            assert_eq!(offset, 0);
        });
        drop(parent);
        assert_eq!(segmenter.word_region_depth.get(), 0);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_delimiter_region_cannot_reuse_a_permissive_region() {
        let options = MorphologyOptions::default();
        let mut segmenter = Segmenter::new("mi", &options, None);
        segmenter.boundary_mode = BoundaryMode::Permissive;
        let normalized = segmenter.checked_normalized_candidate(0, 2).unwrap();
        let _region = segmenter.open_word_region(0, 2, &normalized);
        let strict = new!(SourceQuery {
            start: SourcePosition(0),
            end: SourcePosition(2),
            mode: BoundaryMode::Strict,
        });
        let regions = segmenter.word_regions.borrow();
        let permissive = regions.last().unwrap();
        assert!(!region_accepts_suffix(permissive, strict, &normalized));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unfinished_word_start_can_be_retried_after_the_region_closes() {
        let options = MorphologyOptions::default();
        let segmenter = Segmenter::new("mi", &options, None);
        let normalized = segmenter.checked_normalized_candidate(0, 2).unwrap();
        {
            let region = segmenter.open_word_region(0, 2, &normalized);
            let _word_start = region.mark_word_start(0);
        }
        assert_eq!(segmenter.word_region_depth.get(), 0);
        let region = segmenter.open_word_region(0, 2, &normalized);
        assert!(segmenter.finished_word_start(0).is_none());
        region.mark_word_start(0).finish(None);
        assert!(matches!(segmenter.finished_word_start(0), Some(None)));
    }

    #[test]
    #[should_panic(expected = "Pre-condition of with_shared_cache violated")]
    #[requires(true)]
    #[ensures(true)]
    fn shared_cache_rejects_closed_retained_region() {
        let options = MorphologyOptions::default();
        let segmenter = Segmenter::new("mi", &options, None);
        let normalized = segmenter.checked_normalized_candidate(0, 2).unwrap();
        let frame = segmenter.open_word_region(0, 2, &normalized);
        assert!(!frame.pop_region);
        drop(frame);
        assert!(!segmenter.word_regions.borrow().is_empty());

        segmenter.with_shared_cache(0, &normalized, |_, _| ());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_emission_reuses_the_cache_after_an_unspaced_cmavo() {
        let options = MorphologyOptions::default();
        let mut segmenter = Segmenter::new("losamklama", &options, None);
        let (_, owners) = crate::with_recognition_cache_constructions(|| {
            let normalized = segmenter.checked_normalized_candidate(0, 10).unwrap();
            drop(segmenter.open_word_region(0, 10, &normalized));
            let word = segmenter
                .build_word(2, 10, WordKind::Lujvo, "samkláma".to_owned())
                .unwrap();
            assert_eq!(word.phonemes().as_str(), "samkláma");
        });
        assert_eq!(owners, ["losamklama".chars().collect::<Vec<_>>()]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_reused_cache_polls_the_token_of_the_current_request() {
        let letters: Vec<char> = "klama".chars().collect();
        // The first request is already cancelled. A cache that it built
        // holds no result for the word.
        let first = jbotci_interrupt::CancellationSource::new();
        first.cancel();
        let shared = MorphologyRecognitionCache::with_cancellation(&letters, first.token());
        // The second request stays live. Reuse must not poll the first
        // token, so the same cache still finds the word.
        let second = jbotci_interrupt::CancellationSource::new();
        let options = MorphologyOptions::default().with_cancellation(&second.token());
        let words =
            segment_words_with_modifiers_attempt("klama", &options, None, Some(shared.clone()))
                .into_data()
                .result
                .expect("a live request reads the reused cache");
        assert_eq!(words.len(), 1);
        // Only the token of this request trips, and it trips after the
        // region has taken the reused cache. The segmenter stops at
        // its own poll under both designs, so this block reads the
        // region cache itself. Without the rebind, that cache still
        // polls the token that built it and never stops.
        let shared = MorphologyRecognitionCache::with_cancellation(
            &letters,
            jbotci_interrupt::CancellationToken::never(),
        );
        let request = jbotci_interrupt::CancellationSource::new();
        let options = MorphologyOptions::default().with_cancellation(&request.token());
        let mut segmenter = Segmenter::new("klama", &options, None);
        segmenter.warm_caches = vec![shared];
        let normalized = segmenter.checked_normalized_candidate(0, 5).unwrap();
        let region = segmenter.open_word_region(0, 5, &normalized);
        request.cancel();
        segmenter.with_shared_cache(0, &normalized, |_, cache| {
            assert!(
                cache.is_cancelled(),
                "the reused cache must poll the token of the current request"
            );
        });
        drop(region);
    }

    #[cfg(feature = "expensive_contracts")]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reference_walk_scan_polls_are_uninstrumented() {
        let (token, seen) = jbotci_interrupt::CancellationToken::counting();
        let options = MorphologyOptions::default().with_cancellation(&token);
        let segmenter = Segmenter::new("", &options, None);
        let before = seen.load(std::sync::atomic::Ordering::Relaxed);
        assert!(crate::segment::reference_checks::compare(|| {
            assert!(!segmenter.scan_is_cancelled());
            true
        }));
        assert_eq!(seen.load(std::sync::atomic::Ordering::Relaxed), before);
    }

    #[requires(true)]
    #[ensures(ret.trace.includes(TracePhase::Morphology))]
    fn traced_morphology_options() -> MorphologyOptions {
        MorphologyOptions::default().with_trace_options(jbotci_diagnostics::TraceOptions::enabled(
            TraceLevel::Detailed,
            None,
            TracePhase::Morphology,
            jbotci_diagnostics::DEFAULT_TRACE_LIMIT,
        ))
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_trace_selection_keeps_strict_success_or_interruption() {
        let source = "mi klama";
        let cancellation = jbotci_interrupt::CancellationSource::new();
        let options = traced_morphology_options().with_cancellation(&cancellation.token());
        for interrupted in [false, true] {
            if interrupted {
                cancellation.cancel();
            }
            let strict = Segmenter::new(source, &options, None).segment_attempt();
            let fallback = Segmenter::new(source, &options, None).segment_recovered_attempt();
            let actual =
                crate::segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
                    source, &options, None,
                );
            assert!(strict.trace.is_some());
            assert!(fallback.trace.is_some());
            assert_ne!(strict.trace, fallback.trace);
            assert_eq!(strict.result.is_err(), interrupted);
            assert_eq!(actual.result.was_interrupted(), interrupted);
            assert_eq!(actual.trace, strict.trace);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_trace_selection_replaces_strict_segmentation_or_dialect_failure() {
        let options = traced_morphology_options();
        let dialect =
            jbotci_dialect::parse_dialect_definition("((mi -> do do do do) (do -> ko ko ko ko))")
                .expect("dialect");
        let dialect_options = options.clone().with_dialect_definition(&dialect);
        for (source, options) in [("mi aa klama", &options), ("mi klama", &dialect_options)] {
            let strict = crate::segment_words_with_modifiers_with_options_and_source_id_attempt(
                source, options, None,
            );
            assert!(strict.result.is_err(), "{source}");
            if source == "mi klama" {
                assert!(matches!(
                    &strict.result,
                    Err(MorphologyError::DialectExpansion(_))
                ));
            }
            let expected = Segmenter::new(source, options, None).segment_recovered_attempt();
            let actual =
                crate::segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
                    source, options, None,
                );
            assert!(!actual.result.errors.is_empty(), "{source}");
            assert!(!actual.result.was_interrupted(), "{source}");
            assert!(expected.trace.is_some(), "{source}");
            assert_ne!(expected.trace, strict.trace, "{source}");
            assert_eq!(actual.trace, expected.trace, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_trace_selection_keeps_the_interrupted_recovery_attempt() {
        use std::sync::atomic::Ordering;

        let source = "mi aa klama";
        let options = traced_morphology_options();
        let (counting, seen) = jbotci_interrupt::CancellationToken::counting();
        let strict = Segmenter::new(source, &options.clone().with_cancellation(&counting), None)
            .segment_attempt();
        assert!(
            strict
                .result
                .as_ref()
                .is_err_and(|error| !error.is_interrupted())
        );
        // Both token constructors take one clear load. The next load after
        // strict segmentation is the recovery attempt's first stop check.
        let tripped =
            jbotci_interrupt::CancellationToken::trip_after_checks(seen.load(Ordering::Relaxed));
        let actual =
            crate::segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
                source,
                &options.clone().with_cancellation(&tripped),
                None,
            );
        let cancelled = jbotci_interrupt::CancellationSource::new();
        cancelled.cancel();
        let expected = Segmenter::new(source, &options.with_cancellation(&cancelled.token()), None)
            .segment_recovered_attempt();
        assert!(expected.result.was_interrupted());
        assert!(actual.result.was_interrupted());
        assert!(expected.trace.is_some());
        assert_ne!(expected.trace, strict.trace);
        assert_eq!(actual.trace, expected.trace);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_nested_indicator_check_reads_the_candidate_frame() {
        // Round 12 of #1130: every boundary of a candidate counts from the
        // candidate start. The nested indicator check of `cmavo_boundary_ok`
        // used to count positions from the inner start (`index`) in a table
        // that counts from the candidate start, so it read the wrong slice.
        // No full input is known where that changed a result (the review
        // sweep ran 10,321 vowel-initial cmavo chains with the same output on
        // main), so this test pins the frame rule at the slice level, where
        // the old frame gives another slice.
        let text = "uiuado";
        let chars = crate::segment::normalize_source_chars(
            text.chars().enumerate(),
            &crate::MorphologyOptions::default(),
        );
        let candidate = NormalizedCandidate::from_normalized_source_chars(6, chars);
        let (index, end) = (2, 4);
        let to = candidate.boundary_at(end).expect("a boundary after `ua`");
        // The rest of the candidate after `uiua` is `do`.
        assert_eq!(candidate.text_between(to, candidate.end_boundary()), "do");
        // The old frame took the slice from `end - index` to
        // `candidate_end - index`, which is `ua`, not the rest after `end`.
        let old_from = candidate.boundary_at(end - index).expect("boundary");
        let old_to = candidate.boundary_at(6 - index).expect("boundary");
        assert_eq!(candidate.text_between(old_from, old_to), "ua");
        // The indicator from `index` to `end` is `ua`, read in the frame of
        // the candidate start.
        let from = candidate.boundary_at(index).expect("a boundary after `ui`");
        assert_eq!(candidate.text_between(from, to), "ua");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn replacement_quote_span_mapper_reports_reordered_markers() {
        let words = crate::segment_words_with_modifiers("lo'ai mi le'ai").expect("quote");
        for reorder_bytes in [true, false] {
            let result = crate::map_word_like_spans(words[0].clone(), &|span| {
                if span.char_start == 9 {
                    let byte_start = if reorder_bytes { 0 } else { span.byte_start };
                    let byte_end = if reorder_bytes { 5 } else { span.byte_end };
                    let char_start = if reorder_bytes { span.char_start } else { 0 };
                    let char_end = if reorder_bytes { span.char_end } else { 5 };
                    SourceSpan::new(
                        span.source_id.clone(),
                        byte_start,
                        byte_end,
                        char_start,
                        char_end,
                    )
                    .map_err(|error| error.to_string())
                } else {
                    Ok(span)
                }
            });
            assert!(
                result.is_err(),
                "the mapper must reject reordered {} spans",
                if reorder_bytes { "byte" } else { "character" },
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn span_mapper_reports_unordered_input_word() {
        let mi = Word::from_kind(
            WordKind::Cmavo,
            Phonemes::from_canonical("mi".to_owned()).expect("cmavo phonemes"),
            SourceSpan::new(None, 0, 2, 0, 2).expect("span"),
        );
        let bu = Word::from_kind(
            WordKind::Cmavo,
            Phonemes::from_canonical("bu".to_owned()).expect("cmavo phonemes"),
            SourceSpan::new(None, 1, 3, 1, 3).expect("span"),
        );
        let letter = WordLike::letter(WordLike::bare(mi), bu);
        let result = crate::map_word_like_spans(letter, &|span| Ok(span));
        assert!(
            matches!(result, Err(ref message) if !message.is_empty()),
            "{result:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn span_mapper_reports_collapsed_spans() {
        let collapsed = SourceSpan::new(None, 0, 2, 0, 2).expect("span");
        for source in [
            "zo mi",
            "ma'oi zo",
            "lo'u mi le'u",
            "la'oi mi",
            "a bu",
            "mi zei do",
        ] {
            let words = crate::segment_words_with_modifiers(source).expect("words");
            if source == "la'oi mi" {
                assert!(
                    matches!(
                        words[0].as_data(),
                        data!(WordLike::DelimitedWordQuote { .. })
                    ),
                    "{source} must build a DelimitedWordQuote: {:?}",
                    words[0]
                );
            }
            let result = crate::map_word_like_spans(words[0].clone(), &|_| Ok(collapsed.clone()));
            assert!(
                matches!(result, Err(ref message) if !message.is_empty()),
                "{source}: {result:?}"
            );
            if source == "la'oi mi" {
                // The verbatim is 2 characters, so the collapsed span passes
                // the length check and the word reaches the final order check.
                assert!(
                    matches!(result, Err(ref message) if message == "Source spans in the mapped word are out of order."),
                    "{source}: {result:?}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn span_mapper_reports_reversed_zoi_delimiters() {
        let words = crate::segment_words_with_modifiers("zoi gy. foo .gy").expect("quote");
        let spans = words[0].source_spans();
        let opening = (*spans[1]).clone();
        let closing = (*spans[3]).clone();
        let result = crate::map_word_like_spans(words[0].clone(), &|span| {
            if span == opening {
                Ok(closing.clone())
            } else if span == closing {
                Ok(opening.clone())
            } else {
                Ok(span)
            }
        });
        assert!(
            matches!(result, Err(ref message) if !message.is_empty()),
            "{result:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn span_mapper_reports_empty_word_span() {
        let words = crate::segment_words_with_modifiers("mi").expect("word");
        let empty = SourceSpan::new(None, 0, 0, 0, 0).expect("span");
        let result = crate::map_word_like_spans(words[0].clone(), &|_| Ok(empty.clone()));
        assert!(
            matches!(result, Err(ref message) if !message.is_empty()),
            "{result:?}"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn replacement_quote_json_rejects_wrong_markers_and_nested_quotes() {
        let words = crate::segment_words_with_modifiers("lo'ai mi le'ai").expect("quote");
        let original = serde_json::to_value(&words[0]).expect("serialize");
        let mut wrong_close = original.clone();
        wrong_close["ReplacementQuote"]["lehai"] =
            original["ReplacementQuote"]["runs"][0]["marker"].clone();
        assert!(serde_json::from_value::<WordLike>(wrong_close).is_err());
        let mut nested_quote = original.clone();
        nested_quote["ReplacementQuote"]["runs"][0]["words"][0]["word"] = original;
        assert!(serde_json::from_value::<WordLike>(nested_quote).is_err());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unfinished_replacement_fault_keeps_its_anchor_and_detail() {
        for marker in ["lo'ai", "sa'ai"] {
            let source = format!("mi {marker}");
            let error = segment_words_with_modifiers_attempt(
                &source,
                &MorphologyOptions::default(),
                None,
                None,
            )
            .into_data()
            .result
            .expect_err("a surviving unfinished quote is a fault");
            assert_invalid_error(
                &error,
                MorphologyErrorKind::ExpectedWord,
                8,
                8,
                Some(MorphologyContextKind::ReplacementQuote),
            );
            assert_eq!(
                invalid_error_detail(&error),
                Some(&new!(MorphologyErrorDetail::ExpectedWord {
                    expected: ExpectedWordDetailKind::ReplacementClose
                }))
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn failed_replacement_probe_discards_unconsumed_advice() {
        let dialect =
            jbotci_dialect::parse_dialect_definition("(+permissive-lexer)").expect("dialect");
        let options = MorphologyOptions::default().with_dialect_definition(&dialect);
        let attempt =
            segment_words_with_modifiers_attempt("lo'ai si fa'o @namzi", &options, None, None)
                .into_data();
        assert!(attempt.result.expect("SI erases the fault").is_empty());
        assert!(
            attempt.warnings.is_empty(),
            "the quote probe must not retain warnings after active FAhO"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn replacement_quote_roundtrips_and_maps_each_raw_span() {
        let words = crate::segment_words_with_modifiers("lo'ai mi sa'ai do le'ai")
            .expect("replacement quote");
        assert_eq!(words.len(), 1);
        let word = words.into_iter().next().expect("one quote");
        let json = serde_json::to_string(&word).expect("serialize");
        let roundtrip: WordLike = serde_json::from_str(&json).expect("deserialize");
        assert_eq!(word, roundtrip);
        let mapped = crate::map_word_like_spans(word.clone(), &|span| {
            Ok(span.with_data(data! { source_id: Some(SourceId("mapped".to_owned())) }))
        })
        .expect("map spans");
        assert!(
            mapped
                .source_spans()
                .iter()
                .all(|span| span.source_id.as_ref().is_some_and(|id| id.0 == "mapped"))
        );
        assert!(crate::word_like_syntax_eq(&word, &mapped));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn segments_ordinary_sentence() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "mi klama do",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid morphology");

        assert_eq!(bare_phonemes(&words), ["mi", "kláma", "do"]);
        assert_eq!(bare_span(&words[1]).map(|span| span.byte_start), Some(3));
        assert_eq!(bare_span(&words[1]).map(|span| span.byte_end), Some(8));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn segments_adjacent_cmavo_and_brivla() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "coimi miklama lonublanu coicai",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid morphology");

        assert_eq!(
            bare_phonemes(&words),
            [
                "coĭ", "mi", "mi", "kláma", "lo", "nu", "blánu", "coĭ", "caĭ"
            ]
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn explicit_stress_disambiguates_brivla_before_adjacent_cmavo() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "KLAmami",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid morphology");

        assert_eq!(bare_phonemes(&words), ["kláma", "mi"]);
        assert_eq!(bare_span(&words[0]).map(|span| span.byte_end), Some(5));
        assert_eq!(bare_span(&words[1]).map(|span| span.byte_start), Some(5));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn unstressed_brivla_prefix_does_not_split_before_adjacent_cmavo() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "klamami",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid morphology");

        assert_eq!(bare_phonemes(&words), ["klamámi"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejects_forbidden_consonant_pairs_inside_fuhivla_shapes() {
        let cases = [
            ("basza", MorphologyErrorKind::VoicingMismatch, 2, 4),
            ("lapda", MorphologyErrorKind::VoicingMismatch, 2, 4),
            ("basca", MorphologyErrorKind::ForbiddenConsonantPair, 2, 4),
            ("najza", MorphologyErrorKind::ForbiddenConsonantPair, 2, 4),
        ];

        for (source, expected_kind, expected_start, expected_end) in cases {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect_err("forbidden consonant pairs must reject the word");
            assert_invalid_error(
                &error,
                expected_kind,
                expected_start,
                expected_end,
                Some(MorphologyContextKind::Fuhivla),
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mz_relaxation_accepts_gismu_shape_with_warning() {
        let attempt = segment_words_with_modifiers_attempt(
            "namzi",
            &MorphologyOptions::default(),
            None,
            None,
        );
        let data = attempt.into_data();
        let words = data
            .result
            .expect("MZ relaxation should permit gismu shape");

        assert_eq!(bare_phonemes(&words), ["námzi"]);
        assert_eq!(data.warnings.len(), 1);
        assert_eq!(data.warnings[0].kind, MorphologyWarningKind::ExperimentalMz);
        assert_eq!(data.warnings[0].char_start, 2);
        assert_eq!(data.warnings[0].char_end, 4);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mz_relaxation_accepts_lujvo_boundary_with_warning() {
        let attempt = segment_words_with_modifiers_attempt(
            "kamzifre",
            &MorphologyOptions::default(),
            None,
            None,
        );
        let data = attempt.into_data();
        let words = data
            .result
            .expect("MZ relaxation should permit lujvo boundary");

        assert_eq!(bare_phonemes(&words), ["kamzífre"]);
        assert_eq!(data.warnings.len(), 1);
        assert_eq!(data.warnings[0].kind, MorphologyWarningKind::ExperimentalMz);
        assert_eq!(data.warnings[0].char_start, 2);
        assert_eq!(data.warnings[0].char_end, 4);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn mz_relaxation_does_not_make_mz_an_initial_pair() {
        assert!(crate::segment::classify_word("mzai").is_none());
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cgv_relaxation_does_not_turn_invalid_lujvo_like_forms_into_fuhivla() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "language",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("CgV relaxation must not bypass fu'ivla shape parsing");

        assert_invalid_error(&error, MorphologyErrorKind::UnrecognizedWord, 0, 8, None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn xlaglymlu_reports_invalid_lujvo_after_rafsi_string_prefix() {
        // `a` in `xla` is stressed. `gly` has a y nucleus and does not count.
        // `mlu` is the one counted syllable that follows.
        // `stressed_y_less_rafsi` matches `xla`. The tail is not a short final.
        // `slinkuhi <- !rafsi_string consonant rafsi_string` does not match.
        // Camxes rejects the word as a foreign word.
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "xlaglymlu",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("rafsi-string prefix should fail as invalid lujvo");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::InvalidLujvo,
            0,
            9,
            Some(MorphologyContextKind::Lujvo),
        );
        let expected = new!(MorphologyErrorDetail::InvalidLujvo {
            parsed_prefix: Some("xla".to_owned()),
            rafsi_start: 0,
            expected: LujvoParseExpectation::ShortFinalRafsi,
            ends_on_y: false,
        });
        assert_eq!(invalid_error_detail(&error), Some(&expected));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_lujvo_neighbors_remain_valid() {
        let xlagymlu = crate::segment_words_with_modifiers_with_options_and_source_id(
            "xlagymlu",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid lujvo with y-hyphen");
        let laglymlu = crate::segment_words_with_modifiers_with_options_and_source_id(
            "laglymlu",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid lujvo without leading x");

        assert_eq!(
            bare_word(&xlagymlu[0]).expect("bare word").kind(),
            WordKind::Lujvo
        );
        assert_eq!(
            bare_word(&laglymlu[0]).expect("bare word").kind(),
            WordKind::Lujvo
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lujvo_can_end_with_fuhivla_core_after_y_hyphen() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "pirytorveki jetcybolxada",
            &MorphologyOptions::default(),
            None,
        )
        .expect("lujvo may end with a fu'ivla core");

        assert_eq!(bare_phonemes(&words), ["pirytorvéki", "jetcybolxáda"]);
        assert_eq!(words.len(), 2);
        assert_eq!(
            bare_word(&words[0]).expect("bare word").kind(),
            WordKind::Lujvo
        );
        assert_eq!(
            bare_word(&words[1]).expect("bare word").kind(),
            WordKind::Lujvo
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn final_fuhivla_lujvo_core_is_decomposed_as_rafsi_part() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "jetcybolxada",
            &MorphologyOptions::default(),
            None,
        )
        .expect("lujvo may end with a fu'ivla core");
        let parts = bare_word(&words[0])
            .expect("bare word")
            .lujvo_parts()
            .expect("lujvo parts");
        let part_texts = parts
            .iter()
            .map(|part| part.phonemes().as_str())
            .collect::<Vec<_>>();

        assert_eq!(part_texts, ["jetc", "y", "bolxáda"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn standard_rafsi_string_is_not_swallowed_as_extended_initial_rafsi() {
        let cases = [
            ("malkalcykelci", &["mal", "kalc", "y", "kélci"][..]),
            (
                "bacyselfancykanji",
                &["bac", "y", "sel", "fanc", "y", "kánji"][..],
            ),
            (
                "nalselmorjyvalsi",
                &["nal", "sel", "morj", "y", "válsi"][..],
            ),
            ("li'orklirysilna", &["li'o", "r", "klir", "y", "sílna"][..]),
            ("cavgauri'i", &["cav", "gaŭ", "rí'i"][..]),
            ("selgu'era'a", &["sel", "gu'e", "rá'a"][..]),
            ("sornairauci'e", &["sor", "naĭ", "raŭ", "cí'e"][..]),
            ("tcevlimaurempre", &["tce", "vli", "maŭ", "rém", "pre"][..]),
            ("xanjairinsa", &["xan", "jaĭ", "rínsa"][..]),
            (
                "kalca'osrumu'askakemsloskajavburjoiri'o",
                &[
                    "kal", "ca'o", "sru", "mu'a", "ska", "kem", "slo", "ska", "jav", "bur", "joĭ",
                    "rí'o",
                ][..],
            ),
        ];

        for (word, expected_parts) in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                word,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{word} should parse as lujvo: {error}"));
            assert_lujvo_part_texts(word, &words, expected_parts);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn vowel_initial_words_require_pause_at_word_boundary() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "mi lea klama",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("vowel-initial word without pause should fail");
        assert_invalid_error(
            &error,
            MorphologyErrorKind::VowelHiatus,
            4,
            6,
            Some(MorphologyContextKind::Fuhivla),
        );

        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "mi le .a klama",
            &MorphologyOptions::default(),
            None,
        )
        .expect("pause before vowel-initial word should parse");
        assert_eq!(bare_phonemes(&words), ["mi", "le", "a", "kláma"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn glide_onset_cmavo_chains_do_not_require_pause() {
        let cases = [
            ("ueui", &["ŭe", "ŭi"][..]),
            ("uiii", &["ŭi", "ĭi"][..]),
            ("u'eui", &["u'e", "ŭi"][..]),
            ("oiuinai", &["oĭ", "ŭi", "naĭ"][..]),
        ];

        for (source, expected) in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{source} should parse as cmavo chain: {error}"));
            assert_eq!(bare_phonemes(&words), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indicator_boundary_chains_keep_the_indicator_and_the_following_ui() {
        // `fu'e`, `fu'o`, and `da'o` stay separate from a following UI word.
        // The pause in the vlasei line comes from that boundary.
        let cases = [
            ("fu'eui", &["fu'e", "ŭi"][..]),
            ("fu'oui", &["fu'o", "ŭi"][..]),
            ("da'oui", &["da'o", "ŭi"][..]),
        ];

        for (source, expected) in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{source} should parse as an indicator chain: {error}"));
            assert_eq!(bare_phonemes(&words), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn indicator_chains_still_require_pause_before_vowel_nucleus() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "ju'ou'i mi zasti",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("UI followed by vowel-nucleus UI should require a pause");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::InvalidApostrophe,
            2,
            3,
            Some(MorphologyContextKind::Fuhivla),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn extended_final_lujvo_rafsi_cores_parse_as_lujvo() {
        let cases = [
            ("aktyiismu", &["akt", "y", "iismu"][..]),
            ("gimyiismu", &["gim", "y", "iismu"][..]),
            ("gismyiismu", &["gism", "y", "iismu"][..]),
            ("fuly'ismu", &["ful", "y'", "ismu"][..]),
            ("tcenelyiismu", &["tce", "nel", "y", "iismu"][..]),
            ("itku'ilybau", &["itku'il", "y", "baŭ"][..]),
            ("jinrcaibyca'u", &["jinrcaib", "y", "ca'u"][..]),
            ("sezborsigmysmi", &["sez", "bor", "sigm", "y", "smi"][..]),
            ("splurtakni'yxau", &["splurtakni", "'y", "xaŭ"][..]),
            ("terkraunydze", &["terkraun", "y", "dze"][..]),
        ];

        for (word, expected_parts) in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                word,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{word} should parse as lujvo: {error}"));
            assert_lujvo_part_texts(word, &words, expected_parts);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn jvot3_extension_only_lujvo_forms_remain_invalid() {
        for word in [
            "kerly'u'u'ykerlo",
            "rly'u'u'ykerlo",
            "kerlyfa'u'ukerlo",
            "xlastmlu",
            "xlastymlu",
            "sincyrboua",
        ] {
            assert!(
                crate::segment_words_with_modifiers_with_options_and_source_id(
                    word,
                    &MorphologyOptions::default(),
                    None
                )
                .is_err(),
                "{word} should remain invalid"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn camxes_std_prefers_cmavo_when_cvc_y_guard_does_not_apply() {
        let cases = [
            (
                "fa'u'yiismu",
                &["fa'u'y", "ĭísmu"][..],
                &[WordKind::Cmavo, WordKind::Fuhivla][..],
            ),
            (
                "le'yia",
                &["le'y", "ĭa"][..],
                &[WordKind::Cmavo, WordKind::Cmavo][..],
            ),
        ];

        for (source, expected_phonemes, expected_kinds) in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| {
                panic!("camxes-std parses {source} as adjacent words: {error}")
            });

            assert_eq!(bare_phonemes(&words), expected_phonemes, "{source}");
            assert_eq!(words.len(), expected_kinds.len(), "{source}");
            for (word, expected_kind) in words.iter().zip(expected_kinds.iter()) {
                assert_eq!(
                    bare_word(word).expect("bare word").kind(),
                    *expected_kind,
                    "{source}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn camxes_std_keeps_rafsi_string_lujvo_before_cmavo_prefixes() {
        let cases = [
            ("jbagri", &["jba", "gri"][..]),
            ("lojbaugri", &["loj", "bau", "gri"][..]),
            ("lojbauske", &["loj", "bau", "ske"][..]),
            ("leismu", &["lei", "smu"][..]),
            ("pacraistu", &["pac", "rai", "stu"][..]),
            ("pavroipli", &["pav", "roi", "pli"][..]),
            ("pazvaufli", &["paz", "vau", "fli"][..]),
            ("ricfoiske", &["ric", "foi", "ske"][..]),
            ("soigri", &["soi", "gri"][..]),
            ("cmali'i", &["cma", "lí'i"][..]),
            ("nelcu'a", &["nel", "cú'a"][..]),
            ("reirsisku", &["reĭ", "r", "sísku"][..]),
            ("befti'e", &["bef", "tí'e"][..]),
            (
                "jimtu'uci'eselri'u",
                &["jim", "tu'u", "ci'e", "sel", "rí'u"][..],
            ),
        ];

        for (word, expected_parts) in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                word,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{word} should parse as one lujvo: {error}"));
            assert_lujvo_part_texts(word, &words, expected_parts);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn garden_path_words_parse_as_fuhivla_not_lujvo() {
        let cases = [
            ("pudlu'avalsi'ipo'ato", "pudlu'avalsi'ipo'áto"),
            ("pudlu'avalsipatlu", "pudlu'avalsipátlu"),
            ("pudlu'avalsi'ipo", "pudlu'avalsi'ípo"),
            ("pudlu'ipo'ato", "pudlu'ipo'áto"),
            ("pudlu'avalsi'apo'ato", "pudlu'avalsi'apo'áto"),
            ("le'i'ismu", "le'i'ísmu"),
        ];

        for (word, expected_phonemes) in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                word,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{word} should parse as fu'ivla: {error}"));
            assert_eq!(bare_phonemes(&words), [expected_phonemes], "{word}");
            assert_eq!(
                bare_word(&words[0]).expect("bare word").kind(),
                WordKind::Fuhivla,
                "{word}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn xazdmru_term_is_valid_but_named_shape_rejects() {
        assert!(
            crate::segment_words_with_modifiers_with_options_and_source_id(
                "xazdmru",
                &MorphologyOptions::default(),
                None
            )
            .is_err(),
            "the named xazdmru shape should reject"
        );

        let filled_lujvo = crate::segment_words_with_modifiers_with_options_and_source_id(
            "xazdymru",
            &MorphologyOptions::default(),
            None,
        )
        .expect("y-filled xazdmru form should parse");
        assert_eq!(
            bare_word(&filled_lujvo[0]).expect("bare word").kind(),
            WordKind::Lujvo
        );

        let term_words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "valrxazdomru",
            &MorphologyOptions::default(),
            None,
        )
        .expect("term for xazdmru words should remain valid");
        assert_eq!(
            bare_word(&term_words[0]).expect("bare word").kind(),
            WordKind::Fuhivla
        );

        let camxes_accepted_control =
            crate::segment_words_with_modifiers_with_options_and_source_id(
                "cidjmru",
                &MorphologyOptions::default(),
                None,
            )
            .expect("camxes-std accepts this missing-y-looking fu'ivla");
        assert_eq!(
            bare_word(&camxes_accepted_control[0])
                .expect("bare word")
                .kind(),
            WordKind::Fuhivla
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rafsi_string_lookahead_keeps_stress_context_for_fuhivla() {
        let cases = [
            ("traduko", "tradúko"),
            ("nargile", "nargíle"),
            ("spitaki", "spitáki"),
            ("krokodilo", "krokodílo"),
            ("slakabu", "slakábu"),
            ("citkakei", "citkákeĭ"),
            ("jbomriluliste", "jbomrilulíste"),
        ];

        for (word, expected_phonemes) in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                word,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{word} should parse as fu'ivla: {error}"));
            assert_eq!(bare_phonemes(&words), [expected_phonemes], "{word}");
            assert_eq!(
                bare_word(&words[0]).expect("bare word").kind(),
                WordKind::Fuhivla,
                "{word}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn garden_path_contrasts_keep_camxes_word_boundaries() {
        let pudlu_avalsi = crate::segment_words_with_modifiers_with_options_and_source_id(
            "pudlu'avalsi",
            &MorphologyOptions::default(),
            None,
        )
        .expect("prefix contrast should remain a lujvo");
        assert_lujvo_part_texts("pudlu'avalsi", &pudlu_avalsi, &["pud", "lu'a", "válsi"]);

        let piryto = crate::segment_words_with_modifiers_with_options_and_source_id(
            "piryto",
            &MorphologyOptions::default(),
            None,
        )
        .expect("shorter form should split as cmavo");
        assert_eq!(bare_phonemes(&piryto), ["pi", "ry", "to"]);
        assert!(
            piryto
                .iter()
                .all(|word| { bare_word(word).is_some_and(|word| word.kind() == WordKind::Cmavo) })
        );

        let pirytoi = crate::segment_words_with_modifiers_with_options_and_source_id(
            "pirytoi",
            &MorphologyOptions::default(),
            None,
        )
        .expect("final rafsi should force lujvo recognition");
        assert_lujvo_part_texts("pirytoi", &pirytoi, &["pír", "y", "toĭ"]);

        let leiismu = crate::segment_words_with_modifiers_with_options_and_source_id(
            "leiismu",
            &MorphologyOptions::default(),
            None,
        )
        .expect("glide-initial fu'ivla after cmavo should not require a pause");
        assert_eq!(bare_phonemes(&leiismu), ["le", "ĭísmu"]);
        assert_eq!(
            bare_word(&leiismu[0]).expect("bare word").kind(),
            WordKind::Cmavo
        );
        assert_eq!(
            bare_word(&leiismu[1]).expect("bare word").kind(),
            WordKind::Fuhivla
        );

        let split_cases = [
            (
                "coicai",
                &["coĭ", "caĭ"][..],
                &[WordKind::Cmavo, WordKind::Cmavo][..],
            ),
            (
                "soisai",
                &["soĭ", "saĭ"][..],
                &[WordKind::Cmavo, WordKind::Cmavo][..],
            ),
            (
                "bausai",
                &["baŭ", "saĭ"][..],
                &[WordKind::Cmavo, WordKind::Cmavo][..],
            ),
            (
                "bauismu",
                &["ba", "ŭísmu"][..],
                &[WordKind::Cmavo, WordKind::Fuhivla][..],
            ),
            (
                "soibroda",
                &["soĭ", "bróda"][..],
                &[WordKind::Cmavo, WordKind::Gismu][..],
            ),
        ];
        for (source, expected_phonemes, expected_kinds) in split_cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{source} should split: {error}"));
            assert_eq!(bare_phonemes(&words), expected_phonemes, "{source}");
            for (word, expected_kind) in words.iter().zip(expected_kinds) {
                assert_eq!(
                    bare_word(word).expect("bare word").kind(),
                    *expected_kind,
                    "{source}"
                );
            }
        }

        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "jbaugri",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("suffix-only fu'ivla garden path should reject");
        assert_invalid_error(
            &error,
            MorphologyErrorKind::Slinkuhi,
            0,
            7,
            Some(MorphologyContextKind::Fuhivla),
        );

        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "xlastymlu",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("rafsi-string prefix should not be repaired into a fu'ivla rafsi lujvo");
        assert_invalid_error(
            &error,
            MorphologyErrorKind::InvalidLujvo,
            0,
            9,
            Some(MorphologyContextKind::Lujvo),
        );
        // `a` in `xla` is stressed. `sty` does not count. `mlu` is one syllable.
        // The tail after `xla` is not a short final rafsi.
        let expected = new!(MorphologyErrorDetail::InvalidLujvo {
            parsed_prefix: Some("xla".to_owned()),
            rafsi_start: 0,
            expected: LujvoParseExpectation::ShortFinalRafsi,
            ends_on_y: false,
        });
        assert_eq!(invalid_error_detail(&error), Some(&expected));

        assert!(
            crate::segment_words_with_modifiers_with_options_and_source_id(
                "le'iismu",
                &MorphologyOptions::default(),
                None
            )
            .is_err(),
            "missing apostrophe must not be repaired into either neighboring garden-path shape"
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stressed_canonical_lujvo_parts_use_unstressed_shape_ranges() {
        let cases = [
            ("toltcusatydja", &["tol", "tcu", "sát", "y", "dja"][..]),
            ("tercipygau", &["ter", "cíp", "y", "gaŭ"][..]),
        ];

        for (word, expected_parts) in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                word,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{word} should parse as lujvo: {error}"));
            assert_lujvo_part_texts(word, &words, expected_parts);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn slinkuhi_reports_fuhivla_context() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "xlamkai",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("slinku'i form should fail");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::Slinkuhi,
            0,
            7,
            Some(MorphologyContextKind::Fuhivla),
        );
        let expected = new!(MorphologyErrorDetail::Slinkuhi);
        assert_eq!(invalid_error_detail(&error), Some(&expected));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fuhivla_y_rejection_reports_y_specific_detail() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "jgruyta",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("fu'ivla candidate with y should fail");

        assert_invalid_error(&error, MorphologyErrorKind::UnrecognizedWord, 0, 7, None);
        assert_eq!(invalid_error_detail(&error), None);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cgv_relaxation_accepts_fuhivla_glide_onset_with_warning() {
        let attempt = segment_words_with_modifiers_attempt(
            "atkuila",
            &MorphologyOptions::default(),
            None,
            None,
        );
        let data = attempt.into_data();
        let words = data
            .result
            .expect("CgV relaxation should permit fu'ivla glide onset");

        assert_eq!(bare_phonemes(&words), ["atkŭíla"]);
        assert_eq!(
            bare_word(&words[0]).expect("bare word").kind(),
            WordKind::Fuhivla
        );
        assert_eq!(data.warnings.len(), 1);
        assert_eq!(
            data.warnings[0].kind,
            MorphologyWarningKind::ExperimentalCgv
        );
        assert_eq!(data.warnings[0].char_start, 2);
        assert_eq!(data.warnings[0].char_end, 5);
        assert_eq!(data.warnings[0].text, "kui");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cgv_relaxation_accepts_comma_crossing_fuhivla_glide_onset_with_warning() {
        let attempt = segment_words_with_modifiers_attempt(
            "atku,ila",
            &MorphologyOptions::default(),
            None,
            None,
        );
        let data = attempt.into_data();
        let words = data
            .result
            .expect("CgV relaxation should treat comma as syllable separator only");

        assert_eq!(bare_phonemes(&words), ["atkŭíla"]);
        assert_eq!(
            bare_word(&words[0]).expect("bare word").kind(),
            WordKind::Fuhivla
        );
        assert_eq!(data.warnings.len(), 1);
        assert_eq!(
            data.warnings[0].kind,
            MorphologyWarningKind::ExperimentalCgv
        );
        assert_eq!(data.warnings[0].char_start, 2);
        assert_eq!(data.warnings[0].char_end, 6);
        assert_eq!(data.warnings[0].text, "ku,i");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cgv_relaxation_accepts_initial_cluster_glide_onset_with_warning() {
        let cases = [
            ("zgiaca'a", "zgĭacá'a", 1, 4, "gia"),
            ("skamruebe", "skamrŭébe", 4, 7, "rue"),
            ("samxruebe", "samxrŭébe", 4, 7, "rue"),
        ];

        for (source, expected_phonemes, expected_start, expected_end, expected_text) in cases {
            let attempt = segment_words_with_modifiers_attempt(
                source,
                &MorphologyOptions::default(),
                None,
                None,
            );
            let data = attempt.into_data();
            let words = data.result.unwrap_or_else(|error| {
                panic!("{source} should permit cluster plus glide onset: {error:?}")
            });

            assert_eq!(bare_phonemes(&words), [expected_phonemes], "{source}");
            assert_eq!(
                bare_word(&words[0]).expect("bare word").kind(),
                WordKind::Fuhivla,
                "{source}"
            );
            assert_eq!(data.warnings.len(), 1, "{source}");
            assert_eq!(
                data.warnings[0].kind,
                MorphologyWarningKind::ExperimentalCgv,
                "{source}"
            );
            assert_eq!(data.warnings[0].char_start, expected_start, "{source}");
            assert_eq!(data.warnings[0].char_end, expected_end, "{source}");
            assert_eq!(data.warnings[0].text, expected_text, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cgv_relaxation_after_cmavo_prefix_keeps_word_scan_order() {
        let attempt = segment_words_with_modifiers_attempt(
            "patriarko",
            &MorphologyOptions::default(),
            None,
            None,
        );
        let data = attempt.into_data();
        let words = data
            .result
            .expect("CGV relaxation should permit the post-cmavo fu'ivla");

        assert_eq!(bare_phonemes(&words), ["pa", "trĭárko"]);
        assert_eq!(
            bare_word(&words[0]).expect("bare word").kind(),
            WordKind::Cmavo
        );
        assert_eq!(
            bare_word(&words[1]).expect("bare word").kind(),
            WordKind::Fuhivla
        );
        assert_eq!(data.warnings.len(), 1);
        assert_eq!(
            data.warnings[0].kind,
            MorphologyWarningKind::ExperimentalCgv
        );
        assert_eq!(data.warnings[0].char_start, 3);
        assert_eq!(data.warnings[0].char_end, 6);
        assert_eq!(data.warnings[0].text, "ria");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cgv_relaxation_still_accepts_existing_long_fuhivla_case() {
        let attempt = segment_words_with_modifiers_attempt(
            "cipnrxakuila",
            &MorphologyOptions::default(),
            None,
            None,
        );
        let data = attempt.into_data();
        let words = data
            .result
            .expect("existing CgV fu'ivla acceptance should remain valid");

        assert_eq!(bare_phonemes(&words), ["cipnrxakŭíla"]);
        assert_eq!(
            bare_word(&words[0]).expect("bare word").kind(),
            WordKind::Fuhivla
        );
        assert_eq!(data.warnings.len(), 1);
        assert_eq!(
            data.warnings[0].kind,
            MorphologyWarningKind::ExperimentalCgv
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fuhivla_with_initial_cluster_is_not_rejected_as_lujvo_like() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "ctremna",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid fu'ivla morphology");

        assert_eq!(bare_phonemes(&words), ["ctrémna"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn trailing_comma_is_pause_not_word_text() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "klama,",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid morphology");

        assert_eq!(bare_phonemes(&words), ["kláma"]);
        assert_eq!(bare_span(&words[0]).map(|span| span.byte_end), Some(5));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_zo_quote_as_one_wordlike() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "zo si",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid morphology");

        assert_eq!(words.len(), 1);
        let data!(WordLike::QuotedWord { zo, word }) = words[0].as_data() else {
            panic!("expected ZO quote");
        };
        assert_eq!(zo.phonemes().as_str(), "zo");
        assert_eq!(word.phonemes().as_str(), "si");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn parses_zoi_quote_as_one_wordlike() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "zoi gy broda gy",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid morphology");

        assert_eq!(words.len(), 1);
        let data!(WordLike::DelimitedNonLojbanQuote {
            zoi,
            opening_delimiter,
            quoted_text,
            closing_delimiter,
        }) = words[0].as_data()
        else {
            panic!("expected ZOI quote");
        };
        assert_eq!(zoi.phonemes().as_str(), "zoĭ");
        assert_eq!(opening_delimiter.phonemes().as_str(), "gy");
        assert_eq!(opening_delimiter.span().byte_start, 4);
        assert_eq!(opening_delimiter.span().byte_end, 6);
        assert_eq!(quoted_text.span.byte_start, 7);
        assert_eq!(quoted_text.span.byte_end, 12);
        assert_eq!(quoted_text.text, "broda");
        assert_eq!(closing_delimiter.phonemes().as_str(), "gy");
        assert_eq!(closing_delimiter.span().byte_start, 13);
        assert_eq!(closing_delimiter.span().byte_end, 15);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zoi_quote_opening_separator_variants_do_not_enter_payload() {
        for source in ["zoi gy Steve gy", "zoi gy.Steve.gy", "zoi gy. Steve gy"] {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect("valid morphology");
            let data!(WordLike::DelimitedNonLojbanQuote { quoted_text, .. }) = words[0].as_data()
            else {
                panic!("expected ZOI quote for {source}");
            };
            assert_eq!(quoted_text.text, "Steve", "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zoi_quote_whitespace_separator_does_not_consume_payload_dot() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "la'o gy .sig gy",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid morphology");
        let data!(WordLike::DelimitedNonLojbanQuote { quoted_text, .. }) = words[0].as_data()
        else {
            panic!("expected ZOI quote");
        };
        assert_eq!(quoted_text.text, ".sig");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zoi_quote_opening_separator_can_precede_immediate_close() {
        for source in ["zoi ly ly", "zoi ly.ly"] {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect("valid morphology");
            let data!(WordLike::DelimitedNonLojbanQuote { quoted_text, .. }) = words[0].as_data()
            else {
                panic!("expected ZOI quote for {source}");
            };
            assert_eq!(quoted_text.text, "", "{source}");
            assert_eq!(quoted_text.span.byte_start, quoted_text.span.byte_end);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zoi_quote_takes_one_separator_on_each_side() {
        let cases = [
            ("zoi gy. hello .gy", "hello"),
            ("zoi gy;hello .gy", "hello"),
            ("zoi gy ;hello .gy", ";hello"),
            ("zoi gy hello; gy", "hello;"),
            ("zoi gy hello ;gy", "hello"),
            ("zoi gy hello   gy", "hello"),
            ("zoi gy John is a man. gy", "John is a man."),
            ("zoi gy John is a man.gy", "John is a man"),
            ("zoi gy gy", ""),
            ("zoi ly.ly", ""),
            ("zoi gy   gy", ""),
            ("zoi gy\r\n\tgy", ""),
            ("zoi gy\r\nhello\r\ngy", "hello"),
            ("zoi gy\thello\tgy", "hello"),
            ("zoi gy \r\n\thello\t \r\ngy", "hello"),
            ("la'o gy;hello .gy", "hello"),
            ("la'o gy hello; gy", "hello;"),
            ("la'o gy. hello .gy", "hello"),
            ("zoi gy . gy", "."),
            ("zoi gy !!! gy", "!!!"),
            ("zoi gy..hello.gy", ".hello"),
            ("zoi gy hello!! gy", "hello!!"),
            ("zoi gy , gy", ","),
            ("zoi gy, hello gy", "hello"),
            ("zoi gy hello, gy", "hello,"),
            ("zoi gy hello ,gy", "hello"),
        ];
        let permissive = MorphologyOptions {
            permissive_lexer: true,
            ..MorphologyOptions::default()
        };
        for (source, expected) in cases {
            for options in [&MorphologyOptions::default(), &permissive] {
                let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                    source, options, None,
                )
                .unwrap_or_else(|error| panic!("quote parse failed for {source}: {error}"));
                assert_eq!(words.len(), 1, "{source}");
                let data!(WordLike::DelimitedNonLojbanQuote {
                    quoted_text,
                    opening_delimiter,
                    closing_delimiter,
                    ..
                }) = words[0].as_data()
                else {
                    panic!("expected a delimited quote for {source}");
                };
                assert_eq!(quoted_text.text, expected, "{source}");
                assert_eq!(
                    quoted_text.span.byte_start, quoted_text.span.char_start,
                    "{source}"
                );
                assert_eq!(
                    &source[quoted_text.span.byte_start..quoted_text.span.byte_end],
                    expected,
                    "{source}"
                );
                assert!(
                    opening_delimiter.span().byte_end <= quoted_text.span.byte_start,
                    "{source}"
                );
                assert!(
                    quoted_text.span.byte_end <= closing_delimiter.span().byte_start,
                    "{source}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zoi_quote_keeps_unspaced_text_and_a_comma_with_no_break() {
        let permissive = MorphologyOptions {
            permissive_lexer: true,
            ..MorphologyOptions::default()
        };
        let adjacent = [
            ("zoi gymi hello gy", "mi hello", true),
            ("la'o gymi hello gy", "mi hello", true),
            ("zoi gy,mi hello gy", ",mi hello", true),
            ("la'o gy,mi hello gy", ",mi hello", true),
            ("zoi gy,,mi hello gy", ",,mi hello", true),
            ("la'o gy,,mi hello gy", ",,mi hello", true),
            ("zoi gy,gy gy", ",gy", true),
            ("la'o gy,gy gy", ",gy", true),
        ];
        for (source, expected, opening_side) in adjacent {
            for options in [&MorphologyOptions::default(), &permissive] {
                let (open_end, quote_start, _, _) =
                    assert_delimited_quote(source, options, expected, &[]);
                assert_eq!(open_end == quote_start, opening_side, "{source}");
            }
        }
        let followed = [
            ("zoi gy hello gymi", "hello", &["mi"][..]),
            ("la'o gy hello gymi", "hello", &["mi"][..]),
            ("zoi gy hello gymi .gy", "hello", &["mi", "gy"][..]),
            ("la'o gy hello gymi .gy", "hello", &["mi", "gy"][..]),
        ];
        for (source, expected, following) in followed {
            for options in [&MorphologyOptions::default(), &permissive] {
                let (_, _, quote_end, close_start) =
                    assert_delimited_quote(source, options, expected, following);
                assert!(quote_end < close_start, "{source}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zoi_close_needs_a_word_break_before_the_closer() {
        // A comma is not a word break, so the delimiter letters after an
        // interior comma do not close the quote. The search selects the same
        // closers as before #1132 (issue #1132, review of PR #1135).
        let permissive = MorphologyOptions {
            permissive_lexer: true,
            ..MorphologyOptions::default()
        };
        let closed = [
            ("zoi gy hello,gy .gy", "hello,gy"),
            ("la'o gy hello,gy .gy", "hello,gy"),
            ("zoi gy hello,,gy gy", "hello,,gy"),
            ("la'o gy hello,,gy gy", "hello,,gy"),
            ("zoi gy hel,gy lo gy", "hel,gy lo"),
            ("la'o gy hel,gy lo gy", "hel,gy lo"),
            ("zoi gy hello ,gy", "hello"),
            ("la'o gy hello ,gy", "hello"),
            ("zoi gy hello, ,gy", "hello,"),
            ("la'o gy hello, ,gy", "hello,"),
        ];
        for (source, expected) in closed {
            for options in [&MorphologyOptions::default(), &permissive] {
                let (_, _, _, close_start) = assert_delimited_quote(source, options, expected, &[]);
                assert_eq!(close_start + 2, source.chars().count(), "{source}");
            }
        }
        for source in [
            "zoi gy,gy",
            "la'o gy,gy",
            "zoi gy,,gy",
            "la'o gy,,gy",
            "zoi gy hello,gy",
            "la'o gy hello,gy",
            "zoi gy hello,,gy",
            "la'o gy hello,,gy",
            "zoi gy hel,gy",
            "la'o gy hel,gy",
        ] {
            for options in [&MorphologyOptions::default(), &permissive] {
                let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                    source, options, None,
                )
                .expect_err("a comma must not start a closer");
                let MorphologyError::UnterminatedZoiQuote { delimiter, .. } = error else {
                    panic!("expected an unterminated quote for {source}, got {error}");
                };
                assert_eq!(delimiter, "gy", "{source}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zoi_close_search_work_is_linear() {
        // Each source once made the search walk the same suffix again for
        // every repeat. The strict source did so through a comma branch, the
        // permissive source through the permissive boundaries, and the comma
        // source through the skip of commas and spaces in each trial.
        let permissive = MorphologyOptions {
            permissive_lexer: true,
            ..MorphologyOptions::default()
        };
        let repeats = 4096;
        let cases = [
            (
                format!("zoi gy {}@ gy", "@,".repeat(repeats)),
                MorphologyOptions::default(),
                format!("{}@", "@,".repeat(repeats)),
            ),
            (
                format!("zoi gy {}b gy", "b@".repeat(repeats)),
                permissive.clone(),
                format!("{}b", "b@".repeat(repeats)),
            ),
            (
                format!("zoi gy{} gy", " ,".repeat(repeats)),
                MorphologyOptions::default(),
                ", ".repeat(repeats).trim_end().to_owned(),
            ),
            (
                format!("zoi gy{} gy", " ,".repeat(repeats)),
                permissive.clone(),
                ", ".repeat(repeats).trim_end().to_owned(),
            ),
            // The lookahead walks this run once and the trial charges it once.
            // The pause-scan regression test bounds the word reader.
            (
                format!("zoi gy a{} gy", ",".repeat(repeats)),
                MorphologyOptions::default(),
                format!("a{}", ",".repeat(repeats)),
            ),
            (
                format!("zoi gy a{} gy", ",".repeat(repeats)),
                permissive,
                format!("a{}", ",".repeat(repeats)),
            ),
        ];
        for (source, options, expected) in &cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source, options, None,
            )
            .unwrap_or_else(|error| panic!("quote parse failed: {error}"));
            let [word] = words.as_slice() else {
                panic!("expected one quote");
            };
            let data!(WordLike::DelimitedNonLojbanQuote {
                opening_delimiter,
                quoted_text,
                closing_delimiter,
                ..
            }) = word.as_data()
            else {
                panic!("expected a delimited quote");
            };
            assert_eq!(&quoted_text.text, expected);
            let mut segmenter = Segmenter::new(source, options, None);
            let after_open = opening_delimiter.span().char_end;
            let search = segmenter.find_zoi_close(opening_delimiter, after_open);
            assert_eq!(
                search
                    .closer
                    .as_ref()
                    .map(|closer| closer.span().char_start),
                Some(closing_delimiter.span().char_start)
            );
            // The repeated lookahead walks visited about `repeats * repeats`
            // characters. The count covers the scans that
            // `Segmenter::find_zoi_close` lists, not the word reader.
            let remaining = source.chars().count() - after_open;
            assert!(
                search.examined <= 2 * remaining + 4,
                "the search walked {} characters after a {remaining}-character opening",
                search.examined
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zoi_quote_eats_the_permissive_boundary_that_ends_the_opening_word() {
        let permissive = MorphologyOptions {
            permissive_lexer: true,
            ..MorphologyOptions::default()
        };
        // In permissive mode the boundary ends the opening word, so the
        // opening delimiter eats it. The skipped boundary counts for the
        // ignored-characters advice.
        let cases = [
            ("zoi gy@hello gy", "hello"),
            ("la'o gy@hello gy", "hello"),
            ("zoi gy@  hello gy", "hello"),
            ("la'o gy@  hello gy", "hello"),
            ("zoi gy@@hello gy", "@hello"),
            ("la'o gy@@hello gy", "@hello"),
            ("zoi gy@ gy", ""),
            ("la'o gy@ gy", ""),
            ("zoi gy#hello gy", "hello"),
            ("la'o gy#hello gy", "hello"),
            ("zoi gy🙂hello gy", "hello"),
            ("la'o gy🙂hello gy", "hello"),
        ];
        for (source, expected) in cases {
            assert_delimited_quote(source, &permissive, expected, &[]);
            let attempt = crate::segment_words_with_modifiers_with_options_and_source_id_attempt(
                source,
                &permissive,
                None,
            )
            .into_data();
            let advice = attempt
                .warnings
                .iter()
                .find(|warning| warning.kind == MorphologyWarningKind::IgnoredCharacters)
                .unwrap_or_else(|| panic!("the eaten boundary must be reported: {source}"));
            assert_eq!(
                advice.char_start,
                6 + usize::from(source.starts_with("la'o")),
                "{source}"
            );
        }
        // The closer search does not treat a permissive boundary as a break,
        // so these stay unterminated, as on main.
        for source in [
            "zoi gy hello@gy",
            "la'o gy hello@gy",
            "zoi gy hello  @gy",
            "zoi gy hello@@gy",
            "zoi gy@gy",
            "la'o gy@gy",
            "zoi gy @gy",
            "zoi gy#hello#gy",
            "la'o gy🙂hello🙂gy",
        ] {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &permissive,
                None,
            )
            .expect_err("a permissive boundary must not start a closer");
            let MorphologyError::UnterminatedZoiQuote { delimiter, .. } = error else {
                panic!("expected an unterminated quote for {source}, got {error}");
            };
            assert_eq!(delimiter, "gy", "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn strict_zoi_quote_does_not_treat_a_permissive_boundary_as_a_break() {
        for source in [
            "zoi gy@hello gy",
            "la'o gy@hello gy",
            "zoi gy#hello gy",
            "la'o gy#hello gy",
            "zoi gy🙂hello gy",
            "la'o gy🙂hello gy",
        ] {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect_err("a permissive boundary must not end the opening word");
            let at = source
                .chars()
                .position(|value| matches!(value, '@' | '#' | '🙂'))
                .expect("boundary");
            assert_invalid_error(
                &error,
                MorphologyErrorKind::InvalidCharacter,
                at,
                at + 1,
                Some(MorphologyContextKind::DelimitedNonLojbanQuote),
            );
        }
        for source in [
            "zoi gy hello@gy",
            "la'o gy hello@gy",
            "zoi gy hello#gy",
            "la'o gy hello#gy",
            "zoi gy hello🙂gy",
            "la'o gy hello🙂gy",
        ] {
            assert_unterminated_zoi_quote(source, "gy");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zoi_close_search_does_not_split_an_unbroken_letter_run() {
        let permissive = MorphologyOptions {
            permissive_lexer: true,
            ..MorphologyOptions::default()
        };
        let closed = [
            ("zoi gy energy gy", "energy"),
            ("la'o gy energy gy", "energy"),
            ("zoi gy the energy crisis gy", "the energy crisis"),
            ("la'o gy the energy crisis gy", "the energy crisis"),
            ("zoi gy hello,energy gy", "hello,energy"),
            ("la'o gy hello,energy gy", "hello,energy"),
        ];
        for (source, expected) in closed {
            for options in [&MorphologyOptions::default(), &permissive] {
                assert_delimited_quote(source, options, expected, &[]);
            }
        }
        for source in ["zoi gy energy", "la'o gy energy", "zoi gygy", "la'o gygy"] {
            for options in [&MorphologyOptions::default(), &permissive] {
                let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                    source, options, None,
                )
                .expect_err("an unbroken letter run must stay open");
                let MorphologyError::UnterminatedZoiQuote { delimiter, .. } = error else {
                    panic!("expected an unterminated quote for {source}, got {error}");
                };
                assert_eq!(delimiter, "gy", "{source}");
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reports_unclosed_zoi_quote() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "zoi gy broda",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("unclosed ZOI should fail");

        assert!(error.to_string().contains("expected closing delimiter"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reports_unclosed_zoi_quote_after_opening_delimiter_at_eof() {
        for source in ["zoi gy", "la'o gy"] {
            assert_unterminated_zoi_quote(source, "gy");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reports_unclosed_zoi_quote_after_opening_delimiter_with_payload() {
        for source in ["zoi gy foo", "la'o gy foo"] {
            assert_unterminated_zoi_quote(source, "gy");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reports_expected_word_for_missing_zo_target() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "zo",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("ZO requires a target");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::ExpectedWord,
            2,
            2,
            Some(MorphologyContextKind::QuotedWord),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zo_quote_preserves_specific_quoted_word_error() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "zo biryrka",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("invalid ZO target should surface its own morphology error");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::InvalidLujvo,
            3,
            10,
            Some(MorphologyContextKind::Lujvo),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zo_quote_preserves_specific_quoted_word_violation() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "zo basza",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("invalid ZO target should keep its specific morphology violation");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::VoicingMismatch,
            5,
            7,
            Some(MorphologyContextKind::Fuhivla),
        );
        let expected = new!(MorphologyErrorDetail::Phonotactic {
            reason: PhonotacticDetailKind::VoicingMismatch,
        });
        assert_eq!(invalid_error_detail(&error), Some(&expected));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reports_expected_word_for_bu_without_operand() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "bu",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("BU requires a preceding word");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::ExpectedWord,
            0,
            2,
            Some(MorphologyContextKind::Bu),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reports_expected_word_for_zei_without_operand() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "zei",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("ZEI requires operands");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::ExpectedWord,
            0,
            3,
            Some(MorphologyContextKind::Zei),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reports_expected_word_for_zei_without_right_operand() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "broda zei",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("ZEI requires a right operand");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::ExpectedWord,
            6,
            9,
            Some(MorphologyContextKind::Zei),
        );
        let expected = new!(MorphologyErrorDetail::ExpectedWord {
            expected: ExpectedWordDetailKind::ZeiOperand,
        });
        assert_eq!(invalid_error_detail(&error), Some(&expected));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn su_preserves_each_nearest_structural_boundary() {
        let cases: [(&str, &[&str]); 5] = [
            (
                "mi klama ni'o do tavla su do cusku",
                &["mi", "kláma", "ni'o", "do", "cúsku"],
            ),
            (
                "mi klama no'i do tavla su do cusku",
                &["mi", "kláma", "no'i", "do", "cúsku"],
            ),
            (
                "lu mi klama su do cusku li'u",
                &["lu", "do", "cúsku", "li'u"],
            ),
            (
                "tu'e mi klama su do cusku tu'u",
                &["tu'e", "do", "cúsku", "tu'u"],
            ),
            (
                "mi klama to do tavla su do cusku toi",
                &["mi", "kláma", "to", "do", "cúsku", "toĭ"],
            ),
        ];

        for (source, expected) in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect("SU should preserve its nearest structural boundary");
            assert_eq!(bare_phonemes(&words), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn su_at_start_of_text_still_erases_the_entire_prefix() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "mi tavla su do cusku",
            &MorphologyOptions::default(),
            None,
        )
        .expect("SU without a structural boundary should erase to the start");

        assert_eq!(bare_phonemes(&words), ["do", "cúsku"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn su_preservation_handles_nested_and_replayed_erasure_cases() {
        let cases: [(&str, &[&str]); 5] = [
            (
                "lu mi klama su do cusku li'u",
                &["lu", "do", "cúsku", "li'u"],
            ),
            (
                "mi klama ni'o do tavla su su do cusku",
                &["mi", "kláma", "ni'o", "do", "cúsku"],
            ),
            (
                "mi klama ni'o su do cusku",
                &["mi", "kláma", "ni'o", "do", "cúsku"],
            ),
            (
                "mi klama ni'o do tavla lu mi cadzu su do cusku li'u",
                &[
                    "mi", "kláma", "ni'o", "do", "távla", "lu", "do", "cúsku", "li'u",
                ],
            ),
            ("mi klama ni'o do tavla sa su do cusku", &["do", "cúsku"]),
        ];

        for (source, expected) in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect("mixed SU erasure should remain valid morphology");
            assert_eq!(bare_phonemes(&words), expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_treats_zei_compound_as_brivla_match() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "lo brodi zei broda mi sa brode cu broda",
            &MorphologyOptions::default(),
            None,
        )
        .expect("SA should replace the previous ZEI compound as a brivla");

        assert_eq!(bare_phonemes(&words), ["lo", "bróde", "cu", "bróda"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_zei_does_not_match_inside_zei_compound() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "lo mi zei do mi do sa zei di cu broda",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("SA ZEI should erase to the start and leave ZEI without a left operand");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::ExpectedWord,
            22,
            25,
            Some(MorphologyContextKind::Zei),
        );
        let expected = new!(MorphologyErrorDetail::ExpectedWord {
            expected: ExpectedWordDetailKind::ZeiOperand,
        });
        assert_eq!(invalid_error_detail(&error), Some(&expected));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_treats_bu_word_as_by_match() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "lo broda bu mi sa by di cu broda",
            &MorphologyOptions::default(),
            None,
        )
        .expect("SA BY should replace the previous BU-created lerfu word");

        assert_eq!(bare_phonemes(&words), ["lo", "by", "di", "cu", "bróda"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_erases_back_through_ui_for_sehau() {
        // `se'au` shares UI with `zo'o`, so SA erases from `zo'o` through `do`.
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "mi klama zo'o do sa se'au",
            &MorphologyOptions::default(),
            None,
        )
        .expect("SA should match se'au with the earlier UI word");

        assert_eq!(bare_phonemes(&words), ["mi", "kláma", "se'aŭ"]);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_bu_does_not_decompose_bu_word() {
        let cases = [
            ("lo broda bu mi sa bu di cu broda", 18, 20),
            (".abu sa bu", 8, 10),
        ];

        for (source, start, end) in cases {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect_err("SA BU should not decompose a BU-created lerfu word");
            assert_invalid_error(
                &error,
                MorphologyErrorKind::ExpectedWord,
                start,
                end,
                Some(MorphologyContextKind::Bu),
            );
            let expected = new!(MorphologyErrorDetail::ExpectedWord {
                expected: ExpectedWordDetailKind::BuOperand,
            });
            assert_eq!(invalid_error_detail(&error), Some(&expected), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_propagates_non_zoi_replacement_errors() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "mi sa biryrka",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("invalid SA replacement should surface its own morphology error");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::InvalidLujvo,
            6,
            13,
            Some(MorphologyContextKind::Lujvo),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_treats_quote_wordlikes_by_marker() {
        let zo_words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "lo zo broda mi sa zo da cu broda",
            &MorphologyOptions::default(),
            None,
        )
        .expect("SA ZO should replace the previous ZO quote");
        assert_eq!(zo_words.len(), 4);
        assert_eq!(
            bare_word(&zo_words[0])
                .expect("leading word should remain")
                .phonemes()
                .as_str(),
            "lo"
        );
        let data!(WordLike::QuotedWord { word, .. }) = zo_words[1].as_data() else {
            panic!("expected replacement ZO quote");
        };
        assert_eq!(word.phonemes().as_str(), "da");

        let zoi_words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "lo zoi gy foo gy mi sa zoi gy bar gy cu broda",
            &MorphologyOptions::default(),
            None,
        )
        .expect("SA ZOI should replace the previous ZOI quote");
        assert_eq!(zoi_words.len(), 4);
        assert_eq!(
            bare_word(&zoi_words[0])
                .expect("leading word should remain")
                .phonemes()
                .as_str(),
            "lo"
        );
        let data!(WordLike::DelimitedNonLojbanQuote { quoted_text, .. }) = zoi_words[1].as_data()
        else {
            panic!("expected replacement ZOI quote");
        };
        assert_eq!(quoted_text.text, "bar");

        let lohu_words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "lo lo'u do cinki le'u mi sa lo'u do fenki le'u cu broda",
            &MorphologyOptions::default(),
            None,
        )
        .expect("SA LOhU should replace the previous LOhU quote");
        assert_eq!(lohu_words.len(), 4);
        assert_eq!(
            bare_word(&lohu_words[0])
                .expect("leading word should remain")
                .phonemes()
                .as_str(),
            "lo"
        );
        let data!(WordLike::QuotedWords { quoted_words, .. }) = lohu_words[1].as_data() else {
            panic!("expected replacement LOhU quote");
        };
        assert_eq!(
            quoted_words
                .iter()
                .map(|word| word.phonemes().into_string())
                .collect::<Vec<_>>(),
            vec!["do".to_string(), "fénki".to_string()]
        );

        let delimited_words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "lo zo'oi foo mi sa zo'oi bar cu broda",
            &MorphologyOptions::default(),
            None,
        )
        .expect("SA single-word quote marker should replace the previous quote");
        assert_eq!(delimited_words.len(), 4);
        assert_eq!(
            bare_word(&delimited_words[0])
                .expect("leading word should remain")
                .phonemes()
                .as_str(),
            "lo"
        );
        let data!(WordLike::DelimitedWordQuote { quoted_text, .. }) = delimited_words[1].as_data()
        else {
            panic!("expected replacement delimited word quote");
        };
        assert_eq!(quoted_text.text, "bar");

        // camxes-exp puts zo'oi, la'oi and ra'oi in one selma'o, ZOhOI, so SA after a quote by
        // one marker erases back to a quote by another.
        for (first, second, second_cmavo) in [
            ("la'oi", "ra'oi", Cmavo::Rahoi),
            ("ra'oi", "zo'oi", Cmavo::Zohoi),
            ("zo'oi", "la'oi", Cmavo::Lahoi),
        ] {
            let source = format!("lo {first} foo mi sa {second} bar cu broda");
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                &source,
                &MorphologyOptions::default(),
                None,
            )
            .expect("SA should erase back across ZOhOI quote markers");
            assert_eq!(words.len(), 4, "{source}");
            let data!(WordLike::DelimitedWordQuote {
                marker,
                quoted_text,
                ..
            }) = words[1].as_data()
            else {
                panic!("expected replacement delimited word quote in {source}");
            };
            assert_eq!(marker.cmavo(), Some(second_cmavo), "{source}");
            assert_eq!(quoted_text.text, "bar", "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zei_preserves_specific_right_operand_error() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "broda zei biryrka",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("invalid ZEI right operand should surface its own morphology error");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::InvalidLujvo,
            10,
            17,
            Some(MorphologyContextKind::Lujvo),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reports_invalid_zoi_delimiter_for_missing_delimiter() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "zoi",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("ZOI requires a delimiter");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::InvalidZoiDelimiter,
            3,
            3,
            Some(MorphologyContextKind::DelimitedNonLojbanQuote),
        );
        let expected = new!(MorphologyErrorDetail::InvalidZoiDelimiter {
            reason: ZoiDelimiterDetailKind::Missing,
        });
        assert_eq!(invalid_error_detail(&error), Some(&expected));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn zoi_quote_preserves_specific_opening_delimiter_error() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "zoi biryrka foo biryrka",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("invalid ZOI delimiter should surface its own morphology error");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::InvalidLujvo,
            4,
            11,
            Some(MorphologyContextKind::Lujvo),
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn reports_invalid_zoi_delimiter_for_y() {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "zoi y broda y",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("Y cannot be a ZOI delimiter");

        assert_invalid_error(
            &error,
            MorphologyErrorKind::InvalidZoiDelimiter,
            4,
            5,
            Some(MorphologyContextKind::DelimitedNonLojbanQuote),
        );
        let expected = new!(MorphologyErrorDetail::InvalidZoiDelimiter {
            reason: ZoiDelimiterDetailKind::YWord,
        });
        assert_eq!(invalid_error_detail(&error), Some(&expected));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn keeps_full_y_run_as_bu_operand() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            ".yyyyy. bu",
            &MorphologyOptions::default(),
            None,
        )
        .expect("valid morphology");

        let data!(WordLike::LerfuWord { base, bu }) = words[0].as_data() else {
            panic!("expected BU letter");
        };
        let data!(WordLike::PlainWord(base)) = base.as_data() else {
            panic!("expected bare Y base");
        };
        assert_eq!(base.phonemes().as_str(), "yyyyy");
        assert_eq!(base.span().byte_start, 1);
        assert_eq!(base.span().byte_end, 6);
        assert_eq!(bu.phonemes().as_str(), "bu");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_morphology_records_source_span_errors_before_stopping() {
        let options = MorphologyOptions::default();
        let mut segmenter = Segmenter::new("mi", &options, None);
        let mut words = Vec::new();
        let checkpoint = segmenter.recovery_checkpoint(&words);
        let mut errors = Vec::new();
        let mut error_regions = Vec::new();

        let should_continue = segmenter.record_recovered_error(
            checkpoint,
            &mut words,
            &mut errors,
            &mut error_regions,
            MorphologyError::SourceSpan(jbotci_source::SourceLocationError::CharRangeInverted {
                start: 1,
                end: 0,
            }),
        );

        assert!(!should_continue);
        assert!(words.is_empty());
        assert_eq!(errors.len(), 1);
        assert!(matches!(errors[0], MorphologyError::SourceSpan(_)));
        assert_eq!(error_regions.len(), 1);
        assert_eq!(error_regions[0].char_start, 0);
        assert_eq!(error_regions[0].char_end, 0);
        assert_eq!(segmenter.index, 0);
    }

    #[invariant(true)]
    struct ErasureWordsCase {
        source: &'static str,
        expected: &'static [&'static str],
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_reads_raw_keys_and_clears_a_trailing_run() {
        let cases = [
            ErasureWordsCase {
                source: "mi broda sa",
                expected: &[],
            },
            ErasureWordsCase {
                source: "mi broda sa sa",
                expected: &[],
            },
            ErasureWordsCase {
                source: "mi broda sa y y",
                expected: &[],
            },
            ErasureWordsCase {
                source: "mi broda sa 123",
                expected: &["pa", "re", "ci"],
            },
            ErasureWordsCase {
                source: "li pa li re sa 123",
                expected: &["li", "pa", "li", "pa", "re", "ci"],
            },
            ErasureWordsCase {
                source: "li pa li re sa sa 123",
                expected: &["li", "pa", "re", "ci"],
            },
            ErasureWordsCase {
                source: "mi lo'u da le'u broda sa lo'u si",
                expected: &["mi", "lo'u", "si"],
            },
            ErasureWordsCase {
                source: "mi se broda sa su'ai",
                expected: &["mi", "su'aĭ"],
            },
            ErasureWordsCase {
                source: "mi su'ai broda sa se",
                expected: &["mi", "se"],
            },
            ErasureWordsCase {
                source: "mi se broda su'ai sa sa se",
                expected: &["mi", "se"],
            },
            ErasureWordsCase {
                source: "mi se broda pa sa sa su'ai",
                expected: &["su'aĭ"],
            },
            ErasureWordsCase {
                source: "lo a'ai broda sa a'ai",
                expected: &["a'aĭ"],
            },
        ];
        for case in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                case.source,
                &MorphologyOptions::default(),
                None,
            )
            .expect("the source has valid word forms");
            assert_eq!(bare_phonemes(&words), case.expected, "{}", case.source);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_erases_back_to_each_restored_empty_class() {
        // SA selects the nearest earlier word of the same class. The result
        // keeps `mi` and the second copy of that class word.
        let cases = [
            ("bi'e", Cmavo::Bihe),
            ("bo", Cmavo::Bo),
            ("boi", Cmavo::Boi),
            ("cei", Cmavo::Cei),
            ("doi", Cmavo::Doi),
            ("do'u", Cmavo::Dohu),
            ("fe'e", Cmavo::Fehe),
            ("fe'u", Cmavo::Fehu),
            ("fi'o", Cmavo::Fiho),
            ("foi", Cmavo::Foi),
            ("ge'u", Cmavo::Gehu),
            ("jai", Cmavo::Jai),
            ("ke", Cmavo::Ke),
            ("ke'e", Cmavo::Kehe),
            ("kei", Cmavo::Kei),
            ("ki", Cmavo::Ki),
            ("ku'e", Cmavo::Kuhe),
            ("ku'o", Cmavo::Kuho),
            ("lu'u", Cmavo::Luhu),
            ("ma'o", Cmavo::Maho),
            ("me", Cmavo::Me),
            ("me'u", Cmavo::Mehu),
            ("mo'e", Cmavo::Mohe),
            ("na'u", Cmavo::Nahu),
            ("ni'e", Cmavo::Nihe),
            ("nu'a", Cmavo::Nuha),
            ("nu'i", Cmavo::Nuhi),
            ("nu'u", Cmavo::Nuhu),
            ("pe'o", Cmavo::Peho),
            ("ra'o", Cmavo::Raho),
            ("se'u", Cmavo::Sehu),
            ("tei", Cmavo::Tei),
            ("te'u", Cmavo::Tehu),
            ("tu'u", Cmavo::Tuhu),
            ("vu'o", Cmavo::Vuho),
            ("zi'e", Cmavo::Zihe),
        ];
        for (word, cmavo) in cases {
            let source = format!("mi {word} do sa {word} ti");
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                &source,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{source} should parse: {error}"));
            let actual = words
                .iter()
                .map(|word| bare_word(word).and_then(Word::cmavo).expect("cmavo"))
                .collect::<Vec<_>>();
            assert_eq!(actual, vec![Cmavo::Mi, cmavo, Cmavo::Ti], "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_keeps_lexical_name_classes_under_cbm() {
        let definition = jbotci_dialect::parse_dialect_definition("(+CBM)").expect("valid dialect");
        let options = MorphologyOptions::default().with_dialect_definition(&definition);
        let cases = [
            ErasureWordsCase {
                source: "mi .alis. do sa broda",
                expected: &["bróda"],
            },
            ErasureWordsCase {
                source: "mi .alis. broda sa .bob.",
                expected: &["mi", "bob"],
            },
        ];
        for case in cases {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                case.source,
                &options,
                None,
            )
            .expect("CBM does not merge erasure classes");
            assert_eq!(bare_phonemes(&words), case.expected, "{}", case.source);
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_uses_the_base_key_before_bu_but_recognizes_y_bu() {
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "mi .e do sa .ebu",
            &MorphologyOptions::default(),
            None,
        )
        .expect("the raw E key matches A");
        assert_eq!(words.len(), 2);
        assert!(words[0].is_cmavo(Cmavo::Mi));
        let data!(WordLike::LerfuWord { base, .. }) = words[1].as_data() else {
            panic!("BU forms the replacement letter word");
        };
        assert!(base.is_cmavo(Cmavo::E));

        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "lo broda bu mi sa y bu",
            &MorphologyOptions::default(),
            None,
        )
        .expect("Y+BU supplies a BY key");
        assert_eq!(words.len(), 2);
        assert!(words[0].is_cmavo(Cmavo::Lo));
        let data!(WordLike::LerfuWord { base, .. }) = words[1].as_data() else {
            panic!("Y+BU forms the replacement letter word");
        };
        assert!(is_y_word(base));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn erasers_remove_whole_deferred_fault_units() {
        for source in [
            "bu si",
            "bu bu si",
            "bu zei mi si",
            "zei mi si",
            "zei si si",
            "zei fa'o si",
            "le'u si",
            "le'u bu si",
            "le'u zei mi si",
            "bu sa",
            "zei mi sa",
            "le'u sa",
            "bu sa fa'o",
            "zei mi su",
            "le'u su",
            "sa bu si",
            "mi bu sa bu si",
            "lo mi zei do sa zei da si",
            "бу си",
        ] {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect("the eraser removes the fault");
            assert!(words.is_empty(), "{source}");
            let recovered =
                crate::segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
                    source,
                    &MorphologyOptions::default(),
                    None,
                )
                .into_data()
                .result;
            assert!(recovered.words.is_empty(), "{source}");
            assert!(recovered.errors.is_empty(), "{source}");
            assert!(recovered.error_regions.is_empty(), "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn surviving_faults_keep_the_original_error_through_constructors() {
        for source in ["bu", "bu bu", "bu zei mi", "bu fa'o si", "бу"] {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect_err("the BU fault survives");
            assert_invalid_error(
                &error,
                MorphologyErrorKind::ExpectedWord,
                0,
                2,
                Some(MorphologyContextKind::Bu),
            );
            let diagnostic = error
                .to_diagnostic(None, source)
                .expect("native source span");
            assert_eq!(diagnostic.message, "expected Lojban word");
            assert_eq!(diagnostic.primary_label().span.byte_start, 0);
            assert_eq!(
                diagnostic.primary_label().span.byte_end,
                if source == "бу" { 4 } else { 2 }
            );
            let recovered =
                crate::segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
                    source,
                    &MorphologyOptions::default(),
                    None,
                )
                .into_data()
                .result;
            assert_eq!(recovered.errors.as_slice(), &[error]);
        }
        for source in ["zei mi", "zei mi bu", "zei si"] {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect_err("the ZEI fault survives");
            assert_invalid_error(
                &error,
                MorphologyErrorKind::ExpectedWord,
                0,
                3,
                Some(MorphologyContextKind::Zei),
            );
        }
        for source in ["le'u", "le'u bu", "le'u zei mi"] {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect_err("the unopened quote fault survives");
            assert_invalid_error(&error, MorphologyErrorKind::UnopenedQuote, 0, 4, None);
            assert_eq!(
                error
                    .to_diagnostic(None, source)
                    .expect("native source span")
                    .message,
                "unexpected cmavo"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_faults_cover_their_units_and_keep_source_order() {
        let recovered =
            crate::segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
                "bu broda le'u brode zei",
                &MorphologyOptions::default(),
                None,
            )
            .into_data()
            .result;
        assert_eq!(bare_phonemes(&recovered.words), ["bróda"]);
        assert_eq!(recovered.errors.len(), 3);
        assert_invalid_error(
            &recovered.errors[0],
            MorphologyErrorKind::ExpectedWord,
            0,
            2,
            Some(MorphologyContextKind::Bu),
        );
        assert_invalid_error(
            &recovered.errors[1],
            MorphologyErrorKind::UnopenedQuote,
            9,
            13,
            None,
        );
        assert_invalid_error(
            &recovered.errors[2],
            MorphologyErrorKind::ExpectedWord,
            20,
            23,
            Some(MorphologyContextKind::Zei),
        );
        assert_eq!(recovered.error_regions[2].char_start, 14);
        assert_eq!(recovered.error_regions[2].char_end, 23);
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovered_faults_partition_coverage_across_reader_errors() {
        let cases = [
            ("bu qqq zei mi", vec![0..3, 3..13], vec![0, 3]),
            ("mi qqq zei", vec![0..7, 7..10], vec![3, 7]),
            (
                "bu qqq bu rrr bu",
                vec![0..3, 3..10, 10..16],
                vec![0, 3, 10],
            ),
        ];
        for (source, regions, anchors) in cases {
            let recovered =
                crate::segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
                    source,
                    &MorphologyOptions::default(),
                    None,
                )
                .into_data()
                .result;
            assert!(recovered.words.is_empty(), "{source}");
            assert_eq!(
                recovered
                    .error_regions
                    .iter()
                    .map(|region| region.char_start..region.char_end)
                    .collect::<Vec<_>>(),
                regions,
                "{source}",
            );
            assert_eq!(
                recovered
                    .errors
                    .iter()
                    .map(|error| morphology_error_recovery_start(error).expect("native error"))
                    .collect::<Vec<_>>(),
                anchors,
                "{source}",
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_cursor_read_continues_after_a_separator_but_not_inside_a_word() {
        use Cmavo::{Do, I, Li, Mi, Mu};

        // The comma in `klma,do` and the decimal point in `s1.2` belong to the
        // failed text. The period in `kla.5` is a pause, so `5` is a new word.
        for (source, cursor, words, reached_cursor, failed) in [
            ("mi klma.i do", 9, vec![Mi, I], true, vec!["klma"]),
            (
                "mi klma-kla-do",
                14,
                vec![Mi, Do],
                true,
                vec!["klma", "kla"],
            ),
            ("mi klma,do", 10, vec![Mi], false, vec!["klma,do"]),
            ("li s1.2", 7, vec![Li], false, vec!["s1"]),
            ("li s1.2.i", 9, vec![Li, I], true, vec!["s1"]),
            ("li kla.5", 8, vec![Li, Mu], true, vec!["kla"]),
        ] {
            let display = crate::display_source_at(source, cursor).expect("a cursor read");
            let read: Vec<_> = display.words.iter().filter_map(WordLike::cmavo).collect();
            let attempts: Vec<_> = display
                .lexical_attempts
                .iter()
                .map(|attempt| &source[attempt.span.byte_start..attempt.span.byte_end])
                .collect();
            assert_eq!(
                (read, display.reached_cursor, attempts),
                (words, reached_cursor, failed),
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recovery_retains_the_failed_operand_without_speculative_reads() {
        let source = "zo kla .i li 12 ";
        let recovered = crate::segment_words_with_modifiers_recovered(source);
        assert_eq!(recovered.errors.len(), 1);
        let [failed] = recovered.lexical_attempts.as_slice() else {
            panic!(
                "expected one failed read, got {:?}",
                recovered.lexical_attempts
            );
        };
        assert_eq!(&source[failed.span.byte_start..failed.span.byte_end], "kla");
        assert_eq!(failed.quote, LexicalAttemptQuote::UnfilteredWord);
        assert!(failed.components[0].is_cmavo(Cmavo::Zo));
        let cmavo: Vec<_> = recovered.words.iter().filter_map(WordLike::cmavo).collect();
        assert!(cmavo.ends_with(&[Cmavo::Pa, Cmavo::Re]), "{cmavo:?}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn sa_erasure_stays_committed_when_the_replacement_reader_fails() {
        let sources = ["bu sa zo", "bu sa zoi"];
        for source in sources {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect_err("the quote reader has no target or delimiter");
            let diagnostic = error
                .to_diagnostic(None, source)
                .expect("native source span");
            assert_eq!(diagnostic.primary_label().span.byte_start, source.len());
            assert_eq!(diagnostic.primary_label().span.byte_end, source.len());
            let recovered =
                crate::segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
                    source,
                    &MorphologyOptions::default(),
                    None,
                )
                .into_data()
                .result;
            assert_eq!(recovered.errors.as_slice(), &[error]);
            assert!(recovered.words.is_empty());
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn bare_phonemes(words: &[WordLike]) -> Vec<String> {
        words
            .iter()
            .map(|word| bare_word(word).expect("bare word").phonemes().into_string())
            .collect()
    }

    #[requires(true)]
    #[ensures(true)]
    fn bare_span(word: &WordLike) -> Option<&SourceSpan> {
        bare_word(word).map(Word::span)
    }

    #[requires(true)]
    #[ensures(true)]
    fn bare_word(word: &WordLike) -> Option<&Word> {
        match word.as_data() {
            data!(WordLike::PlainWord(word)) => Some(word),
            _ => None,
        }
    }

    #[requires(!source.is_empty())]
    #[requires(!expected_parts.is_empty())]
    #[ensures(true)]
    fn assert_lujvo_part_texts(source: &str, words: &[WordLike], expected_parts: &[&str]) {
        let [word_like] = words else {
            panic!("{source} should parse as one word");
        };
        let word = bare_word(word_like).unwrap_or_else(|| panic!("{source} should be a bare word"));
        assert_eq!(word.kind(), WordKind::Lujvo, "{source}");
        let actual_parts = word
            .lujvo_parts()
            .unwrap_or_else(|| panic!("{source} should expose lujvo parts"));
        assert_eq!(actual_parts.len(), expected_parts.len(), "{source}");
        for (actual, expected) in actual_parts.iter().zip(expected_parts) {
            assert!(
                crate::canonical_text_eq(actual.phonemes().as_str(), expected),
                "{source}: parsed part `{}` did not match `{expected}`",
                actual.phonemes().as_str()
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_invalid_error(
        error: &MorphologyError,
        expected_kind: MorphologyErrorKind,
        expected_start: usize,
        expected_end: usize,
        expected_context: Option<MorphologyContextKind>,
    ) {
        let MorphologyError::Invalid {
            kind,
            char_start,
            char_end,
            context,
            ..
        } = error
        else {
            panic!("expected invalid morphology error, got {error:?}");
        };
        assert_eq!(*kind, expected_kind);
        assert_eq!(*char_start, expected_start);
        assert_eq!(*char_end, expected_end);
        assert_eq!(
            context.as_ref().map(|context| context.kind),
            expected_context
        );
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_delimited_quote(
        source: &str,
        options: &MorphologyOptions,
        expected_payload: &str,
        following: &[&str],
    ) -> (usize, usize, usize, usize) {
        let words =
            crate::segment_words_with_modifiers_with_options_and_source_id(source, options, None)
                .unwrap_or_else(|error| panic!("quote parse failed for {source}: {error}"));
        assert_eq!(words.len(), 1 + following.len(), "{source}");
        let data!(WordLike::DelimitedNonLojbanQuote {
            quoted_text,
            opening_delimiter,
            closing_delimiter,
            ..
        }) = words[0].as_data()
        else {
            panic!("expected a delimited quote for {source}");
        };
        assert_eq!(quoted_text.text, expected_payload, "{source}");
        assert_eq!(
            &source[quoted_text.span.byte_start..quoted_text.span.byte_end],
            expected_payload,
            "{source}"
        );
        assert_eq!(
            &source[opening_delimiter.span().byte_start..opening_delimiter.span().byte_end],
            "gy",
            "{source}"
        );
        assert_eq!(
            &source[closing_delimiter.span().byte_start..closing_delimiter.span().byte_end],
            "gy",
            "{source}"
        );
        assert!(
            opening_delimiter.span().char_end <= quoted_text.span.char_start,
            "{source}"
        );
        assert!(
            quoted_text.span.char_end <= closing_delimiter.span().char_start,
            "{source}"
        );
        for (word, expected) in words[1..].iter().zip(following) {
            assert_eq!(
                bare_word(word).expect("following word").phonemes().as_str(),
                *expected,
                "{source}"
            );
        }
        (
            opening_delimiter.span().char_end,
            quoted_text.span.char_start,
            quoted_text.span.char_end,
            closing_delimiter.span().char_start,
        )
    }

    #[requires(true)]
    #[ensures(true)]
    fn assert_unterminated_zoi_quote(source: &str, expected_delimiter: &str) {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            source,
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("source should contain an unterminated ZOI-family quote");
        let MorphologyError::UnterminatedZoiQuote { delimiter, .. } = error else {
            panic!("expected unterminated ZOI quote for {source}");
        };
        assert_eq!(delimiter, expected_delimiter, "{source}");
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_error_detail(error: &MorphologyError) -> Option<&MorphologyErrorDetail> {
        let MorphologyError::Invalid { detail, .. } = error else {
            return None;
        };
        detail.as_ref()
    }
}
