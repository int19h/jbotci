//! Packrat tables for the morphology recognizers that call one another.
//!
//! A stored result is the value the body returned. Nothing is cut off by
//! depth, steps, or time. A recognizer does not call itself on the same key
//! before the result is stored. A later call to the same function either uses
//! a later start, an earlier end, or it runs after the first call has stored
//! its result. The tables do not record an in-progress mark. `get` returns
//! `None` both before the body runs and while the body is still running.

#[cfg(test)]
use std::cell::Cell;
use std::cell::{OnceCell, RefCell};
use std::collections::HashMap;
use std::rc::Rc;

#[allow(unused_imports)]
use bityzba::{ensures, invariant, new, requires};
use jbotci_interrupt::CancellationToken;

use super::FuhivlaHeadPolicy;
use super::recognition_ranges::RangeFacts;

/// The letters and their nucleus index belong to the same immutable region.
#[invariant(nuclei.chars().len() < usize::MAX)]
#[invariant(ranges.get().is_none_or(|facts: &RangeFacts| facts.len() == nuclei.chars().len()))]
#[derive(Debug)]
struct RecognitionText {
    nuclei: super::nucleus::IndexedNuclei<Box<[char]>>,
    ranges: OnceCell<RangeFacts>,
    selected_nuclei: OnceCell<super::nucleus::SelectedNuclei>,
}

impl RecognitionText {
    #[requires(true)]
    #[ensures(ret.nuclei.chars().len() == chars.len())]
    fn new(chars: &[char]) -> Self {
        new!(RecognitionText {
            nuclei: super::nucleus::IndexedNuclei::owned(chars),
            ranges: OnceCell::new(),
            selected_nuclei: OnceCell::new(),
        })
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static CACHE_CONSTRUCTIONS: Cell<usize> = const { Cell::new(0) };
    static BODY_COUNT: Cell<u64> = const { Cell::new(0) };
    static BODY_CAP: Cell<u64> = const { Cell::new(u64::MAX) };
    static SYLLABLE_STEPS: Cell<u64> = const { Cell::new(0) };
    static SYLLABLE_CAP: Cell<u64> = const { Cell::new(u64::MAX) };
    static LIVE_SLOTS: Cell<u64> = const { Cell::new(0) };
    static PEAK_SLOTS: Cell<u64> = const { Cell::new(0) };
}

#[cfg(any(test, feature = "morphology_work_test_hook"))]
thread_local! {
    static CONSTRUCTED_SPELLINGS: RefCell<Option<Vec<Vec<char>>>> = const { RefCell::new(None) };
}

#[cfg(any(test, feature = "morphology_work_test_hook"))]
#[invariant(true)]
struct ConstructionScope;

#[cfg(any(test, feature = "morphology_work_test_hook"))]
impl Drop for ConstructionScope {
    #[requires(true)]
    #[ensures(CONSTRUCTED_SPELLINGS.with_borrow(Option::is_none))]
    fn drop(&mut self) {
        CONSTRUCTED_SPELLINGS.replace(None);
    }
}

/// Run one test request and record the spelling of each new cache owner.
#[cfg(any(test, feature = "morphology_work_test_hook"))]
#[requires(CONSTRUCTED_SPELLINGS.with_borrow(Option::is_none))]
#[ensures(CONSTRUCTED_SPELLINGS.with_borrow(Option::is_none))]
pub fn with_recognition_cache_constructions<T>(run: impl FnOnce() -> T) -> (T, Vec<Vec<char>>) {
    CONSTRUCTED_SPELLINGS.replace(Some(Vec::new()));
    let _scope = ConstructionScope;
    let result = run();
    let spellings = CONSTRUCTED_SPELLINGS.take().expect("active request");
    (result, spellings)
}

#[requires(true)]
#[ensures(true)]
fn note_recognition_body() {
    #[cfg(all(test, feature = "expensive_contracts"))]
    if super::reference_checks::checking() {
        return;
    }
    super::count_recognition_work!(MemoizedBody, Evaluate);
    // The counter exists so a test can prove the recognizer stays polynomial.
    // Production builds do not read it. The cap is a test assertion checked at
    // the moment a body finishes: an exponential run fails there instead of
    // continuing. It is not a limit on the recognizer.
    #[cfg(test)]
    {
        let next = BODY_COUNT.with(|count| {
            let next = count.get().saturating_add(1);
            count.set(next);
            next
        });
        let cap = BODY_CAP.with(|cap| cap.get());
        if next > cap {
            panic!(
                "morphology recognition executed {next} memoized bodies, above the polynomial cap {cap}"
            );
        }
    }
}

/// Counts one index visited by the descending syllable scan.
///
/// The cap is a test assertion, like [`note_recognition_body`]. Production
/// builds do not read it, and it is not a limit on the scan.
#[requires(true)]
#[ensures(true)]
pub(crate) fn note_syllable_step() {
    #[cfg(all(test, feature = "expensive_contracts"))]
    if super::reference_checks::checking() {
        return;
    }
    #[cfg(test)]
    {
        let next = SYLLABLE_STEPS.with(|count| {
            let next = count.get().saturating_add(1);
            count.set(next);
            next
        });
        let cap = SYLLABLE_CAP.with(|cap| cap.get());
        if next > cap {
            panic!("syllable scan visited {next} indexes, above the polynomial cap {cap}");
        }
    }
}

/// Test guard for the body-execution counter.
///
/// The cap is restored when the guard drops, including after a panic, so a
/// later test on the same thread is not held to this test's budget.
#[cfg(test)]
#[invariant(true)]
#[derive(Debug)]
pub(crate) struct RecognitionBodyCount {
    previous_cap: u64,
}

#[cfg(test)]
impl RecognitionBodyCount {
    #[requires(true)]
    #[ensures(ret.get() == 0)]
    pub(crate) fn begin(cap: u64) -> Self {
        let previous_cap = BODY_CAP.with(|cap_cell| {
            let previous = cap_cell.get();
            cap_cell.set(cap);
            previous
        });
        BODY_COUNT.with(|count| count.set(0));
        // `#[invariant(true)]` leaves this as an ordinary struct: every saved cap is valid.
        Self { previous_cap }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn get(&self) -> u64 {
        BODY_COUNT.with(|count| count.get())
    }
}

#[cfg(test)]
impl Drop for RecognitionBodyCount {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let previous_cap = self.previous_cap;
        BODY_CAP.with(|cap| cap.set(previous_cap));
        BODY_COUNT.with(|count| count.set(0));
    }
}

/// Test guard for the syllable-scan counter.
#[cfg(test)]
#[invariant(true)]
#[derive(Debug)]
pub(crate) struct SyllableStepCount {
    previous_cap: u64,
}

#[cfg(test)]
impl SyllableStepCount {
    #[requires(true)]
    #[ensures(ret.get() == 0)]
    pub(crate) fn begin(cap: u64) -> Self {
        let previous_cap = SYLLABLE_CAP.with(|cap_cell| {
            let previous = cap_cell.get();
            cap_cell.set(cap);
            previous
        });
        SYLLABLE_STEPS.with(|count| count.set(0));
        Self { previous_cap }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn get(&self) -> u64 {
        SYLLABLE_STEPS.with(|count| count.get())
    }
}

#[cfg(test)]
impl Drop for SyllableStepCount {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let previous_cap = self.previous_cap;
        SYLLABLE_CAP.with(|cap| cap.set(previous_cap));
        SYLLABLE_STEPS.with(|count| count.set(0));
    }
}

/// Test guard for the live hash-map capacity of every cache on this thread.
///
/// `begin` sets the peak watermark to the capacity already live, and `get`
/// returns the high-water mark after that. Drop restores the previous
/// watermark. It does not zero the live total, because a cache created
/// outside the guard is still alive.
#[cfg(test)]
#[invariant(true)]
#[derive(Debug)]
pub(crate) struct RecognitionSlotPeak {
    previous_peak: u64,
    previous_payload_peak: super::recognition_payload::PayloadCounts,
}

#[cfg(test)]
impl RecognitionSlotPeak {
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn begin() -> Self {
        let previous_peak = PEAK_SLOTS.with(|peak| {
            let previous = peak.get();
            let live = LIVE_SLOTS.with(|live| live.get());
            peak.set(live);
            previous
        });
        Self {
            previous_peak,
            previous_payload_peak: super::recognition_payload::reset_peak(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn get(&self) -> u64 {
        PEAK_SLOTS.with(|peak| peak.get())
    }

    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn payloads(&self) -> super::recognition_payload::PayloadCounts {
        super::recognition_payload::peak()
    }
}

#[cfg(test)]
impl Drop for RecognitionSlotPeak {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let previous_peak = self.previous_peak;
        PEAK_SLOTS.with(|peak| peak.set(previous_peak));
        super::recognition_payload::restore_peak(self.previous_payload_peak);
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialOrd, Ord, PartialEq, Eq, Hash)]
pub(crate) struct RecognitionPos(pub(crate) usize);

#[invariant(start <= end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct RecognitionSpan {
    pub(super) start: RecognitionPos,
    pub(super) end: RecognitionPos,
}

#[invariant(at <= lookahead_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct LookaheadPoint {
    pub(super) at: RecognitionPos,
    pub(super) lookahead_end: RecognitionPos,
}

impl LookaheadPoint {
    #[requires(at <= lookahead_end)]
    #[ensures(ret.at == RecognitionPos(at) && ret.lookahead_end == RecognitionPos(lookahead_end))]
    pub(super) fn new(at: usize, lookahead_end: usize) -> Self {
        new!(LookaheadPoint {
            at: RecognitionPos(at),
            lookahead_end: RecognitionPos(lookahead_end),
        })
    }
}

impl RecognitionSpan {
    #[requires(start <= end)]
    #[ensures(ret.start == RecognitionPos(start) && ret.end == RecognitionPos(end))]
    pub(super) fn new(start: usize, end: usize) -> Self {
        new!(RecognitionSpan {
            start: RecognitionPos(start),
            end: RecognitionPos(end),
        })
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum InitialRafsiState {
    Absent,
    Present,
}

impl InitialRafsiState {
    #[requires(true)]
    #[ensures((ret == Self::Present) == present)]
    fn from_presence(present: bool) -> Self {
        if present { Self::Present } else { Self::Absent }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct LujvoQuery {
    pub(super) span: RecognitionSpan,
    pub(super) initial_state: InitialRafsiState,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum YPolicy {
    Allow,
    Reject,
}

impl YPolicy {
    #[requires(true)]
    #[ensures((ret == Self::Allow) == allows_y)]
    fn from_permission(allows_y: bool) -> Self {
        if allows_y { Self::Allow } else { Self::Reject }
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FuhivlaShapeQuery {
    span: RecognitionSpan,
    y_policy: YPolicy,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FuhivlaHeadQuery {
    span: RecognitionSpan,
    head_policy: FuhivlaHeadPolicy,
}

#[invariant(span.end <= *lookahead_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) struct BoundedRecognition {
    pub(super) span: RecognitionSpan,
    pub(super) lookahead_end: RecognitionPos,
}

#[invariant(nucleus_or_rafsi.end <= *context_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct StressQuery {
    nucleus_or_rafsi: RecognitionSpan,
    context_end: RecognitionPos,
}

/// Memoized results for every recognizer in the stressed-word cycle.
///
/// Every table is a hash map. `new` stores no keys and allocates no square.
/// A map grows only when a body stores a key, so the memory of one cache is
/// proportional to the entries that run fills. The time bounds in this comment
/// are expected time: hash map lookup and insert are expected constant time,
/// not a worst-case bound.
///
/// `chars.len()` is not bounded. `Grammar::candidate_end` walks forward until
/// it sees a word separator, and one cache is sized to that whole span. The
/// span can be as long as the input. Callers reuse one cache across the
/// suffixes of an unspaced span, so a long run does not keep a cache per
/// suffix.
///
/// Key space for a candidate of `n` characters, with `m = n + 1`:
///
/// - Two-index keys are `O(m^2)`. The plain maps are `cmavo_word`,
///   `lojban_word`, `brivla_word`, `lujvo_slice`, `fuhivla_shape`,
///   `experimental_cgv`, `slinkuhi`, `post_word`,
///   `initial_rafsi_ends`, `extended_rafsi_ends`,
///   `any_extended_rafsi_starts`, `fuhivla_rafsi_base_ends`,
///   `stressed_extended_rafsi_ends`,
///   `stress_tail_reaches_boundary`, `prefix_post_word`,
///   `prefix_lojban_word`, and `cvcy_core_before`.
/// - `lujvo_from` and `lujvo_part_ranges` add `has_initial_rafsi`,
///   `fuhivla_shape_y` adds `allows_y`, and `fuhivla_head_policy` adds
///   `FuhivlaHeadPolicy`. Each flag has a constant number of values, so those
///   maps are still `O(m^2)`.
/// - Three-index keys are `O(m^3)`: `rafsi_string_from`, `rafsi_string_ending`,
///   `cmavo_post_word`, `nucleus_is_stressed`, `y_less_rafsi_unstressed`,
///   `cvv_rafsi_unstressed`, and `stressed_extended_rafsi`. Head folds also
///   keep both the span end and the lookahead end. A fu'ivla rafsi lookahead
///   reads past its `y`.
///
/// Those sizes are the key domains: every index combination a map can store.
/// A run stores the keys it reaches. In the measured families that reached
/// set stays quadratic. A stress-context span is one nucleus or one rafsi.
/// A `cmavo_post_word` prefix is one dictionary cmavo.
/// `rafsi_string_from` and `rafsi_string_ending` are reached with the span
/// end as the lookahead. The domain of those maps stays cubic. The entries
/// one run writes do not fill that domain.
///
/// Each memoized body runs once per reached key.
///
/// Lujvo analysis stores a path and the highest-index failure for each span
/// and initial-rafsi state. A caller merges the stored failure by index.
/// Each path node stores its own ranges and a reference to the tail path.
///
/// The rafsi-prefix tables store one selected y-less successor per position
/// and lookahead. Exact queries share the landing state for each consumed end
/// and lookahead. Prefix queries test only the ends that precede their
/// selected successor, or the bounded endings when no successor exists.
///
/// `nucleus_is_stressed_in_context`, `y_less_rafsi_is_unstressed_in_context`,
/// and `cvv_rafsi_is_unstressed_in_context` are three-index keys.
/// Syllable flags and both stress tails store the intermediate results at
/// each reached position. Consonantal chains share these flags and store
/// one result for each reached position and its terminal bounds. Syllable
/// endpoint queries reuse the list for the full lookahead and clip it at the
/// consumed span end.
///
/// The initial, extended, and stressed rafsi lists are memoized on their full
/// arguments. One body runs per key. The body walks those arguments once and
/// then reads the other memoized tables.
///
/// The bounds count work. They are not a cutoff. Every key still returns the
/// body's own answer.
#[invariant(true)]
#[derive(Clone, Debug)]
pub struct MorphologyRecognitionCache {
    state: Rc<RecognitionStorage>,
    cancellation: CancellationToken,
}

#[invariant(true)]
#[derive(Debug)]
pub(crate) struct RecognitionStorage {
    text: RecognitionText,
    pub(super) syllables: super::syllables::SyllableMemo,
    pub(super) heads: super::heads::HeadMemo,
    pub(super) lujvo_paths: super::lujvo_paths::LujvoPaths,
    pub(super) rafsi_prefix: super::rafsi_prefix::RafsiPrefixMemo,
    explicit_stress: RefCell<HashMap<RecognitionSpan, Rc<super::ExplicitStressPrefixes>>>,
    pub(super) shape_index: super::word_shape::ShapeIndex,
    pub(super) cmavo_form: RefCell<HashMap<BoundedRecognition, Option<super::cmavo_tail::Form>>>,
    pub(super) checked_cmavo: super::reference_checks::Checked<BoundedRecognition>,
    checked_two_nuclei: super::reference_checks::Checked<RecognitionSpan>,
    checked_nucleus_ends: super::reference_checks::Checked<RecognitionSpan>,
    #[cfg(feature = "expensive_contracts")]
    pub(super) reference_words: super::word_continuations::ReferenceWords,
    pub(super) word_continuations:
        super::recognition_eval::ForwardMemo<super::word_continuations::Query, bool>,
    pub(super) cmavo_tail:
        super::recognition_eval::ForwardMemo<BoundedRecognition, Option<super::cmavo_tail::Tail>>,
    #[cfg(test)]
    accounted: CacheSlotAccount,
    #[cfg(any(test, feature = "morphology_work_test_hook"))]
    owner: super::recognition_work::OwnerId,
    lujvo_from: RefCell<HashMap<LujvoQuery, bool>>,
    brivla_word: RefCell<HashMap<RecognitionSpan, bool>>,
    lujvo_slice: RefCell<HashMap<RecognitionSpan, bool>>,
    fuhivla_shape_y: RefCell<HashMap<FuhivlaShapeQuery, bool>>,
    fuhivla_shape: RefCell<HashMap<RecognitionSpan, bool>>,
    fuhivla_head_policy: RefCell<HashMap<FuhivlaHeadQuery, bool>>,
    experimental_cgv: RefCell<HashMap<RecognitionSpan, bool>>,
    slinkuhi: RefCell<HashMap<RecognitionSpan, bool>>,
    rafsi_string_from: RefCell<HashMap<BoundedRecognition, bool>>,
    rafsi_string_ending: RefCell<HashMap<BoundedRecognition, bool>>,
    initial_rafsi_ends: RefCell<HashMap<RecognitionSpan, Rc<[usize]>>>,
    extended_rafsi_ends: RefCell<HashMap<RecognitionSpan, Rc<[usize]>>>,
    any_extended_rafsi_starts: RefCell<HashMap<RecognitionSpan, bool>>,
    fuhivla_rafsi_base_ends: RefCell<HashMap<RecognitionSpan, Rc<[usize]>>>,
    stressed_extended_rafsi_ends: RefCell<HashMap<RecognitionSpan, Rc<[usize]>>>,
    stressed_extended_rafsi: RefCell<HashMap<BoundedRecognition, bool>>,
    stress_tail_reaches_boundary: RefCell<HashMap<LookaheadPoint, bool>>,
    nucleus_is_stressed: RefCell<HashMap<StressQuery, bool>>,
    y_less_rafsi_unstressed: RefCell<HashMap<StressQuery, bool>>,
    cvv_rafsi_unstressed: RefCell<HashMap<StressQuery, bool>>,
    /// `initial_rafsi* brivla_core` ending strictly before this span.
    pub(super) cvcy_core_before: super::recognition_eval::ForwardMemo<LookaheadPoint, bool>,
}

impl MorphologyRecognitionCache {
    /// The tables a plan shares with the parse that filled them.
    #[requires(true)]
    #[ensures(std::ptr::eq(ret, &*self.state))]
    pub(crate) fn storage(&self) -> &RecognitionStorage {
        &self.state
    }

    /// Share the tables under a new cancellation token.
    ///
    /// Adopting a cache rebinds it to the adopting session's token, so a
    /// tripped parse token cannot interrupt the plan and a tripped plan
    /// token stops the shared tables promptly.
    #[requires(true)]
    #[ensures(std::ptr::eq(ret.storage(), self.storage()))]
    pub(crate) fn with_cancellation_of(&self, cancellation: CancellationToken) -> Self {
        Self {
            state: Rc::clone(&self.state),
            cancellation,
        }
    }

    /// Once segmentation selects a word, its parts are rendered even if
    /// cancellation arrives. Only the word search can be interrupted here.
    #[requires(true)]
    #[ensures(std::ptr::eq(ret.chars(), self.chars()))]
    pub(super) fn for_emission(&self) -> Self {
        Self {
            state: Rc::clone(&self.state),
            cancellation: CancellationToken::never(),
        }
    }

    /// The spelling this cache was built for. Plans look their tables up by
    /// exact spelling, so sharing a cache across spellings is never sound.
    #[requires(true)]
    #[ensures(ret.len() == self.char_count())]
    pub fn chars(&self) -> &[char] {
        self.state.text.nuclei.chars()
    }

    #[requires(true)]
    #[ensures(ret == self.state.text.nuclei.chars().len())]
    pub(crate) fn char_count(&self) -> usize {
        self.state.text.nuclei.chars().len()
    }

    #[requires(true)]
    #[ensures(std::ptr::eq(ret.chars, self.chars()))]
    pub(crate) fn nuclei(&self) -> super::NucleusLookahead<'_> {
        let view = self.state.text.nuclei.read();
        #[cfg(test)]
        self.sync_index_payload();
        view
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn selected_nuclei(&self) -> &super::nucleus::SelectedNuclei {
        let view = self
            .state
            .text
            .selected_nuclei
            .get_or_init(|| super::nucleus::SelectedNuclei::new(self.nuclei()));
        #[cfg(test)]
        self.sync_index_payload();
        view
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    #[bityzba::expensive_ensures(super::reference_checks::once(self, &self.state.checked_two_nuclei, RecognitionSpan::new(start, end), ||
        ret == super::fresh_has_two_vocalic_nuclei(self.nuclei(), start, end)
    ))]
    pub(super) fn has_two_vocalic_nuclei(&self, start: usize, end: usize) -> bool {
        self.selected_nuclei().has_two(start, end)
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    #[bityzba::expensive_ensures(super::reference_checks::once(self, &self.state.checked_nucleus_ends, RecognitionSpan::new(start, end), ||
        ret.clone()
            .eq(super::fresh_cvcy_stressable_nucleus_ends(self.nuclei(), start, end))
    ))]
    pub(super) fn stressable_nucleus_ends(
        &self,
        start: usize,
        end: usize,
    ) -> impl Iterator<Item = usize> + Clone + '_ {
        self.selected_nuclei().stressable_ends(start, end)
    }

    #[cfg(any(test, feature = "morphology_work_test_hook"))]
    #[requires(start <= end && end <= limit && limit <= self.char_count())]
    #[ensures(true)]
    pub(super) fn note_context(&self, start: usize, end: usize, limit: usize) {
        super::recognition_work::reach(self.state.owner, start, end, limit);
    }

    #[requires(true)]
    #[ensures(ret.len() == self.char_count())]
    pub(crate) fn ranges(&self) -> &RangeFacts {
        let facts = self
            .state
            .text
            .ranges
            .get_or_init(|| RangeFacts::new(self.chars()));
        #[cfg(test)]
        self.sync_index_payload();
        facts
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn explicit_stress_prefixes(
        &self,
        start: usize,
        end: usize,
    ) -> Rc<super::ExplicitStressPrefixes> {
        let key = RecognitionSpan::new(start, end);
        if let Some(prefixes) = self.state.explicit_stress.borrow().get(&key) {
            return Rc::clone(prefixes);
        }
        super::count_recognition_work!(ExplicitStress, Evaluate);
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, end);
        let prefixes = Rc::new(super::ExplicitStressPrefixes::new(
            &self.chars()[start..end],
        ));
        #[cfg(test)]
        self.state
            .accounted
            .stress_slots
            .set(self.state.accounted.stress_slots.get() + prefixes.capacity());
        self.state
            .explicit_stress
            .borrow_mut()
            .insert(key, Rc::clone(&prefixes));
        self.sync_accounted();
        prefixes
    }

    #[requires(true)]
    #[ensures(ret.char_count() == chars.len())]
    #[ensures(!ret.is_cancelled())]
    #[ensures(ret.allocated_slots_for_contract() == 0)]
    pub(crate) fn new(chars: &[char]) -> Self {
        Self::with_cancellation(chars, CancellationToken::never())
    }

    #[requires(true)]
    #[ensures(ret.char_count() == chars.len())]
    #[ensures(ret.allocated_slots_for_contract() == 0)]
    pub(crate) fn with_cancellation(chars: &[char], cancellation: CancellationToken) -> Self {
        #[cfg(test)]
        CACHE_CONSTRUCTIONS.set(CACHE_CONSTRUCTIONS.get() + 1);
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        CONSTRUCTED_SPELLINGS.with_borrow_mut(|capture| {
            if let Some(spellings) = capture {
                spellings.push(chars.to_vec());
            }
        });
        let state = RecognitionStorage {
            text: RecognitionText::new(chars),
            syllables: super::syllables::SyllableMemo::new(),
            heads: super::heads::HeadMemo::new(),
            lujvo_paths: super::lujvo_paths::LujvoPaths::new(),
            rafsi_prefix: super::rafsi_prefix::RafsiPrefixMemo::new(),
            explicit_stress: RefCell::new(HashMap::new()),
            shape_index: super::word_shape::ShapeIndex::new(),
            cmavo_form: RefCell::new(HashMap::new()),
            checked_cmavo: Default::default(),
            checked_two_nuclei: Default::default(),
            checked_nucleus_ends: Default::default(),
            #[cfg(feature = "expensive_contracts")]
            reference_words: Default::default(),
            word_continuations: super::recognition_eval::ForwardMemo::new(),
            cmavo_tail: super::recognition_eval::ForwardMemo::new(),
            #[cfg(test)]
            accounted: CacheSlotAccount::new(chars.len()),
            #[cfg(any(test, feature = "morphology_work_test_hook"))]
            owner: super::recognition_work::owner(chars.len()),
            lujvo_from: RefCell::new(HashMap::new()),
            brivla_word: RefCell::new(HashMap::new()),
            lujvo_slice: RefCell::new(HashMap::new()),
            fuhivla_shape_y: RefCell::new(HashMap::new()),
            fuhivla_shape: RefCell::new(HashMap::new()),
            fuhivla_head_policy: RefCell::new(HashMap::new()),
            experimental_cgv: RefCell::new(HashMap::new()),
            slinkuhi: RefCell::new(HashMap::new()),
            rafsi_string_from: RefCell::new(HashMap::new()),
            rafsi_string_ending: RefCell::new(HashMap::new()),
            initial_rafsi_ends: RefCell::new(HashMap::new()),
            extended_rafsi_ends: RefCell::new(HashMap::new()),
            any_extended_rafsi_starts: RefCell::new(HashMap::new()),
            fuhivla_rafsi_base_ends: RefCell::new(HashMap::new()),
            stressed_extended_rafsi_ends: RefCell::new(HashMap::new()),
            stressed_extended_rafsi: RefCell::new(HashMap::new()),
            stress_tail_reaches_boundary: RefCell::new(HashMap::new()),
            nucleus_is_stressed: RefCell::new(HashMap::new()),
            y_less_rafsi_unstressed: RefCell::new(HashMap::new()),
            cvv_rafsi_unstressed: RefCell::new(HashMap::new()),
            cvcy_core_before: super::recognition_eval::ForwardMemo::new(),
        };
        let cache = Self {
            state: Rc::new(state),
            cancellation,
        };
        cache.sync_accounted();
        cache
    }

    /// One acquire load. Hot recognizers call this before doing any search.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn is_cancelled(&self) -> bool {
        self.cancellation.is_cancelled()
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn note_endpoint_payload(&self, endpoints: &Rc<[usize]>) {
        if !endpoints.is_empty()
            && self
                .state
                .accounted
                .endpoints
                .borrow_mut()
                .insert(Rc::as_ptr(endpoints))
        {
            self.state
                .accounted
                .payload
                .extend(super::recognition_payload::PayloadCounts {
                    endpoint_slots: endpoints.len(),
                    ..Default::default()
                });
        }
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    fn sync_index_payload(&self) {
        self.state
            .accounted
            .index_payload
            .resize(super::recognition_payload::PayloadCounts {
                index_slots: self.state.text.nuclei.capacity()
                    + self.state.text.ranges.get().map_or(0, RangeFacts::capacity)
                    + self
                        .state
                        .text
                        .selected_nuclei
                        .get()
                        .map_or(0, super::nucleus::SelectedNuclei::capacity)
                    + self.state.accounted.stress_slots.get(),
                // Count the allocated slots for cmavo tail records. Lujvo path
                // records and their range vectors own a separate allocation.
                witness_slots: self.state.cmavo_tail.capacity(),
                ..Default::default()
            });
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn sync_accounted(&self) {
        // Capacity is the number of hash slots, not the number of stored
        // keys. The live total is what a test compares with the old dense
        // squares. Production builds do not read it.
        #[cfg(test)]
        {
            self.sync_index_payload();
            let next = self.total_capacity();
            let previous = self.state.accounted.slots.get();
            self.state.accounted.slots.set(next);
            LIVE_SLOTS.with(|live| {
                let updated = live.get().saturating_sub(previous).saturating_add(next);
                live.set(updated);
                PEAK_SLOTS.with(|peak| {
                    if updated > peak.get() {
                        peak.set(updated);
                    }
                });
            });
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn total_capacity(&self) -> u64 {
        #[requires(true)]
        #[ensures(ret == u64::try_from(table.borrow().capacity()).unwrap_or(u64::MAX))]
        fn slots<K, V>(table: &RefCell<HashMap<K, V>>) -> u64 {
            u64::try_from(table.borrow().capacity()).unwrap_or(u64::MAX)
        }
        let syllable_slots = self.state.syllables.capacity();
        syllable_slots
            .saturating_add(self.state.heads.capacity())
            .saturating_add(slots(&self.state.lujvo_from))
            .saturating_add(slots(&self.state.brivla_word))
            .saturating_add(slots(&self.state.lujvo_slice))
            .saturating_add(slots(&self.state.fuhivla_shape_y))
            .saturating_add(slots(&self.state.fuhivla_shape))
            .saturating_add(slots(&self.state.fuhivla_head_policy))
            .saturating_add(slots(&self.state.experimental_cgv))
            .saturating_add(slots(&self.state.slinkuhi))
            .saturating_add(slots(&self.state.rafsi_string_from))
            .saturating_add(slots(&self.state.rafsi_string_ending))
            .saturating_add(slots(&self.state.initial_rafsi_ends))
            .saturating_add(slots(&self.state.extended_rafsi_ends))
            .saturating_add(slots(&self.state.any_extended_rafsi_starts))
            .saturating_add(slots(&self.state.fuhivla_rafsi_base_ends))
            .saturating_add(slots(&self.state.stressed_extended_rafsi_ends))
            .saturating_add(slots(&self.state.stressed_extended_rafsi))
            .saturating_add(slots(&self.state.stress_tail_reaches_boundary))
            .saturating_add(self.state.rafsi_prefix.capacity())
            .saturating_add(slots(&self.state.explicit_stress))
            .saturating_add(self.state.shape_index.capacity() as u64)
            .saturating_add(slots(&self.state.cmavo_form))
            .saturating_add(self.state.word_continuations.capacity() as u64)
            .saturating_add(self.state.cmavo_tail.capacity() as u64)
            .saturating_add(self.state.lujvo_paths.capacity())
            .saturating_add(slots(&self.state.nucleus_is_stressed))
            .saturating_add(slots(&self.state.y_less_rafsi_unstressed))
            .saturating_add(slots(&self.state.cvv_rafsi_unstressed))
            .saturating_add(self.state.cvcy_core_before.capacity() as u64)
    }

    /// Empty maps have capacity 0. The ensures on `new` evaluates this in
    /// every build, so the postcondition is the real slot total.
    #[requires(true)]
    #[ensures(ret == self.total_capacity())]
    fn allocated_slots_for_contract(&self) -> u64 {
        self.total_capacity()
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret == self.total_capacity())]
    pub(crate) fn allocated_slots(&self) -> u64 {
        self.total_capacity()
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn lujvo_from(
        &self,
        index: usize,
        end: usize,
        has_initial_rafsi: bool,
    ) -> Option<bool> {
        let key = LujvoQuery {
            span: RecognitionSpan::new(index, end),
            initial_state: InitialRafsiState::from_presence(has_initial_rafsi),
        };
        self.state.lujvo_from.borrow().get(&key).copied()
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.lujvo_from(index, end, has_initial_rafsi) == Some(result))]
    pub(crate) fn record_lujvo_from(
        &self,
        index: usize,
        end: usize,
        has_initial_rafsi: bool,
        result: bool,
    ) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(index, end, end);
        let key = LujvoQuery {
            span: RecognitionSpan::new(index, end),
            initial_state: InitialRafsiState::from_presence(has_initial_rafsi),
        };
        self.state.lujvo_from.borrow_mut().insert(key, result);
        self.sync_accounted();
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn brivla_word(&self, start: usize, end: usize) -> Option<bool> {
        span_get(&self.state.brivla_word, start, end)
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.brivla_word(start, end) == Some(value))]
    pub(crate) fn record_brivla_word(&self, start: usize, end: usize, value: bool) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, end);
        span_set(&self.state.brivla_word, start, end, value);
        self.sync_accounted();
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn lujvo_slice(&self, start: usize, end: usize) -> Option<bool> {
        span_get(&self.state.lujvo_slice, start, end)
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.lujvo_slice(start, end) == Some(value))]
    pub(crate) fn record_lujvo_slice(&self, start: usize, end: usize, value: bool) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, end);
        span_set(&self.state.lujvo_slice, start, end, value);
        self.sync_accounted();
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn fuhivla_shape_y(&self, start: usize, end: usize, allows_y: bool) -> Option<bool> {
        let key = FuhivlaShapeQuery {
            span: RecognitionSpan::new(start, end),
            y_policy: YPolicy::from_permission(allows_y),
        };
        self.state.fuhivla_shape_y.borrow().get(&key).copied()
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.fuhivla_shape_y(start, end, allows_y) == Some(value))]
    pub(crate) fn record_fuhivla_shape_y(
        &self,
        start: usize,
        end: usize,
        allows_y: bool,
        value: bool,
    ) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, end);
        let key = FuhivlaShapeQuery {
            span: RecognitionSpan::new(start, end),
            y_policy: YPolicy::from_permission(allows_y),
        };
        self.state.fuhivla_shape_y.borrow_mut().insert(key, value);
        self.sync_accounted();
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn fuhivla_shape(&self, start: usize, end: usize) -> Option<bool> {
        span_get(&self.state.fuhivla_shape, start, end)
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.fuhivla_shape(start, end) == Some(value))]
    pub(crate) fn record_fuhivla_shape(&self, start: usize, end: usize, value: bool) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, end);
        span_set(&self.state.fuhivla_shape, start, end, value);
        self.sync_accounted();
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn fuhivla_head_policy(
        &self,
        start: usize,
        end: usize,
        policy: FuhivlaHeadPolicy,
    ) -> Option<bool> {
        let key = FuhivlaHeadQuery {
            span: RecognitionSpan::new(start, end),
            head_policy: policy,
        };
        self.state.fuhivla_head_policy.borrow().get(&key).copied()
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.fuhivla_head_policy(start, end, policy) == Some(value))]
    pub(crate) fn record_fuhivla_head_policy(
        &self,
        start: usize,
        end: usize,
        policy: FuhivlaHeadPolicy,
        value: bool,
    ) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, end);
        let key = FuhivlaHeadQuery {
            span: RecognitionSpan::new(start, end),
            head_policy: policy,
        };
        self.state
            .fuhivla_head_policy
            .borrow_mut()
            .insert(key, value);
        self.sync_accounted();
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn experimental_cgv(&self, start: usize, end: usize) -> Option<bool> {
        span_get(&self.state.experimental_cgv, start, end)
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.experimental_cgv(start, end) == Some(value))]
    pub(crate) fn record_experimental_cgv(&self, start: usize, end: usize, value: bool) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, end);
        span_set(&self.state.experimental_cgv, start, end, value);
        self.sync_accounted();
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn slinkuhi(&self, start: usize, end: usize) -> Option<bool> {
        span_get(&self.state.slinkuhi, start, end)
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.slinkuhi(start, end) == Some(value))]
    pub(crate) fn record_slinkuhi(&self, start: usize, end: usize, value: bool) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, end);
        span_set(&self.state.slinkuhi, start, end, value);
        self.sync_accounted();
    }

    #[requires(start <= end && end <= lookahead_end && lookahead_end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn rafsi_string_from(
        &self,
        start: usize,
        end: usize,
        lookahead_end: usize,
    ) -> Option<bool> {
        let key = new!(BoundedRecognition {
            span: RecognitionSpan::new(start, end),
            lookahead_end: RecognitionPos(lookahead_end),
        });
        self.state.rafsi_string_from.borrow().get(&key).copied()
    }

    #[requires(start <= end && end <= lookahead_end && lookahead_end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.rafsi_string_from(start, end, lookahead_end) == Some(value))]
    pub(crate) fn record_rafsi_string_from(
        &self,
        start: usize,
        end: usize,
        lookahead_end: usize,
        value: bool,
    ) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, lookahead_end);
        let key = new!(BoundedRecognition {
            span: RecognitionSpan::new(start, end),
            lookahead_end: RecognitionPos(lookahead_end),
        });
        self.state.rafsi_string_from.borrow_mut().insert(key, value);
        self.sync_accounted();
    }

    #[requires(start <= end && end <= lookahead_end && lookahead_end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn rafsi_string_ending(
        &self,
        start: usize,
        end: usize,
        lookahead_end: usize,
    ) -> Option<bool> {
        let key = new!(BoundedRecognition {
            span: RecognitionSpan::new(start, end),
            lookahead_end: RecognitionPos(lookahead_end),
        });
        self.state.rafsi_string_ending.borrow().get(&key).copied()
    }

    #[requires(start <= end && end <= lookahead_end && lookahead_end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.rafsi_string_ending(start, end, lookahead_end) == Some(value))]
    pub(crate) fn record_rafsi_string_ending(
        &self,
        start: usize,
        end: usize,
        lookahead_end: usize,
        value: bool,
    ) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, lookahead_end);
        let key = new!(BoundedRecognition {
            span: RecognitionSpan::new(start, end),
            lookahead_end: RecognitionPos(lookahead_end),
        });
        self.state
            .rafsi_string_ending
            .borrow_mut()
            .insert(key, value);
        self.sync_accounted();
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn initial_rafsi_ends(&self, index: usize, end: usize) -> Option<Rc<[usize]>> {
        head_get(&self.state.initial_rafsi_ends, index, end)
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.initial_rafsi_ends(index, end).is_some_and(|ends| ends.len() == value.len()))]
    pub(crate) fn record_initial_rafsi_ends(&self, index: usize, end: usize, value: &Rc<[usize]>) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(index, end, end);
        #[cfg(test)]
        self.note_endpoint_payload(value);
        self.state
            .initial_rafsi_ends
            .borrow_mut()
            .insert(RecognitionSpan::new(index, end), Rc::clone(value));
        self.sync_accounted();
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn extended_rafsi_ends(&self, index: usize, end: usize) -> Option<Rc<[usize]>> {
        head_get(&self.state.extended_rafsi_ends, index, end)
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.extended_rafsi_ends(index, end).is_some_and(|ends| ends.len() == value.len()))]
    pub(crate) fn record_extended_rafsi_ends(&self, index: usize, end: usize, value: &Rc<[usize]>) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(index, end, end);
        #[cfg(test)]
        self.note_endpoint_payload(value);
        self.state
            .extended_rafsi_ends
            .borrow_mut()
            .insert(RecognitionSpan::new(index, end), Rc::clone(value));
        self.sync_accounted();
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn any_extended_rafsi_starts(&self, index: usize, end: usize) -> Option<bool> {
        span_get(&self.state.any_extended_rafsi_starts, index, end)
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.any_extended_rafsi_starts(index, end) == Some(value))]
    pub(crate) fn record_any_extended_rafsi_starts(&self, index: usize, end: usize, value: bool) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(index, end, end);
        span_set(&self.state.any_extended_rafsi_starts, index, end, value);
        self.sync_accounted();
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn fuhivla_rafsi_base_ends(&self, index: usize, end: usize) -> Option<Rc<[usize]>> {
        head_get(&self.state.fuhivla_rafsi_base_ends, index, end)
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.fuhivla_rafsi_base_ends(index, end).is_some_and(|ends| ends.len() == value.len()))]
    pub(crate) fn record_fuhivla_rafsi_base_ends(
        &self,
        index: usize,
        end: usize,
        value: &Rc<[usize]>,
    ) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(index, end, end);
        #[cfg(test)]
        self.note_endpoint_payload(value);
        self.state
            .fuhivla_rafsi_base_ends
            .borrow_mut()
            .insert(RecognitionSpan::new(index, end), Rc::clone(value));
        self.sync_accounted();
    }

    #[requires(start <= end && end <= limit && limit <= self.char_count())]
    #[ensures(true)]
    pub(super) fn stressed_extended_rafsi(
        &self,
        start: usize,
        end: usize,
        limit: usize,
    ) -> Option<bool> {
        let query = new!(BoundedRecognition {
            span: RecognitionSpan::new(start, end),
            lookahead_end: RecognitionPos(limit),
        });
        self.state
            .stressed_extended_rafsi
            .borrow()
            .get(&query)
            .copied()
    }

    #[requires(start <= end && end <= limit && limit <= self.char_count())]
    #[ensures(self.is_cancelled() || self.stressed_extended_rafsi(start, end, limit) == Some(value))]
    pub(super) fn record_stressed_extended_rafsi(
        &self,
        start: usize,
        end: usize,
        limit: usize,
        value: bool,
    ) {
        if self.is_cancelled() {
            return;
        }
        let query = new!(BoundedRecognition {
            span: RecognitionSpan::new(start, end),
            lookahead_end: RecognitionPos(limit),
        });
        #[cfg(test)]
        self.note_context(start, end, limit);
        self.state
            .stressed_extended_rafsi
            .borrow_mut()
            .insert(query, value);
        self.sync_accounted();
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn stressed_extended_rafsi_ends(
        &self,
        index: usize,
        end: usize,
    ) -> Option<Rc<[usize]>> {
        head_get(&self.state.stressed_extended_rafsi_ends, index, end)
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(
        self.is_cancelled()
            || self
                .stressed_extended_rafsi_ends(index, end)
                .is_some_and(|ends| ends.len() == value.len())
    )]
    pub(crate) fn record_stressed_extended_rafsi_ends(
        &self,
        index: usize,
        end: usize,
        value: &Rc<[usize]>,
    ) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(index, end, end);
        #[cfg(test)]
        self.note_endpoint_payload(value);
        self.state
            .stressed_extended_rafsi_ends
            .borrow_mut()
            .insert(RecognitionSpan::new(index, end), Rc::clone(value));
        self.sync_accounted();
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn stress_tail_reaches_boundary(&self, index: usize, end: usize) -> Option<bool> {
        let key = LookaheadPoint::new(index, end);
        self.state
            .stress_tail_reaches_boundary
            .borrow()
            .get(&key)
            .copied()
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.stress_tail_reaches_boundary(index, end) == Some(value))]
    pub(crate) fn record_stress_tail_reaches_boundary(
        &self,
        index: usize,
        end: usize,
        value: bool,
    ) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(index, end, end);
        let key = LookaheadPoint::new(index, end);
        self.state
            .stress_tail_reaches_boundary
            .borrow_mut()
            .insert(key, value);
        self.sync_accounted();
    }

    #[requires(start <= end && end <= context_end && context_end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn nucleus_is_stressed(
        &self,
        start: usize,
        end: usize,
        context_end: usize,
    ) -> Option<bool> {
        stress_get(&self.state.nucleus_is_stressed, start, end, context_end)
    }

    #[requires(start <= end && end <= context_end && context_end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.nucleus_is_stressed(start, end, context_end) == Some(value))]
    pub(crate) fn record_nucleus_is_stressed(
        &self,
        start: usize,
        end: usize,
        context_end: usize,
        value: bool,
    ) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, context_end);
        stress_set(
            &self.state.nucleus_is_stressed,
            start,
            end,
            context_end,
            value,
        );
        self.sync_accounted();
    }

    #[requires(start <= end && end <= context_end && context_end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn y_less_rafsi_unstressed(
        &self,
        start: usize,
        end: usize,
        context_end: usize,
    ) -> Option<bool> {
        stress_get(&self.state.y_less_rafsi_unstressed, start, end, context_end)
    }

    #[requires(start <= end && end <= context_end && context_end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.y_less_rafsi_unstressed(start, end, context_end) == Some(value))]
    pub(crate) fn record_y_less_rafsi_unstressed(
        &self,
        start: usize,
        end: usize,
        context_end: usize,
        value: bool,
    ) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, context_end);
        stress_set(
            &self.state.y_less_rafsi_unstressed,
            start,
            end,
            context_end,
            value,
        );
        self.sync_accounted();
    }

    #[requires(start <= end && end <= context_end && context_end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn cvv_rafsi_unstressed(
        &self,
        start: usize,
        end: usize,
        context_end: usize,
    ) -> Option<bool> {
        stress_get(&self.state.cvv_rafsi_unstressed, start, end, context_end)
    }

    #[requires(start <= end && end <= context_end && context_end <= self.char_count())]
    #[ensures(self.is_cancelled() || self.cvv_rafsi_unstressed(start, end, context_end) == Some(value))]
    pub(crate) fn record_cvv_rafsi_unstressed(
        &self,
        start: usize,
        end: usize,
        context_end: usize,
        value: bool,
    ) {
        if self.is_cancelled() {
            return;
        }
        note_recognition_body();
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        self.note_context(start, end, context_end);
        stress_set(
            &self.state.cvv_rafsi_unstressed,
            start,
            end,
            context_end,
            value,
        );
        self.sync_accounted();
    }
}

/// Remove this cache's slots from the live count when the cache drops.
#[cfg(test)]
#[invariant(true)]
#[derive(Debug)]
struct CacheSlotAccount {
    slots: Cell<u64>,
    payload: super::recognition_payload::PayloadAllocation,
    index_payload: super::recognition_payload::PayloadAllocation,
    stress_slots: Cell<usize>,
    endpoints: RefCell<std::collections::HashSet<*const [usize]>>,
}

#[cfg(test)]
impl CacheSlotAccount {
    #[requires(true)]
    #[ensures(ret.slots.get() == 0)]
    fn new(char_count: usize) -> Self {
        Self {
            slots: Cell::new(0),
            payload: super::recognition_payload::PayloadAllocation::new(
                super::recognition_payload::PayloadCounts {
                    normalized_bytes: char_count * std::mem::size_of::<char>(),
                    ..Default::default()
                },
            ),
            index_payload: super::recognition_payload::PayloadAllocation::new(Default::default()),
            stress_slots: Cell::new(0),
            endpoints: RefCell::new(std::collections::HashSet::new()),
        }
    }
}

#[cfg(test)]
impl Drop for CacheSlotAccount {
    #[requires(true)]
    #[ensures(true)]
    fn drop(&mut self) {
        let previous = self.slots.get();
        LIVE_SLOTS.with(|live| {
            live.set(live.get().saturating_sub(previous));
        });
    }
}

#[requires(start <= end)]
#[ensures(true)]
fn span_get(
    table: &RefCell<HashMap<RecognitionSpan, bool>>,
    start: usize,
    end: usize,
) -> Option<bool> {
    let key = RecognitionSpan::new(start, end);
    table.borrow().get(&key).copied()
}

#[requires(start <= end && end <= context_end)]
#[ensures(true)]
fn stress_get(
    table: &RefCell<HashMap<StressQuery, bool>>,
    start: usize,
    end: usize,
    context_end: usize,
) -> Option<bool> {
    let key = new!(StressQuery {
        nucleus_or_rafsi: RecognitionSpan::new(start, end),
        context_end: RecognitionPos(context_end),
    });
    table.borrow().get(&key).copied()
}

#[requires(start <= end && end <= context_end)]
#[ensures(stress_get(table, start, end, context_end) == Some(value))]
fn stress_set(
    table: &RefCell<HashMap<StressQuery, bool>>,
    start: usize,
    end: usize,
    context_end: usize,
    value: bool,
) {
    let key = new!(StressQuery {
        nucleus_or_rafsi: RecognitionSpan::new(start, end),
        context_end: RecognitionPos(context_end),
    });
    table.borrow_mut().insert(key, value);
}

#[requires(start <= end)]
#[ensures(span_get(table, start, end) == Some(value))]
fn span_set(
    table: &RefCell<HashMap<RecognitionSpan, bool>>,
    start: usize,
    end: usize,
    value: bool,
) {
    let key = RecognitionSpan::new(start, end);
    table.borrow_mut().insert(key, value);
}

#[requires(start <= end)]
#[ensures(true)]
fn head_get(
    table: &RefCell<HashMap<RecognitionSpan, Rc<[usize]>>>,
    start: usize,
    end: usize,
) -> Option<Rc<[usize]>> {
    let key = RecognitionSpan::new(start, end);
    table.borrow().get(&key).cloned()
}
