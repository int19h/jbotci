//! Memo tables for the morphology recognizers that call one another.
//!
//! The cache holds two kinds of tables.
//!
//! The plain maps store finished results only. A plain lookup returns
//! `None` before the body runs. The body stores its result when it
//! ends, and the next lookup reads that result. No plain map marks a
//! key as in progress. For a plain map, no check detects a body that
//! asks for its own key. Such a call does not end. Do not add it.
//!
//! The forward tables use `ForwardMemo` in `recognition_eval`. A
//! forward table stores an in-progress mark for a key before it runs
//! the body for that key. A body that asks for its own key fails at
//! once. The memo reports that the recognizer depends on a state
//! under evaluation. Do not add such a call. Ask for a later start,
//! an earlier end, or a key that the current body does not hold.
//!
//! The guard of a forward evaluation removes every unfinished entry
//! when the evaluation ends early. This covers cancellation and
//! unwinding. A later call then runs the body again from the start.
//! Finished entries stay in the table.
//!
//! A stored result is the value the body returned. Nothing cuts a
//! result off by depth, steps, or time. Each body runs once for each
//! key that a request reaches.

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
    stress_window: OnceCell<super::nucleus::StressWindow>,
}

impl RecognitionText {
    #[requires(true)]
    #[ensures(ret.nuclei.chars().len() == chars.len())]
    fn new(chars: &[char]) -> Self {
        new!(RecognitionText {
            nuclei: super::nucleus::IndexedNuclei::owned(chars),
            ranges: OnceCell::new(),
            selected_nuclei: OnceCell::new(),
            stress_window: OnceCell::new(),
        })
    }
}

#[cfg(test)]
thread_local! {
    pub(super) static CACHE_CONSTRUCTIONS: Cell<usize> = const { Cell::new(0) };
    static RECOGNITION_BODIES: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("morphology recognition body") };
    static SYLLABLE_STEPS: jbotci_budget::WorkCounter =
        const { jbotci_budget::WorkCounter::new("syllable scan") };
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
    RECOGNITION_BODIES.with(jbotci_budget::WorkCounter::charge);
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
    SYLLABLE_STEPS.with(jbotci_budget::WorkCounter::charge);
}

/// Start a test guard for the body-execution counter.
///
/// The previous count and cap are restored when the guard drops, including
/// after a panic, so a later test on the same thread is not held to this
/// test's budget.
#[cfg(test)]
#[requires(true)]
#[ensures(ret.count() == 0)]
pub(crate) fn begin_recognition_body_budget(cap: u64) -> jbotci_budget::WorkCounterGuard {
    jbotci_budget::WorkCounterGuard::begin(&RECOGNITION_BODIES, Some(cap))
}

/// Start a test guard for the syllable-scan counter.
#[cfg(test)]
#[requires(true)]
#[ensures(ret.count() == 0)]
pub(crate) fn begin_syllable_step_budget(cap: u64) -> jbotci_budget::WorkCounterGuard {
    jbotci_budget::WorkCounterGuard::begin(&SYLLABLE_STEPS, Some(cap))
}

/// Test guard for the live table entries of every cache on this thread.
///
/// `begin` sets the peak watermark to the entries already live, and `get`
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
/// proportional to the entries that a run fills. The time bounds in this
/// comment are expected time. Hash map lookup and insert take expected
/// constant time. They give no worst-case bound.
///
/// `chars.len()` has no bound. `Segmenter::candidate_end` reads its
/// boundary from `SourceRecognitionIndex`, which the grammar owns. The
/// index stores the next separator for each source position, so the
/// lookup does not scan the text. One cache holds the stripped letters
/// of one region. The region can be as long as the input. Callers reuse
/// one cache across the suffixes of an unspaced span, so a long run
/// does not keep a cache for each suffix.
///
/// The cache holds plain maps and forward tables. The module comment
/// states the difference. The current tables are these.
///
/// Plain maps in this type: `stress_memo`, `cmavo_form`,
/// `cmavo_chain`, `lujvo_from`, `brivla_word`, `lujvo_slice`, `fuhivla_shape_y`,
/// `fuhivla_shape`, `fuhivla_head_policy`, `experimental_cgv`,
/// `slinkuhi`, `rafsi_string_from`, `rafsi_string_ending`,
/// `initial_rafsi_ends`, `extended_rafsi_ends`,
/// `any_extended_rafsi_starts`, `fuhivla_rafsi_base_ends`,
/// `stressed_extended_rafsi_ends`, `stressed_extended_rafsi`,
/// `stress_tail_reaches_boundary`, `nucleus_is_stressed`,
/// `y_less_rafsi_unstressed`, and `cvv_rafsi_unstressed`.
///
/// Plain maps in the sub-memos: `syllables` stores syllable ends and
/// implicit stress. `heads` stores head eligibility and the
/// two-syllable test. `rafsi_prefix` stores the selected y-less
/// successor. The nucleus views, the range facts, and the selected
/// nuclei live in `RecognitionText`. They are indexes over the same
/// letters, not result maps.
///
/// Forward tables: `syllables` stores syllable flags, consonantal
/// chains, and stress tails. `heads` stores head folds. `lujvo_paths`
/// stores lujvo parses. `rafsi_prefix` stores rafsi landings and
/// rafsi starts. `word_shape` stores the first shape event. This type
/// stores word continuations, cmavo tails, and the CVCy core test in
/// `word_continuations`, `cmavo_tail`, and `cvcy_core_before`. The
/// evaluation guard removes the unfinished entries of a forward table
/// when its evaluation ends early, as the module comment states.
///
/// Each record method stores nothing after the token of this cache
/// trips. A forward evaluation polls the same token before and after
/// each step. Reuse for a new request rebinds the token with
/// `with_cancellation_of`, so the polls always read the current
/// request.
///
/// Key space for a candidate of `n` characters, with `m = n + 1`:
///
/// - Two-index keys take `O(m^2)` space. They are the `RecognitionSpan`
///   keys, the `LookaheadPoint` keys (`cmavo_chain` among them), the syllable query (a point and
///   a kind), the head eligibility query (a point and a kind), and
///   the shape scan query (a start, a view end, and a kind).
/// - `lujvo_from` and the `lujvo_paths` parse add the initial-rafsi
///   state. `fuhivla_shape_y` adds the `y` rule. `fuhivla_head_policy`
///   adds the head rule. The syllable stress tails add a terminal to
///   a point. The `word_continuations` prefix queries add a word mode
///   to a start and a context end. Each flag has a fixed small number
///   of values, so these keys still take `O(m^2)` space.
/// - Three-index keys take `O(m^3)` space. They are `cmavo_form`,
///   `cmavo_tail`, the `rafsi_prefix` landings, `rafsi_string_from`,
///   `rafsi_string_ending`, and `stressed_extended_rafsi`, each with
///   a span and a lookahead end; the stress queries
///   `nucleus_is_stressed`, `y_less_rafsi_unstressed`, and
///   `cvv_rafsi_unstressed`, each with a span and a context end; the
///   chain query and the head fold query, each with a point, an end,
///   and a lookahead end; and the word candidate query, with an
///   origin, a next end, and a context end. A fu'ivla rafsi lookahead
///   reads past its `y`.
///
/// These sizes are the key domains. A domain lists every index
/// combination that a map can store. A run stores only the keys that
/// it reaches. In the measured families, the reached set stays
/// quadratic. A stress-context span is one nucleus or one rafsi.
/// `rafsi_string_from` and `rafsi_string_ending` are reached with
/// the span end as the lookahead. Their domain stays cubic. The
/// entries of one run do not fill that domain.
///
/// Each memoized body runs once for each reached key.
///
/// Lujvo analysis stores a path and the highest-index failure for
/// each span and initial-rafsi state. A caller merges the stored
/// failure by its index. Each path node stores its own ranges and a
/// reference to the tail path.
///
/// The rafsi-prefix tables store one selected y-less successor for
/// each position and lookahead. Exact queries share the landing
/// state for each consumed end and lookahead. Prefix queries test
/// only the ends before their selected successor. When no successor
/// exists, they test the bounded endings.
///
/// Syllable flags and both stress tails store the result at each
/// reached position. Consonantal chains share these flags. A chain
/// stores one result for each reached position with its terminal
/// bounds. A syllable end query reuses the list for the full
/// lookahead and cuts the list at the consumed span end.
///
/// The initial, extended, and stressed rafsi lists keep their full
/// arguments as keys. One body runs for each key. The body walks its
/// arguments once and then reads the other tables.
///
/// The bounds count work. They are not a cutoff. Each key still
/// returns the answer of its own body.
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
    stress_memo: super::nucleus::StressMemo,
    pub(super) shape_index: super::word_shape::ShapeIndex,
    pub(super) cmavo_form: RefCell<HashMap<BoundedRecognition, Option<super::cmavo_tail::Form>>>,
    pub(super) cmavo_chain: RefCell<HashMap<LookaheadPoint, Option<super::cmavo_tail::ChainStep>>>,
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
    fuhivla_shape_y: RefCell<HashMap<FuhivlaShapeQuery, Result<(), super::BorrowingShapeFailure>>>,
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

    /// True when this handle polls the given token. Token equality is
    /// pointer equality, so the check is one comparison.
    #[requires(true)]
    #[ensures(ret == (self.cancellation == *token))]
    pub(crate) fn polls(&self, token: &CancellationToken) -> bool {
        self.cancellation == *token
    }

    /// Share the stored results under a new cancellation token.
    ///
    /// The new cache reads and writes the same tables as this cache. Only
    /// the token differs. A caller that reuses a cache for a new request
    /// calls this method with the token of that request, so every lookup
    /// polls the current request and no other request.
    #[requires(true)]
    #[ensures(std::ptr::eq(ret.chars(), self.chars()))]
    #[ensures(ret.polls(cancellation))]
    pub(crate) fn with_cancellation_of(&self, cancellation: &CancellationToken) -> Self {
        Self {
            state: Rc::clone(&self.state),
            cancellation: cancellation.clone(),
        }
    }

    /// Once segmentation selects a word, its parts are rendered even if
    /// cancellation arrives. Only the word search can be interrupted here.
    #[requires(true)]
    #[ensures(std::ptr::eq(ret.chars(), self.chars()))]
    pub(super) fn for_emission(&self) -> Self {
        self.with_cancellation_of(&CancellationToken::never())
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

    #[requires(start <= end && end <= limit && limit <= self.char_count())]
    #[ensures(true)]
    pub(super) fn note_context(&self, start: usize, end: usize, limit: usize) {
        // The gate sits inside this method. Each call site then reads its
        // key in every build, and no call site can choose a wrong gate.
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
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

    /// The ends after `start` where a brivla that starts at `start` can end
    /// before the end of the letters: the stress is penultimate there and the
    /// last letter is a vocalic nucleus. Only ends in the window after the
    /// first unexempt mark are listed. Claims K0, K and K2 of #1253 show that
    /// no other end passes the brivla tests. The contracts of the callers
    /// compare their results with the walk over every end.
    #[requires(start <= self.char_count())]
    #[bityzba::expensive_requires(self.nuclei().is_comma_free(start, self.char_count()))]
    #[ensures(ret.as_slice().iter().all(|end| *end > start && *end <= self.char_count()))]
    #[bityzba::expensive_ensures(super::reference_checks::compare(|| {
        let chars = self.chars();
        let reference = super::ExplicitStressPrefixes::new(&chars[start..]);
        let window = self.stress_window();
        window.first_mark(start).map_or(ret.as_slice().is_empty(), |mark| {
            (mark + 1..=window.stop(mark)).all(|end| {
                ret.as_slice().contains(&end)
                    == (reference.at(end - start) == super::ExplicitStress::Penultimate
                        && super::ends_with_vocalic_nucleus(chars, start, end))
            })
        })
    }), "the window list is the full walk inside the window")]
    pub(crate) fn penultimate_stress_ends(&self, start: usize) -> super::nucleus::PenultimateEnds {
        self.state
            .stress_memo
            .ends(self.chars(), self.stress_window(), start)
    }

    #[requires(true)]
    #[ensures(true)]
    fn stress_window(&self) -> &super::nucleus::StressWindow {
        self.state
            .text
            .stress_window
            .get_or_init(|| super::nucleus::StressWindow::new(self.chars()))
    }

    /// Whether the scan of nuclei from `start` reaches a stressable nucleus
    /// that ends at `end` and that is not the first stressable one.
    #[requires(start < end && end < self.char_count())]
    #[ensures(true)]
    pub(super) fn is_later_stressable_end(&self, start: usize, end: usize) -> bool {
        self.selected_nuclei()
            .is_later_stressable_end(self.chars(), start, end)
    }

    #[requires(true)]
    #[ensures(ret.char_count() == chars.len())]
    #[ensures(!ret.is_cancelled_uninstrumented())]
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
            stress_memo: super::nucleus::StressMemo::default(),
            shape_index: super::word_shape::ShapeIndex::new(),
            cmavo_chain: RefCell::new(HashMap::new()),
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
        #[cfg(feature = "expensive_contracts")]
        if super::reference_checks::checking() {
            return self.cancellation.is_cancelled_uninstrumented();
        }
        self.cancellation.is_cancelled()
    }

    /// Read the flag without stage, counting, or trip instrumentation for
    /// postconditions and reference-check guards.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn is_cancelled_uninstrumented(&self) -> bool {
        self.cancellation.is_cancelled_uninstrumented()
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
                index_slots: self.state.text.nuclei.entries()
                    + self.state.text.ranges.get().map_or(0, RangeFacts::capacity)
                    + self
                        .state
                        .text
                        .selected_nuclei
                        .get()
                        .map_or(0, super::nucleus::SelectedNuclei::capacity)
                    + self
                        .state
                        .text
                        .stress_window
                        .get()
                        .map_or(0, super::nucleus::StressWindow::capacity),
                // Count the stored cmavo tail records. Lujvo path records and
                // their range vectors are counted by their own allocation.
                witness_slots: self.state.cmavo_tail.entries(),
                ..Default::default()
            });
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn sync_accounted(&self) {
        // The live total counts stored entries, not hash slots. A table
        // grows its slots in steps, so only the entry count is an exact
        // function of the work. Production builds do not read it.
        #[cfg(test)]
        {
            self.sync_index_payload();
            let next = self.total_entries();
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
            .saturating_add(self.state.stress_memo.capacity())
            .saturating_add(self.state.shape_index.capacity() as u64)
            .saturating_add(slots(&self.state.cmavo_form))
            .saturating_add(slots(&self.state.cmavo_chain))
            .saturating_add(self.state.word_continuations.capacity() as u64)
            .saturating_add(self.state.cmavo_tail.capacity() as u64)
            .saturating_add(self.state.lujvo_paths.capacity())
            .saturating_add(slots(&self.state.nucleus_is_stressed))
            .saturating_add(slots(&self.state.y_less_rafsi_unstressed))
            .saturating_add(slots(&self.state.cvv_rafsi_unstressed))
            .saturating_add(self.state.cvcy_core_before.capacity() as u64)
    }

    /// The number of stored entries of every table. It mirrors
    /// `total_capacity`, with entries in place of slots.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret <= self.total_capacity())]
    fn total_entries(&self) -> u64 {
        #[requires(true)]
        #[ensures(ret == table.borrow().len() as u64)]
        fn entries<K, V>(table: &RefCell<HashMap<K, V>>) -> u64 {
            table.borrow().len() as u64
        }
        self.state.syllables.entries()
            + self.state.heads.entries()
            + entries(&self.state.lujvo_from)
            + entries(&self.state.brivla_word)
            + entries(&self.state.lujvo_slice)
            + entries(&self.state.fuhivla_shape_y)
            + entries(&self.state.fuhivla_shape)
            + entries(&self.state.fuhivla_head_policy)
            + entries(&self.state.experimental_cgv)
            + entries(&self.state.slinkuhi)
            + entries(&self.state.rafsi_string_from)
            + entries(&self.state.rafsi_string_ending)
            + entries(&self.state.initial_rafsi_ends)
            + entries(&self.state.extended_rafsi_ends)
            + entries(&self.state.any_extended_rafsi_starts)
            + entries(&self.state.fuhivla_rafsi_base_ends)
            + entries(&self.state.stressed_extended_rafsi_ends)
            + entries(&self.state.stressed_extended_rafsi)
            + entries(&self.state.stress_tail_reaches_boundary)
            + self.state.rafsi_prefix.entries()
            + self.state.stress_memo.entries()
            + self.state.shape_index.entries() as u64
            + entries(&self.state.cmavo_form)
            + entries(&self.state.cmavo_chain)
            + self.state.word_continuations.entries() as u64
            + self.state.cmavo_tail.entries() as u64
            + self.state.lujvo_paths.entries()
            + entries(&self.state.nucleus_is_stressed)
            + entries(&self.state.y_less_rafsi_unstressed)
            + entries(&self.state.cvv_rafsi_unstressed)
            + self.state.cvcy_core_before.entries() as u64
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

    /// Store one plain-map result. This one place holds the store rule:
    /// store nothing after the token trips, count the body for its own
    /// map, record the context, insert, and sync the slot count. Each
    /// `record_*` method is one call to this function, so a new plain
    /// map cannot skip a part of the rule.
    #[requires(start <= end && end <= limit && limit <= self.char_count())]
    #[ensures(true)]
    fn record_memo<K, V>(
        &self,
        count: impl Fn(),
        table: &RefCell<HashMap<K, V>>,
        key: K,
        value: V,
        endpoints: Option<&Rc<[usize]>>,
        start: usize,
        end: usize,
        limit: usize,
    ) where
        K: std::hash::Hash + Eq,
    {
        if self.is_cancelled() {
            return;
        }
        // The endpoint payload counts only a stored value. It sits after
        // the return above, so a cancelled call leaves it unchanged.
        // Without this statement, `endpoints` is unused when the test-only
        // read below is absent.
        let _ = endpoints;
        #[cfg(test)]
        if let Some(endpoints) = endpoints {
            self.note_endpoint_payload(endpoints);
        }
        note_recognition_body();
        count();
        self.note_context(start, end, limit);
        table.borrow_mut().insert(key, value);
        self.sync_accounted();
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled_uninstrumented() || self.lujvo_from(index, end, has_initial_rafsi) == Some(result))]
    pub(crate) fn record_lujvo_from(
        &self,
        index: usize,
        end: usize,
        has_initial_rafsi: bool,
        result: bool,
    ) {
        let key = LujvoQuery {
            span: RecognitionSpan::new(index, end),
            initial_state: InitialRafsiState::from_presence(has_initial_rafsi),
        };
        self.record_memo(
            || super::count_recognition_work!(LujvoFrom, Evaluate),
            &self.state.lujvo_from,
            key,
            result,
            None,
            index,
            end,
            end,
        );
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn brivla_word(&self, start: usize, end: usize) -> Option<bool> {
        span_get(&self.state.brivla_word, start, end)
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled_uninstrumented() || self.brivla_word(start, end) == Some(value))]
    pub(crate) fn record_brivla_word(&self, start: usize, end: usize, value: bool) {
        self.record_memo(
            || super::count_recognition_work!(BrivlaWord, Evaluate),
            &self.state.brivla_word,
            RecognitionSpan::new(start, end),
            value,
            None,
            start,
            end,
            end,
        );
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn lujvo_slice(&self, start: usize, end: usize) -> Option<bool> {
        span_get(&self.state.lujvo_slice, start, end)
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled_uninstrumented() || self.lujvo_slice(start, end) == Some(value))]
    pub(crate) fn record_lujvo_slice(&self, start: usize, end: usize, value: bool) {
        self.record_memo(
            || super::count_recognition_work!(LujvoSlice, Evaluate),
            &self.state.lujvo_slice,
            RecognitionSpan::new(start, end),
            value,
            None,
            start,
            end,
            end,
        );
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn fuhivla_shape_y(
        &self,
        start: usize,
        end: usize,
        allows_y: bool,
    ) -> Option<Result<(), super::BorrowingShapeFailure>> {
        let key = FuhivlaShapeQuery {
            span: RecognitionSpan::new(start, end),
            y_policy: YPolicy::from_permission(allows_y),
        };
        self.state.fuhivla_shape_y.borrow().get(&key).copied()
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled_uninstrumented() || self.fuhivla_shape_y(start, end, allows_y) == Some(value))]
    pub(crate) fn record_fuhivla_shape_y(
        &self,
        start: usize,
        end: usize,
        allows_y: bool,
        value: Result<(), super::BorrowingShapeFailure>,
    ) {
        let key = FuhivlaShapeQuery {
            span: RecognitionSpan::new(start, end),
            y_policy: YPolicy::from_permission(allows_y),
        };
        self.record_memo(
            || super::count_recognition_work!(FuhivlaShapeY, Evaluate),
            &self.state.fuhivla_shape_y,
            key,
            value,
            None,
            start,
            end,
            end,
        );
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn fuhivla_shape(&self, start: usize, end: usize) -> Option<bool> {
        span_get(&self.state.fuhivla_shape, start, end)
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled_uninstrumented() || self.fuhivla_shape(start, end) == Some(value))]
    pub(crate) fn record_fuhivla_shape(&self, start: usize, end: usize, value: bool) {
        self.record_memo(
            || super::count_recognition_work!(FuhivlaShape, Evaluate),
            &self.state.fuhivla_shape,
            RecognitionSpan::new(start, end),
            value,
            None,
            start,
            end,
            end,
        );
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
    #[ensures(self.is_cancelled_uninstrumented() || self.fuhivla_head_policy(start, end, policy) == Some(value))]
    pub(crate) fn record_fuhivla_head_policy(
        &self,
        start: usize,
        end: usize,
        policy: FuhivlaHeadPolicy,
        value: bool,
    ) {
        let key = FuhivlaHeadQuery {
            span: RecognitionSpan::new(start, end),
            head_policy: policy,
        };
        self.record_memo(
            || super::count_recognition_work!(FuhivlaHeadPolicy, Evaluate),
            &self.state.fuhivla_head_policy,
            key,
            value,
            None,
            start,
            end,
            end,
        );
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn experimental_cgv(&self, start: usize, end: usize) -> Option<bool> {
        span_get(&self.state.experimental_cgv, start, end)
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled_uninstrumented() || self.experimental_cgv(start, end) == Some(value))]
    pub(crate) fn record_experimental_cgv(&self, start: usize, end: usize, value: bool) {
        self.record_memo(
            || super::count_recognition_work!(ExperimentalCgv, Evaluate),
            &self.state.experimental_cgv,
            RecognitionSpan::new(start, end),
            value,
            None,
            start,
            end,
            end,
        );
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn slinkuhi(&self, start: usize, end: usize) -> Option<bool> {
        span_get(&self.state.slinkuhi, start, end)
    }

    #[requires(start <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled_uninstrumented() || self.slinkuhi(start, end) == Some(value))]
    pub(crate) fn record_slinkuhi(&self, start: usize, end: usize, value: bool) {
        self.record_memo(
            || super::count_recognition_work!(SlinkuhiMap, Evaluate),
            &self.state.slinkuhi,
            RecognitionSpan::new(start, end),
            value,
            None,
            start,
            end,
            end,
        );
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
    #[ensures(self.is_cancelled_uninstrumented() || self.rafsi_string_from(start, end, lookahead_end) == Some(value))]
    pub(crate) fn record_rafsi_string_from(
        &self,
        start: usize,
        end: usize,
        lookahead_end: usize,
        value: bool,
    ) {
        let key = new!(BoundedRecognition {
            span: RecognitionSpan::new(start, end),
            lookahead_end: RecognitionPos(lookahead_end),
        });
        self.record_memo(
            || super::count_recognition_work!(RafsiStringFrom, Evaluate),
            &self.state.rafsi_string_from,
            key,
            value,
            None,
            start,
            end,
            lookahead_end,
        );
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
    #[ensures(self.is_cancelled_uninstrumented() || self.rafsi_string_ending(start, end, lookahead_end) == Some(value))]
    pub(crate) fn record_rafsi_string_ending(
        &self,
        start: usize,
        end: usize,
        lookahead_end: usize,
        value: bool,
    ) {
        let key = new!(BoundedRecognition {
            span: RecognitionSpan::new(start, end),
            lookahead_end: RecognitionPos(lookahead_end),
        });
        self.record_memo(
            || super::count_recognition_work!(RafsiStringEnding, Evaluate),
            &self.state.rafsi_string_ending,
            key,
            value,
            None,
            start,
            end,
            lookahead_end,
        );
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn initial_rafsi_ends(&self, index: usize, end: usize) -> Option<Rc<[usize]>> {
        head_get(&self.state.initial_rafsi_ends, index, end)
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled_uninstrumented() || self.initial_rafsi_ends(index, end).is_some_and(|ends| ends.len() == value.len()))]
    pub(crate) fn record_initial_rafsi_ends(&self, index: usize, end: usize, value: &Rc<[usize]>) {
        self.record_memo(
            || super::count_recognition_work!(InitialRafsiEnds, Evaluate),
            &self.state.initial_rafsi_ends,
            RecognitionSpan::new(index, end),
            Rc::clone(value),
            Some(value),
            index,
            end,
            end,
        );
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn extended_rafsi_ends(&self, index: usize, end: usize) -> Option<Rc<[usize]>> {
        head_get(&self.state.extended_rafsi_ends, index, end)
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled_uninstrumented() || self.extended_rafsi_ends(index, end).is_some_and(|ends| ends.len() == value.len()))]
    pub(crate) fn record_extended_rafsi_ends(&self, index: usize, end: usize, value: &Rc<[usize]>) {
        self.record_memo(
            || super::count_recognition_work!(ExtendedRafsiEnds, Evaluate),
            &self.state.extended_rafsi_ends,
            RecognitionSpan::new(index, end),
            Rc::clone(value),
            Some(value),
            index,
            end,
            end,
        );
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn any_extended_rafsi_starts(&self, index: usize, end: usize) -> Option<bool> {
        span_get(&self.state.any_extended_rafsi_starts, index, end)
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled_uninstrumented() || self.any_extended_rafsi_starts(index, end) == Some(value))]
    pub(crate) fn record_any_extended_rafsi_starts(&self, index: usize, end: usize, value: bool) {
        self.record_memo(
            || super::count_recognition_work!(AnyExtendedRafsiStarts, Evaluate),
            &self.state.any_extended_rafsi_starts,
            RecognitionSpan::new(index, end),
            value,
            None,
            index,
            end,
            end,
        );
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(true)]
    pub(crate) fn fuhivla_rafsi_base_ends(&self, index: usize, end: usize) -> Option<Rc<[usize]>> {
        head_get(&self.state.fuhivla_rafsi_base_ends, index, end)
    }

    #[requires(index <= end && end <= self.char_count())]
    #[ensures(self.is_cancelled_uninstrumented() || self.fuhivla_rafsi_base_ends(index, end).is_some_and(|ends| ends.len() == value.len()))]
    pub(crate) fn record_fuhivla_rafsi_base_ends(
        &self,
        index: usize,
        end: usize,
        value: &Rc<[usize]>,
    ) {
        self.record_memo(
            || super::count_recognition_work!(FuhivlaRafsiBaseEnds, Evaluate),
            &self.state.fuhivla_rafsi_base_ends,
            RecognitionSpan::new(index, end),
            Rc::clone(value),
            Some(value),
            index,
            end,
            end,
        );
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
    #[ensures(self.is_cancelled_uninstrumented() || self.stressed_extended_rafsi(start, end, limit) == Some(value))]
    pub(super) fn record_stressed_extended_rafsi(
        &self,
        start: usize,
        end: usize,
        limit: usize,
        value: bool,
    ) {
        let query = new!(BoundedRecognition {
            span: RecognitionSpan::new(start, end),
            lookahead_end: RecognitionPos(limit),
        });
        self.record_memo(
            || super::count_recognition_work!(StressedExtendedRafsi, Evaluate),
            &self.state.stressed_extended_rafsi,
            query,
            value,
            None,
            start,
            end,
            limit,
        );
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
        self.is_cancelled_uninstrumented()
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
        self.record_memo(
            || super::count_recognition_work!(StressedExtendedRafsiEnds, Evaluate),
            &self.state.stressed_extended_rafsi_ends,
            RecognitionSpan::new(index, end),
            Rc::clone(value),
            Some(value),
            index,
            end,
            end,
        );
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
    #[ensures(self.is_cancelled_uninstrumented() || self.stress_tail_reaches_boundary(index, end) == Some(value))]
    pub(crate) fn record_stress_tail_reaches_boundary(
        &self,
        index: usize,
        end: usize,
        value: bool,
    ) {
        let key = LookaheadPoint::new(index, end);
        self.record_memo(
            || super::count_recognition_work!(StressTailReachesBoundary, Evaluate),
            &self.state.stress_tail_reaches_boundary,
            key,
            value,
            None,
            index,
            end,
            end,
        );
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
    #[ensures(self.is_cancelled_uninstrumented() || self.nucleus_is_stressed(start, end, context_end) == Some(value))]
    pub(crate) fn record_nucleus_is_stressed(
        &self,
        start: usize,
        end: usize,
        context_end: usize,
        value: bool,
    ) {
        let key = new!(StressQuery {
            nucleus_or_rafsi: RecognitionSpan::new(start, end),
            context_end: RecognitionPos(context_end),
        });
        self.record_memo(
            || super::count_recognition_work!(NucleusIsStressed, Evaluate),
            &self.state.nucleus_is_stressed,
            key,
            value,
            None,
            start,
            end,
            context_end,
        );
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
    #[ensures(self.is_cancelled_uninstrumented() || self.y_less_rafsi_unstressed(start, end, context_end) == Some(value))]
    pub(crate) fn record_y_less_rafsi_unstressed(
        &self,
        start: usize,
        end: usize,
        context_end: usize,
        value: bool,
    ) {
        let key = new!(StressQuery {
            nucleus_or_rafsi: RecognitionSpan::new(start, end),
            context_end: RecognitionPos(context_end),
        });
        self.record_memo(
            || super::count_recognition_work!(YLessRafsiUnstressed, Evaluate),
            &self.state.y_less_rafsi_unstressed,
            key,
            value,
            None,
            start,
            end,
            context_end,
        );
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
    #[ensures(self.is_cancelled_uninstrumented() || self.cvv_rafsi_unstressed(start, end, context_end) == Some(value))]
    pub(crate) fn record_cvv_rafsi_unstressed(
        &self,
        start: usize,
        end: usize,
        context_end: usize,
        value: bool,
    ) {
        let key = new!(StressQuery {
            nucleus_or_rafsi: RecognitionSpan::new(start, end),
            context_end: RecognitionPos(context_end),
        });
        self.record_memo(
            || super::count_recognition_work!(CvvRafsiUnstressed, Evaluate),
            &self.state.cvv_rafsi_unstressed,
            key,
            value,
            None,
            start,
            end,
            context_end,
        );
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
