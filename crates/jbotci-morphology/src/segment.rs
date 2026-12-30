use std::collections::HashSet;
use std::ops::Range;
use std::rc::Rc;

use bityzba::{data, invariant, new, requires};
use vec1::Vec1;

use crate::{
    LujvoParseExpectation, LujvoPart, MorphologyErrorDetail, MorphologyErrorDetailData,
    MorphologyErrorKind, MorphologyOptions, Phonemes, WordKind,
};

pub(crate) mod cmavo_tail;
mod heads;
mod lujvo_paths;
mod nucleus;
mod phonotactics;
pub mod rafsi;
mod rafsi_prefix;
mod recognition_cache;
mod recognition_eval;
#[cfg(test)]
pub(crate) mod recognition_payload;
mod recognition_ranges;
#[cfg(any(test, feature = "morphology_work_test_hook"))]
pub(crate) mod recognition_work;
pub(crate) mod reference_checks;
mod syllables;
mod word_continuations;
mod word_shape;

pub(crate) use nucleus::{
    ExplicitStress, ExplicitStressPrefixes, IndexedNuclei, NucleusIndex, NucleusLookahead,
};
pub use phonotactics::ConsonantPairClass;
pub(crate) use phonotactics::{
    consonant_pair_class, experimental_permissible_consonant_pair, initial_pair_chars,
    permissible_consonant_pair,
};
pub use recognition_cache::MorphologyRecognitionCache;
pub(crate) use recognition_cache::RecognitionPos;
#[cfg(any(test, feature = "morphology_work_test_hook"))]
pub use recognition_cache::with_recognition_cache_constructions;
use recognition_ranges::HyphenScan;
#[cfg(any(test, feature = "morphology_work_test_hook"))]
pub use recognition_work::{NameSearch, RecognitionWorkCount, with_recognition_work};

macro_rules! count_recognition_work {
    ($recognizer:ident, $operation:ident) => {
        $crate::segment::count_recognition_work!($recognizer, $operation, 1)
    };
    ($recognizer:ident, $operation:ident, $units:expr) => {{
        #[cfg(any(test, feature = "morphology_work_test_hook"))]
        $crate::segment::recognition_work::record(
            $crate::segment::recognition_work::RecognizerKind::$recognizer,
            $crate::segment::recognition_work::Operation::$operation,
            $units,
        );
    }};
}

pub(crate) use count_recognition_work;

#[requires(true)]
#[ensures(true)]
pub(crate) fn is_separator(value: char) -> bool {
    value.is_whitespace()
        || crate::is_period_character(value)
        || matches!(
            value,
            '?' | '!'
                | '('
                | ')'
                | '['
                | ']'
                | '{'
                | '}'
                | '<'
                | '>'
                | ';'
                | ':'
                | '-'
                | '"'
                | '\u{00ab}'
                | '\u{00bb}'
                | '\u{201c}'
                | '\u{201d}'
                | '\u{2018}'
                | '\u{27e8}'
                | '\u{27e9}'
                | '\u{2997}'
                | '\u{2998}'
                | '\u{2045}'
                | '\u{2046}'
                | '\u{2987}'
                | '\u{2988}'
                | '\u{27e6}'
                | '\u{27e7}'
                | '\u{2989}'
                | '\u{298a}'
                | '\u{27ea}'
                | '\u{27eb}'
        )
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn normalize_word_with_options(raw: &str, options: &MorphologyOptions) -> String {
    normalize_source_chars(raw.chars().enumerate(), options)
        .into_iter()
        .map(|value| value.value)
        .collect()
}

#[requires(true)]
#[ensures(ret.as_ref().is_some_and(|text| text.chars().all(is_valid_normalized_char)) || ret.is_none())]
pub(crate) fn normalize_word_checked_with_options(
    raw: &str,
    options: &MorphologyOptions,
) -> Option<String> {
    Some(
        normalize_source_chars_checked(raw.chars().enumerate(), options)
            .ok()?
            .into_iter()
            .map(|value| value.value)
            .collect(),
    )
}

/// One step of a lookup transcription, in the converter's own classes.
///
/// `Letter` is a Lojban letter that the converter reads, with its stress and
/// glide marks (`á`, `ĭ`), or a comma. `WordBreak` is a separator that
/// breaks a word, with each period spelled `.`. `Unread` is a character that
/// the converter cannot read, as the user typed it. The lookup key takes the
/// class of each character from this step, so the converter is the only
/// authority on what a letter is.
#[invariant(::Letter(value) => is_valid_normalized_char(*value))]
#[invariant(::WordBreak(value) => is_separator(*value))]
#[invariant(::Unread(value) => !is_separator(*value))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LookupStep {
    Letter(char),
    WordBreak(char),
    Unread(char),
}

/// Transcribe one literal run of a lookup with the converter of the parser.
///
/// The run is one text, so a pair such as a base letter and its combining
/// mark, or a shorthand mark and its payload, converts as one unit. A stress
/// mark gives no step. The walk is `walk_converter_units` with separators, as
/// the parser uses it, with the default options, because the index key and
/// the query key must agree.
#[requires(true)]
#[ensures(true)]
pub fn transcribe_lookup_run(run: &str, mut on_step: impl FnMut(LookupStep)) {
    transcribe_lookup_run_cancellable(
        run,
        &jbotci_interrupt::CancellationToken::never(),
        &mut on_step,
    )
    .expect("a never-cancelled token never interrupts lookup transcription");
}

/// Cooperatively cancellable form of [`transcribe_lookup_run`], polling
/// `cancellation` every [`jbotci_interrupt::WorkCounter::CHUNK`] units across
/// canonical decomposition, mark ordering, composition, and converter walking.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
pub fn transcribe_lookup_run_cancellable(
    run: &str,
    cancellation: &jbotci_interrupt::CancellationToken,
    mut on_step: impl FnMut(LookupStep),
) -> Result<(), jbotci_interrupt::Interrupted> {
    thread_local! {
        // A key is made for every completion label, so the default options,
        // which build a compiled dialect, are made once for each thread. They
        // outlive every request on this thread and take no request input, so
        // they are built outside every request account (#1335).
        static LOOKUP_OPTIONS: MorphologyOptions =
            jbotci_process_table::build_outside_request(MorphologyOptions::default);
    }
    LOOKUP_OPTIONS.with(|options| {
        transcribe_lookup_run_with_cancellable(run, options, cancellation, &mut on_step)
    })
}

#[cfg(test)]
thread_local! {
    static LOOKUP_CONVERTER_UNITS_CONSUMED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
    static LOOKUP_MARK_SORTS_STARTED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
    static LOOKUP_MARK_SORT_CHUNKS: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
    static LOOKUP_MARK_SORTS_FINISHED: std::cell::Cell<usize> =
        const { std::cell::Cell::new(0) };
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_lookup_converter_unit_consumed() {
    LOOKUP_CONVERTER_UNITS_CONSUMED.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(LOOKUP_CONVERTER_UNITS_CONSUMED.with(std::cell::Cell::get) == 0)]
fn take_lookup_converter_units_consumed() -> usize {
    LOOKUP_CONVERTER_UNITS_CONSUMED.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_lookup_mark_sort_started() {
    LOOKUP_MARK_SORTS_STARTED.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(LOOKUP_MARK_SORTS_STARTED.with(std::cell::Cell::get) == 0)]
fn take_lookup_mark_sorts_started() -> usize {
    LOOKUP_MARK_SORTS_STARTED.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_lookup_mark_sort_chunk() {
    LOOKUP_MARK_SORT_CHUNKS.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(LOOKUP_MARK_SORT_CHUNKS.with(std::cell::Cell::get) == 0)]
fn take_lookup_mark_sort_chunks() -> usize {
    LOOKUP_MARK_SORT_CHUNKS.with(|count| count.replace(0))
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn record_lookup_mark_sort_finished() {
    LOOKUP_MARK_SORTS_FINISHED.with(|count| count.set(count.get().saturating_add(1)));
}

#[cfg(test)]
#[requires(true)]
#[ensures(LOOKUP_MARK_SORTS_FINISHED.with(std::cell::Cell::get) == 0)]
fn take_lookup_mark_sorts_finished() -> usize {
    LOOKUP_MARK_SORTS_FINISHED.with(|count| count.replace(0))
}

/// The work of lookup transcription in one test run, counted where it
/// happens.
#[cfg(any(test, feature = "morphology_work_test_hook"))]
#[invariant(true)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub struct LookupConverterWork {
    /// The transcribed runs.
    pub runs: usize,
    /// The source scalars that the converter read.
    pub scalars: usize,
    /// The letters that the walk emitted.
    pub letters: usize,
    /// The word breaks that the walk emitted.
    pub word_breaks: usize,
    /// The characters that the walk could not read.
    pub unread: usize,
}

#[cfg(any(test, feature = "morphology_work_test_hook"))]
thread_local! {
    static LOOKUP_CONVERTER_WORK: std::cell::Cell<Option<LookupConverterWork>> =
        const { std::cell::Cell::new(None) };
}

/// Run `run` and count the work of its lookup transcriptions. Outside such a
/// run nothing is counted.
#[cfg(any(test, feature = "morphology_work_test_hook"))]
#[requires(LOOKUP_CONVERTER_WORK.get().is_none(), "lookup converter work runs do not nest")]
#[ensures(LOOKUP_CONVERTER_WORK.get().is_none())]
pub fn with_lookup_converter_work<R>(run: impl FnOnce() -> R) -> (R, LookupConverterWork) {
    LOOKUP_CONVERTER_WORK.set(Some(LookupConverterWork::default()));
    let result = run();
    let work = LOOKUP_CONVERTER_WORK
        .take()
        .expect("the run keeps its lookup converter work counter");
    (result, work)
}

#[cfg(any(test, feature = "morphology_work_test_hook"))]
#[requires(true)]
#[ensures(true)]
fn record_lookup_converter_work(update: impl FnOnce(&mut LookupConverterWork)) {
    if let Some(mut work) = LOOKUP_CONVERTER_WORK.get() {
        update(&mut work);
        LOOKUP_CONVERTER_WORK.set(Some(work));
    }
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
fn transcribe_lookup_run_with_cancellable(
    run: &str,
    options: &MorphologyOptions,
    cancellation: &jbotci_interrupt::CancellationToken,
    on_step: &mut impl FnMut(LookupStep),
) -> Result<(), jbotci_interrupt::Interrupted> {
    let mut work = jbotci_interrupt::WorkCounter::new();
    #[cfg(any(test, feature = "morphology_work_test_hook"))]
    record_lookup_converter_work(|work| work.runs += 1);
    let chars = run.chars().enumerate();
    // The count is taken as the converter pulls each scalar.
    #[cfg(any(test, feature = "morphology_work_test_hook"))]
    let chars = chars.inspect(|_| record_lookup_converter_work(|work| work.scalars += 1));
    let units = canonical_converter_units_cancellable(chars, options, cancellation, &mut work)?;
    walk_converter_units::<jbotci_interrupt::Interrupted>(
        &units,
        options,
        true,
        |_unit| {
            #[cfg(test)]
            record_lookup_converter_unit_consumed();
            work.poll(1, cancellation).map(|_| ())
        },
        |step| {
            match step.into_data() {
                data!(ConverterStep::Letter { value, .. }) => {
                    #[cfg(any(test, feature = "morphology_work_test_hook"))]
                    record_lookup_converter_work(|work| work.letters += 1);
                    on_step(new!(LookupStep::Letter(value)));
                }
                data!(ConverterStep::Stress { .. }) => {}
                data!(ConverterStep::Separator { value }) => {
                    #[cfg(any(test, feature = "morphology_work_test_hook"))]
                    record_lookup_converter_work(|work| work.word_breaks += 1);
                    on_step(new!(LookupStep::WordBreak(
                        if crate::is_period_character(value) {
                            '.'
                        } else {
                            value
                        }
                    )));
                }
                data!(ConverterStep::Unread { value, .. }) => {
                    #[cfg(any(test, feature = "morphology_work_test_hook"))]
                    record_lookup_converter_work(|work| work.unread += 1);
                    on_step(new!(LookupStep::Unread(value)));
                }
            }
            Ok(())
        },
    )
}

/// One converter input character and the source characters it covers.
///
/// `source_value` is the character the user wrote at `start`. A diagnostic
/// names it, so a rejected `â` is named as `â` and not as its combining mark.
#[invariant(*start < *end, "a unit covers at least one source character")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ConverterUnit {
    start: usize,
    end: usize,
    value: char,
    source_value: char,
}

/// The converter input for source characters, the same for every canonically
/// equivalent spelling.
///
/// Three steps, as in Unicode canonical normalization:
///
/// 1. Each typed letter or combining mark is split into its canonical
///    decomposition. Every other typed character stays as typed, so a word
///    break or a punctuation mark is decided from what the user wrote, and a
///    decomposition never creates one. U+037E stays U+037E and does not
///    become `;`. A decomposition is used only when all its parts are letters
///    or marks.
/// 2. Each run of combining marks is put in canonical order, a stable sort
///    by canonical combining class. `и` + U+0327 + U+0306 and `и` + U+0306 +
///    U+0327 become the same characters.
/// 3. Canonical composition joins a base with a mark that is not blocked,
///    but only when the composition is a letter that the converter reads,
///    such as `й`, `ĭ` or `á`. Otherwise the mark stays apart: a stress mark
///    marks the letter before it, and any other mark is a character that the
///    converter cannot read.
///
/// So canonically equivalent input gives the same units, apart from their
/// source positions. Each unit keeps the source range of its parts and the
/// character the user typed, for errors and spans.
#[requires(true)]
#[ensures(true)]
#[bityzba::expensive_ensures(ret.iter().all(|unit| !is_separator(unit.value) || unit.value == unit.source_value), "a decomposition never creates a separator")]
pub(crate) fn canonical_converter_units(
    chars: impl IntoIterator<Item = (usize, char)>,
    options: &MorphologyOptions,
) -> Vec<ConverterUnit> {
    let mut work = jbotci_interrupt::WorkCounter::new();
    canonical_converter_units_cancellable(
        chars,
        options,
        &jbotci_interrupt::CancellationToken::never(),
        &mut work,
    )
    .expect("a never-cancelled token never interrupts converter unit normalization")
}

#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
#[bityzba::expensive_ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|units| units.iter().all(|unit| !is_separator(unit.value) || unit.value == unit.source_value)), "a decomposition never creates a separator")]
fn canonical_converter_units_cancellable(
    chars: impl IntoIterator<Item = (usize, char)>,
    options: &MorphologyOptions,
    cancellation: &jbotci_interrupt::CancellationToken,
    work: &mut jbotci_interrupt::WorkCounter,
) -> Result<Vec<ConverterUnit>, jbotci_interrupt::Interrupted> {
    use jbotci_interrupt::WorkCounter;
    use unicode_normalization::char::{
        canonical_combining_class, compose, decompose_canonical, is_combining_mark,
    };
    let is_letter_or_mark = |value: char| value.is_alphabetic() || is_combining_mark(value);
    let mut pieces = Vec::new();
    let mut parts = Vec::new();
    for (index, source_value) in chars {
        parts.clear();
        decompose_canonical(source_value, |value| parts.push(value));
        let _ = work.poll(parts.len().max(1), cancellation)?;
        let decompose =
            is_letter_or_mark(source_value) && parts.iter().all(|part| is_letter_or_mark(*part));
        if decompose {
            pieces.extend(parts.iter().map(|value| {
                new!(ConverterUnit {
                    start: index,
                    end: index + 1,
                    value: *value,
                    source_value,
                })
            }));
        } else {
            pieces.push(new!(ConverterUnit {
                start: index,
                end: index + 1,
                value: source_value,
                source_value,
            }));
        }
    }
    let mut run_start = 0;
    while run_start < pieces.len() {
        let _ = work.poll(1, cancellation)?;
        if canonical_combining_class(pieces[run_start].value) == 0 {
            run_start += 1;
            continue;
        }
        let mut run_end = run_start + 1;
        while run_end < pieces.len() {
            let _ = work.poll(1, cancellation)?;
            if canonical_combining_class(pieces[run_end].value) == 0 {
                break;
            }
            run_end += 1;
        }
        sort_combining_mark_run_cancellable(&mut pieces[run_start..run_end], work, cancellation)?;
        run_start = run_end;
    }
    let mut units = Vec::with_capacity(pieces.len().min(WorkCounter::CHUNK));
    let mut kept = Vec::new();
    let mut cursor = 0;
    while cursor < pieces.len() {
        let _ = work.poll(1, cancellation)?;
        let mut base = pieces[cursor];
        cursor += 1;
        if canonical_combining_class(base.value) != 0 {
            units.push(base);
            continue;
        }
        kept.clear();
        let mut last_kept_class = 0;
        while cursor < pieces.len() && canonical_combining_class(pieces[cursor].value) != 0 {
            let _ = work.poll(1, cancellation)?;
            let mark = pieces[cursor];
            cursor += 1;
            let class = canonical_combining_class(mark.value);
            let blocked = !kept.is_empty() && last_kept_class >= class;
            if !blocked
                && let Some(composed) = compose(base.value, mark.value)
                && converter_reads(composed, options)
            {
                base = new!(ConverterUnit {
                    start: base.start.min(mark.start),
                    end: base.end.max(mark.end),
                    value: composed,
                    source_value: if base.start == mark.start {
                        base.source_value
                    } else {
                        composed
                    },
                });
            } else {
                kept.push(mark);
                last_kept_class = class;
            }
        }
        units.push(base);
        for chunk in kept.chunks(WorkCounter::CHUNK) {
            let _ = work.poll(chunk.len(), cancellation)?;
            units.extend_from_slice(chunk);
        }
    }
    Ok(units)
}

/// Stable linear counting sort by Unicode canonical combining class (`u8`)
/// that polls `cancellation` across counting, buffer setup, scatter, and
/// copy-back.
#[requires(true)]
#[ensures(ret.is_ok() || cancellation.is_cancelled_uninstrumented())]
#[bityzba::expensive_ensures(
    ret.is_err()
        || run.windows(2).all(|pair| {
            unicode_normalization::char::canonical_combining_class(pair[0].value)
                <= unicode_normalization::char::canonical_combining_class(pair[1].value)
        })
)]
fn sort_combining_mark_run_cancellable(
    run: &mut [ConverterUnit],
    work: &mut jbotci_interrupt::WorkCounter,
    cancellation: &jbotci_interrupt::CancellationToken,
) -> Result<(), jbotci_interrupt::Interrupted> {
    use jbotci_interrupt::WorkCounter;
    use unicode_normalization::char::canonical_combining_class;
    if run.len() <= 1 {
        return Ok(());
    }
    let _stage = jbotci_interrupt::enter_stage(jbotci_interrupt::CancellationStage::new(
        "morphology.lookup-mark-sort",
    ));
    #[cfg(test)]
    record_lookup_mark_sort_started();
    if run.len() == 2 {
        if work.poll(2, cancellation)? {
            #[cfg(test)]
            record_lookup_mark_sort_chunk();
        }
        if canonical_combining_class(run[0].value) > canonical_combining_class(run[1].value) {
            run.swap(0, 1);
        }
        #[cfg(test)]
        record_lookup_mark_sort_finished();
        return Ok(());
    }
    let mut counts = [0usize; 256];
    for piece in run.iter() {
        if work.poll(1, cancellation)? {
            #[cfg(test)]
            record_lookup_mark_sort_chunk();
        }
        counts[usize::from(canonical_combining_class(piece.value))] += 1;
    }
    if work.poll(256, cancellation)? {
        #[cfg(test)]
        record_lookup_mark_sort_chunk();
    }
    let mut offsets = [0usize; 256];
    let mut total = 0usize;
    for class in 0..256 {
        offsets[class] = total;
        total += counts[class];
    }
    let placeholder = run[0];
    let mut sorted = Vec::with_capacity(run.len().min(WorkCounter::CHUNK));
    for chunk_start in (0..run.len()).step_by(WorkCounter::CHUNK) {
        let chunk_len = (run.len() - chunk_start).min(WorkCounter::CHUNK);
        if work.poll(chunk_len, cancellation)? {
            #[cfg(test)]
            record_lookup_mark_sort_chunk();
        }
        sorted.extend(std::iter::repeat_n(placeholder, chunk_len));
    }
    for &piece in run.iter() {
        if work.poll(1, cancellation)? {
            #[cfg(test)]
            record_lookup_mark_sort_chunk();
        }
        let class = usize::from(canonical_combining_class(piece.value));
        sorted[offsets[class]] = piece;
        offsets[class] += 1;
    }
    for (dst, src) in run
        .chunks_mut(WorkCounter::CHUNK)
        .zip(sorted.chunks(WorkCounter::CHUNK))
    {
        if work.poll(dst.len(), cancellation)? {
            #[cfg(test)]
            record_lookup_mark_sort_chunk();
        }
        dst.copy_from_slice(src);
    }
    #[cfg(test)]
    record_lookup_mark_sort_finished();
    Ok(())
}

/// The combining mark that changes the unit before it: the breve marks a
/// glide on the Latin or Cyrillic vowel before it, so `и` + U+0306 is the
/// glide `й`, not a vowel with an implicit apostrophe.
pub const GLIDE_PARTNER_MARK: char = '\u{0306}';

/// Whether `value` waits for the unit after it: the Zbalermorna shorthand
/// mark U+ED8B takes the vowel after it as its payload.
#[requires(true)]
#[ensures(ret == (value == '\u{ed8b}'))]
pub fn awaits_next_unit(value: char) -> bool {
    is_zbalermorna_attitudinal_shorthand(value)
}

/// True when `value` can take part in a word under the active scripts.
///
/// A character counts by itself when the converter reads it, after its
/// canonical decomposition, as in a word (`ś` is `s` and a stress mark). Two
/// characters count only with a partner: the combining breve U+0306 marks a
/// glide on the Latin or Cyrillic vowel before it, and the Zbalermorna
/// shorthand mark U+ED8B takes the vowel after it.
#[requires(true)]
#[ensures(true)]
pub(crate) fn converter_can_spell_with(value: char, options: &MorphologyOptions) -> bool {
    let mut encoded = [0_u8; 4];
    normalize_word_checked_with_options(value.encode_utf8(&mut encoded), options).is_some()
        || (value == GLIDE_PARTNER_MARK && (options.accept_latin || options.accept_cyrillic))
        || (options.accept_zbalermorna && awaits_next_unit(value))
}

/// True when the converter reads `value` as a letter.
#[requires(true)]
#[ensures(true)]
fn converter_reads(value: char, options: &MorphologyOptions) -> bool {
    matches!(
        normalize_char_event(value, options).map(|event| event.into_data()),
        Some(data!(NormalizedCharEvent::Emit { .. }) | data!(NormalizedCharEvent::EmitText { .. }))
    )
}

/// One step of the shared converter walk.
#[invariant(
    ::Letter { source_start, source_end, source_value, value, ends_unit } =>
        source_start <= source_end
        && is_valid_normalized_char(*value)
        && (*ends_unit -> source_start < source_end)
        && (source_start < source_end || (*value == '\'' && *source_value == '\'')),
    "only an inserted apostrophe has no written text"
)]
#[invariant(::Stress { source_end, .. } => *source_end > 0, "a stress mark ends after its own source character")]
#[invariant(::Separator { value } => is_separator(*value))]
#[invariant(::Unread { .. } => true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ConverterStep {
    /// A Lojban letter for `source_start..source_end`. An implicit apostrophe
    /// has an empty range.
    ///
    /// One converter unit, or one Zbalermorna shorthand and its payload, is
    /// atomic: no word can end inside it. Its letters come in a row, and
    /// `ends_unit` is true on the last one only. Every letter of the unit
    /// with a nonempty range ends where the unit ends.
    Letter {
        source_start: usize,
        source_end: usize,
        source_value: char,
        value: char,
        ends_unit: bool,
    },
    /// A stress mark that ends at `source_end`. `vowel` is true when the mark
    /// stresses the last vowel rather than the last letter. The mark is part
    /// of its word, so the word's source range covers it.
    Stress { vowel: bool, source_end: usize },
    /// A separator, when the walk passes separators through.
    Separator { value: char },
    /// A character that the converter cannot read, as the user wrote it.
    Unread { index: usize, value: char },
}

/// The one converter walk for the parser and for lookup keys.
///
/// A full Cyrillic vowel sets the implicit-apostrophe state. If the state is
/// already set, the walk inserts an apostrophe before the vowel. Commas,
/// ignored marks, and stress marks leave the state unchanged. Separators,
/// unread characters, explicit apostrophes, glides, consonants, digits, and
/// letters from other scripts clear it.
///
/// The Zbalermorna shorthand takes the next unit as its payload. With
/// `pass_separators`, a separator is a step of its own. `on_step` can stop the
/// walk with an error.
#[requires(true)]
#[ensures(true)]
pub(crate) fn walk_converter_units<E>(
    units: &[ConverterUnit],
    options: &MorphologyOptions,
    pass_separators: bool,
    mut on_unit: impl FnMut(ConverterUnit) -> Result<(), E>,
    mut on_step: impl FnMut(ConverterStep) -> Result<(), E>,
) -> Result<(), E> {
    let mut previous_implicit_apostrophe_vowel = false;
    let letter = |start: usize,
                  end: usize,
                  source_value: char,
                  value: char,
                  ends_unit: bool,
                  implicit_apostrophe_vowel: bool,
                  previous: &mut bool,
                  on_step: &mut dyn FnMut(ConverterStep) -> Result<(), E>|
     -> Result<(), E> {
        if *previous && implicit_apostrophe_vowel {
            // The implicit apostrophe belongs to the vowel's unit, so it never
            // ends a unit.
            on_step(new!(ConverterStep::Letter {
                source_start: start,
                source_end: start,
                source_value: '\'',
                value: '\'',
                ends_unit: false,
            }))?;
        }
        on_step(new!(ConverterStep::Letter {
            source_start: start,
            source_end: end,
            source_value: source_value,
            value: value,
            ends_unit: ends_unit,
        }))?;
        // A comma marks a syllable boundary and leaves vowel adjacency intact.
        if value != ',' {
            *previous = implicit_apostrophe_vowel;
        }
        Ok(())
    };
    let mut cursor = 0;
    while cursor < units.len() {
        let unit = units[cursor];
        on_unit(unit)?;
        if pass_separators && is_separator(unit.value) {
            on_step(new!(ConverterStep::Separator { value: unit.value }))?;
            previous_implicit_apostrophe_vowel = false;
            cursor += 1;
            continue;
        }
        if options.accept_zbalermorna && is_zbalermorna_attitudinal_shorthand(unit.value) {
            if let Some(payload_unit) = units.get(cursor + 1).copied()
                && let Some(payload) = normalize_zbalermorna_shorthand_payload(payload_unit.value)
            {
                on_unit(payload_unit)?;
                // The shorthand and its payload are one atomic unit with one
                // source range, and the apostrophe is its last letter.
                for value in payload.chars() {
                    letter(
                        unit.start,
                        payload_unit.end,
                        payload_unit.source_value,
                        value,
                        false,
                        false,
                        &mut previous_implicit_apostrophe_vowel,
                        &mut on_step,
                    )?;
                }
                letter(
                    unit.start,
                    payload_unit.end,
                    unit.source_value,
                    '\'',
                    true,
                    false,
                    &mut previous_implicit_apostrophe_vowel,
                    &mut on_step,
                )?;
                cursor += 2;
                continue;
            }
            on_step(new!(ConverterStep::Unread {
                index: unit.start,
                value: unit.source_value,
            }))?;
            previous_implicit_apostrophe_vowel = false;
            cursor += 1;
            continue;
        }
        match normalize_char_event(unit.value, options).map(|event| event.into_data()) {
            Some(
                data!(NormalizedCharEvent::Emit {
                    value,
                    implicit_apostrophe_vowel,
                }),
            ) => letter(
                unit.start,
                unit.end,
                unit.source_value,
                value,
                true,
                implicit_apostrophe_vowel,
                &mut previous_implicit_apostrophe_vowel,
                &mut on_step,
            )?,
            Some(data!(NormalizedCharEvent::EmitText { text })) => {
                // A Zbalermorna diphthong glyph is one unit of two letters.
                let mut values = text.chars().peekable();
                while let Some(value) = values.next() {
                    letter(
                        unit.start,
                        unit.end,
                        unit.source_value,
                        value,
                        values.peek().is_none(),
                        false,
                        &mut previous_implicit_apostrophe_vowel,
                        &mut on_step,
                    )?;
                }
            }
            Some(data!(NormalizedCharEvent::StressPrevious)) => {
                on_step(new!(ConverterStep::Stress {
                    vowel: false,
                    source_end: unit.end,
                }))?;
            }
            Some(data!(NormalizedCharEvent::StressPreviousVowel)) => {
                on_step(new!(ConverterStep::Stress {
                    vowel: true,
                    source_end: unit.end,
                }))?;
            }
            Some(data!(NormalizedCharEvent::Ignore)) => {}
            None => {
                on_step(new!(ConverterStep::Unread {
                    index: unit.start,
                    value: unit.source_value,
                }))?;
                previous_implicit_apostrophe_vowel = false;
            }
        }
        cursor += 1;
    }
    Ok(())
}

/// One normalized letter and its source range.
///
/// `ends_unit` marks the last letter of an atomic converter unit (see
/// [`ConverterStep::Letter`]). A word can end only after such a letter.
#[invariant(self.source_start <= self.source_end)]
#[invariant(is_valid_normalized_char(self.value))]
#[invariant(self.source_start < self.source_end || (self.value == '\'' && self.source_value == '\''), "only an inserted apostrophe has no written text")]
#[invariant(self.ends_unit -> self.source_start < self.source_end, "a unit ends after a source character")]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NormalizedSourceChar {
    pub source_start: usize,
    pub source_end: usize,
    pub source_value: char,
    pub value: char,
    pub ends_unit: bool,
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct NormalizationError {
    pub source_index: usize,
    pub source_value: char,
}

#[invariant(source.is_ok() || *kind == MorphologyErrorKind::InvalidApostrophe, "only an inserted apostrophe has no written text")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct MorphologyViolation {
    pub kind: MorphologyErrorKind,
    pub source: Result<SourceRange, SourceInsertion>,
}

/// The source boundary of a normalized character with no written text.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceInsertion {
    pub position: usize,
}

#[invariant(self.start < self.end, "source ranges must cover a non-empty span")]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct SourceRange {
    pub start: usize,
    pub end: usize,
}

impl SourceRange {
    #[requires(start < end)]
    #[ensures(ret.start == start)]
    #[ensures(ret.end == end)]
    fn new(start: usize, end: usize) -> Self {
        new!(SourceRange {
            start: start,
            end: end,
        })
    }
}

#[requires(true)]
#[ensures(ret.iter().all(|item| is_valid_normalized_char(item.value)))]
pub(crate) fn normalize_source_chars(
    chars: impl IntoIterator<Item = (usize, char)>,
    options: &MorphologyOptions,
) -> Vec<NormalizedSourceChar> {
    normalize_source_chars_with_mode(chars, options, false)
        .expect("unchecked normalization skips unnormalizable source characters")
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|chars| chars.iter().all(|item| is_valid_normalized_char(item.value))) || ret.is_err())]
pub(crate) fn normalize_source_chars_checked(
    chars: impl IntoIterator<Item = (usize, char)>,
    options: &MorphologyOptions,
) -> Result<Vec<NormalizedSourceChar>, NormalizationError> {
    normalize_source_chars_with_mode(chars, options, true)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|chars| chars.iter().all(|item| is_valid_normalized_char(item.value))) || ret.is_err())]
#[ensures(ret.as_ref().is_err() || ret.as_ref().is_ok_and(|chars| chars.last().is_none_or(|last| last.ends_unit)), "the last letter ends a unit")]
#[bityzba::expensive_ensures(
    ret.as_ref().is_err() || ret.as_ref().is_ok_and(|chars| chars.windows(2).all(|pair| {
        pair[0].ends_unit
            || pair[0].source_start == pair[0].source_end
            || pair[0].source_end == pair[1].source_end
    })),
    "every letter of a unit with a nonempty range ends where the unit ends"
)]
fn normalize_source_chars_with_mode(
    chars: impl IntoIterator<Item = (usize, char)>,
    options: &MorphologyOptions,
    checked: bool,
) -> Result<Vec<NormalizedSourceChar>, NormalizationError> {
    let units = canonical_converter_units(chars, options);
    let mut normalized = Vec::new();
    walk_converter_units(
        &units,
        options,
        false,
        |_| Ok(()),
        |step| {
            match step.into_data() {
                data!(ConverterStep::Letter {
                    source_start,
                    source_end,
                    source_value,
                    value,
                    ends_unit,
                }) => normalized.push(new!(NormalizedSourceChar {
                    source_start: source_start,
                    source_end: source_end,
                    source_value: source_value,
                    value: value,
                    ends_unit: ends_unit,
                })),
                data!(ConverterStep::Stress {
                    vowel,
                    source_end,
                    ..
                }) => {
                    if vowel {
                        stress_last_normalized_vowel_char(&mut normalized);
                    } else {
                        stress_last_normalized_char(&mut normalized);
                    }
                    // A postfix stress mark belongs to its word: the last unit's
                    // range covers it, so the word ends after the mark, in every
                    // canonically equivalent spelling.
                    extend_last_normalized_unit_end(&mut normalized, source_end);
                }
                data!(ConverterStep::Separator { .. }) => {}
                data!(ConverterStep::Unread { index, value }) => {
                    if checked {
                        return Err(NormalizationError {
                            source_index: index,
                            source_value: value,
                        });
                    }
                }
            }
            Ok(())
        },
    )?;
    Ok(normalized)
}

#[invariant(::Phonotactic(_) => true)]
#[invariant(::Lujvo(_) => true)]
#[invariant(::FuhivlaContainsY => true)]
#[invariant(::Unrecognized => true)]
pub(crate) enum WordDiagnosis {
    Phonotactic(MorphologyViolation),
    Lujvo(MorphologyErrorDetail),
    FuhivlaContainsY,
    Unrecognized,
}

/// A bounded view of the spelling owned by an uncancelled recognition cache.
#[invariant(span.start <= span.end && span.end <= cache.char_count())]
pub(crate) struct RecognitionSpelling {
    cache: MorphologyRecognitionCache,
    span: Range<usize>,
}

impl RecognitionSpelling {
    #[requires(true)]
    #[ensures(ret.span.start == 0)]
    pub(crate) fn fresh(normalized: &[NormalizedSourceChar]) -> Self {
        count_recognition_work!(SourceCandidate, Read, normalized.len() as u64);
        let letters = normalized
            .iter()
            .map(|source| source.value)
            .filter(|&value| value != ',')
            .collect::<Vec<_>>();
        Self::whole(MorphologyRecognitionCache::new(&letters))
    }

    #[requires(true)]
    #[ensures(ret.span.start == 0)]
    fn whole(cache: MorphologyRecognitionCache) -> Self {
        new!(RecognitionSpelling {
            span: 0..cache.char_count(),
            cache
        })
    }

    /// Restarting the converter at the word can change its spelling. Reuse
    /// the region only when it produced the same letters for these boundaries.
    #[requires(span.start <= span.end && span.end <= cache.char_count())]
    #[ensures(true)]
    pub(crate) fn matching(
        cache: &MorphologyRecognitionCache,
        span: Range<usize>,
        normalized: &[NormalizedSourceChar],
    ) -> Option<Self> {
        let letters = normalized.iter().filter_map(|source| {
            count_recognition_work!(SourceCandidate, Read);
            (source.value != ',').then_some(source.value)
        });
        cache.chars()[span.clone()]
            .iter()
            .copied()
            .eq(letters)
            .then(|| {
                new!(RecognitionSpelling {
                    cache: cache.for_emission(),
                    span
                })
            })
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn diagnose_word(
    normalized: &[NormalizedSourceChar],
    marks: &[Breve],
    spelling: impl FnOnce() -> RecognitionSpelling,
) -> WordDiagnosis {
    let prepared = std::cell::OnceCell::new();
    let mut spelling = Some(spelling);
    let mut owner =
        || prepared.get_or_init(|| spelling.take().expect("initialize the spelling once")());
    if let Some(violation) = first_morphology_violation(normalized, marks, || {
        let spelling = owner();
        slinkuhi_slice_with_cache(spelling.span.start, spelling.span.end, &spelling.cache)
    }) {
        return WordDiagnosis::Phonotactic(violation);
    }
    let spelling = owner();
    if let Some(detail) = invalid_lujvo_error_detail(spelling) {
        return WordDiagnosis::Lujvo(detail);
    }
    if fuhivla_shape_slice_rejected_by_y_with_cache(
        spelling.span.start,
        spelling.span.end,
        &spelling.cache,
    ) {
        return WordDiagnosis::FuhivlaContainsY;
    }
    WordDiagnosis::Unrecognized
}

#[requires(true)]
#[ensures(ret.as_ref().and_then(|violation| violation.source.as_ref().ok())
    .is_none_or(|range| range.start < range.end))]
#[bityzba::expensive_ensures(ret.as_ref().and_then(|violation| violation.source.as_ref().err())
    .is_none_or(|insertion| chars.iter().any(|value| {
        value.source_start == insertion.position && value.source_end == insertion.position
    })))]
fn first_morphology_violation(
    chars: &[NormalizedSourceChar],
    marks: &[Breve],
    is_slinkuhi: impl FnOnce() -> bool,
) -> Option<MorphologyViolation> {
    let values = normalized_values(chars);
    let index = NucleusIndex::new(&values);
    let nuclei = index.read();
    let range = invalid_apostrophe_range(nuclei)
        .map(|range| (MorphologyErrorKind::InvalidApostrophe, range))
        .or_else(|| {
            digit_apostrophe_range(&values)
                .map(|range| (MorphologyErrorKind::DigitApostrophe, range))
        })
        .or_else(|| {
            digit_followed_by_nucleus_range(nuclei)
                .map(|range| (MorphologyErrorKind::DigitVowel, range))
        })
        .or_else(|| {
            marks
                .iter()
                .find(|m| m.failed())
                .map(|m| m.position..m.position + 1)
                .map(|range| (MorphologyErrorKind::BreveNotGlide, range))
        })
        .or_else(|| {
            geminated_consonant_range(&values)
                .map(|range| (MorphologyErrorKind::GeminatedConsonant, range))
        })
        .or_else(|| y_hiatus_range(nuclei).map(|range| (MorphologyErrorKind::YHiatus, range)))
        .or_else(|| {
            vowel_hiatus_range(nuclei).map(|range| (MorphologyErrorKind::VowelHiatus, range))
        })
        .or_else(|| {
            voicing_mismatch_range(&values)
                .map(|range| (MorphologyErrorKind::VoicingMismatch, range))
        })
        .or_else(|| {
            forbidden_consonant_triple_range(&values)
                .map(|range| (MorphologyErrorKind::ForbiddenConsonantTriple, range))
        })
        .or_else(|| {
            forbidden_consonant_pair_range(&values)
                .map(|range| (MorphologyErrorKind::ForbiddenConsonantPair, range))
        })
        .or_else(|| is_slinkuhi().then_some((MorphologyErrorKind::Slinkuhi, 0..values.len())));
    range.map(|(kind, range)| {
        new!(MorphologyViolation {
            kind: kind,
            source: source_range_from_normalized_range(chars, range),
        })
    })
}

/// Only marked letters need extra storage. Keep the converter record even
/// when the reader uses a plain vowel in its place.
#[invariant(matches!(source.value, 'ĭ' | 'ŭ') && source.source_start < source.source_end)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Breve {
    pub position: usize,
    pub source: NormalizedSourceChar,
    pub glide: bool,
}

impl Breve {
    #[requires(true)]
    #[ensures(ret == (!self.glide && !is_latin_breve_source(self.source.source_value)))]
    pub(crate) fn failed(&self) -> bool {
        !self.glide && !is_latin_breve_source(self.source.source_value)
    }

    #[requires(true)]
    #[ensures(ret == self.source.value || (is_latin_breve_source(self.source.source_value) && !self.glide && ret == normalize_vowel(self.source.value)))]
    pub(crate) fn effective(&self) -> char {
        if self.glide || self.failed() {
            self.source.value
        } else {
            normalize_vowel(self.source.value)
        }
    }
}

/// A suffix can reuse the decisions of the run when it keeps the same
/// neighbors. A shorter word can end inside a vowel sequence.
#[requires(shared.is_none_or(|(_,offset)| offset <= usize::MAX - chars.len()))]
#[bityzba::expensive_requires(shared.is_none_or(|(prior,offset)| {
    let first=prior.partition_point(|mark|mark.position<offset);
    prior[first..].iter().take_while(|mark|mark.position<offset+chars.len())
        .map(|mark|(mark.position-offset,mark.source.value,mark.source.source_value))
        .eq(chars.iter().enumerate().filter(|(_,c)|matches!(c.value,'ĭ'|'ŭ')).map(|(i,c)|(i,c.value,c.source_value)))
}))]
#[ensures(ret.len() <= chars.len())]
#[bityzba::expensive_ensures({
    let values = normalized_values(chars);
    let index = NucleusIndex::new(&values);
    ret.iter().all(|mark| mark.position < chars.len()
        && chars[mark.position].value == mark.effective()
        && mark.glide == index.read().semivowel(mark.position).is_some())
})]
pub(crate) fn read_breves(
    chars: &mut [NormalizedSourceChar],
    shared: Option<(&[Breve], usize)>,
) -> Vec<Breve> {
    let mut marks = Vec::new();
    if let Some((prior, offset)) = shared {
        let first = prior.partition_point(|m| m.position < offset);
        for mark in prior[first..]
            .iter()
            .take_while(|m| m.position < offset + chars.len())
        {
            let position = mark.position - offset;
            marks.push(new!(Breve {
                position,
                source: chars[position].clone(),
                glide: mark.glide
            }));
        }
    } else {
        let Some(first) = chars.iter().position(|c| matches!(c.value, 'ĭ' | 'ŭ')) else {
            return marks;
        };
        let values = normalized_values(chars);
        let index = NucleusIndex::new(&values);
        for (position, letter) in chars.iter().enumerate().skip(first) {
            if !matches!(letter.value, 'ĭ' | 'ŭ') {
                continue;
            }
            let glide = index.read().semivowel(position).is_some();
            let mark = new!(Breve {
                position,
                source: letter.clone(),
                glide
            });
            marks.push(mark);
        }
    }
    for mark in &marks {
        let letter = &mut chars[mark.position];
        let value = mark.effective();
        if value != letter.value {
            *letter = letter.clone().with_data(data! {value:value});
        }
    }
    marks
}

#[requires(marks.last().is_none_or(|mark| mark.position < chars.len()))]
#[bityzba::expensive_requires(marks.iter().all(|m| chars.get(m.position).is_some_and(|c| c.value == m.effective() && c.source_start == m.source.source_start && c.source_end == m.source.source_end)))]
#[ensures(ret.len() <= 3)]
pub(crate) fn word_warnings(
    chars: &[NormalizedSourceChar],
    marks: &[Breve],
) -> Vec<(crate::MorphologyWarningKind, SourceRange)> {
    use crate::MorphologyWarningKind::*;
    let values = normalized_values(chars);
    let index = NucleusIndex::new(&values);
    let mut warnings = Vec::new();
    for (kind, range) in [
        (ExperimentalCgv, cgv_range(index.read())),
        (ExperimentalMz, mz_pair_range(&values)),
        (
            BreveNotGlide,
            marks
                .iter()
                .find(|m| !m.glide && !m.failed())
                .map(|m| m.position..m.position + 1),
        ),
    ] {
        if let Some(range) = range {
            warnings.push((
                kind,
                source_range_from_normalized_range(chars, range)
                    .expect("a warning covers a written letter"),
            ));
        }
    }
    warnings.sort_by_key(|(_, range)| (range.start, range.end));
    warnings
}

#[requires(true)]
#[ensures(ret.len() == chars.len())]
fn normalized_values(chars: &[NormalizedSourceChar]) -> Vec<char> {
    chars.iter().map(|value| value.value).collect()
}

#[requires(range.start < range.end)]
#[requires(range.end <= chars.len())]
#[ensures(ret.as_ref().err().is_none_or(|insertion| insertion.position == chars[range.start].source_start))]
#[bityzba::expensive_ensures(ret.is_ok() == chars[range.start..range.end].iter().any(|value| value.source_start < value.source_end))]
fn source_range_from_normalized_range(
    chars: &[NormalizedSourceChar],
    range: Range<usize>,
) -> Result<SourceRange, SourceInsertion> {
    let slice = &chars[range.start..range.end];
    let mut written = slice
        .iter()
        .filter(|value| value.source_start < value.source_end);
    let Some(first) = written.next() else {
        return Err(SourceInsertion {
            position: slice[0].source_start,
        });
    };
    let (start, end) = written.fold(
        (first.source_start, first.source_end),
        |(start, end), value| (start.min(value.source_start), end.max(value.source_end)),
    );
    Ok(SourceRange::new(start, end))
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|(_, phonemes)| !phonemes.is_empty()))]
#[cfg(test)]
pub(crate) fn classify_word(normalized_word: &str) -> Option<(WordKind, String)> {
    classify_spelling(normalized_word, &[])
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|(_, phonemes)| !phonemes.is_empty()))]
pub(crate) fn classify_spelling(
    normalized_word: &str,
    marks: &[Breve],
) -> Option<(WordKind, String)> {
    let normalized_chars = text_chars(normalized_word);
    let stripped_chars = normalized_chars
        .iter()
        .copied()
        .filter(|&value| value != ',')
        .collect::<Vec<_>>();
    if stripped_chars.is_empty() {
        return None;
    }
    let cache = MorphologyRecognitionCache::new(&stripped_chars);
    if let Some(kind) = recognize_brivla(0, stripped_chars.len(), &cache) {
        return Some((kind, render_spelling(&normalized_chars, marks, 0, true)));
    }
    if is_cmevla_chars(&normalized_chars) {
        return Some((
            WordKind::Cmevla,
            mark_predictable_stress(&render_spelling(&normalized_chars, marks, 0, false)),
        ));
    }
    None
}

#[requires(stripped_start <= stripped_end && stripped_end <= cache.char_count())]
#[ensures(ret.is_none_or(|kind| matches!(kind, WordKind::Gismu | WordKind::Lujvo | WordKind::Fuhivla)))]
pub(crate) fn recognize_brivla(
    stripped_start: usize,
    stripped_end: usize,
    cache: &MorphologyRecognitionCache,
) -> Option<WordKind> {
    let stripped_chars = cache.chars();
    if cache.is_cancelled()
        || !ends_with_vocalic_nucleus(stripped_chars, stripped_start, stripped_end)
        || word_shape::blocks(cache, stripped_start, stripped_end)
    {
        return None;
    }
    if is_gismu_chars(&stripped_chars[stripped_start..stripped_end]) {
        return Some(WordKind::Gismu);
    }
    if is_lujvo_slice_with_cache(stripped_start, stripped_end, cache) {
        return Some(WordKind::Lujvo);
    }
    if is_fuhivla_shape_slice_with_cache(stripped_start, stripped_end, cache) {
        return Some(WordKind::Fuhivla);
    }
    None
}

#[requires(true)]
#[ensures(!ret.is_empty() || normalized_word.is_empty())]
pub(crate) fn canonicalize_word_phonemes(normalized_word: &str) -> String {
    render_spelling(&text_chars(normalized_word), &[], 0, false)
}

/// The reader has already resolved every written hint. Only letters
/// without a hint still need a glide for the phoneme text.
#[requires(offset <= usize::MAX - chars.len())]
#[ensures(ret.len() <= chars.len()*4)]
#[bityzba::expensive_ensures(!brivla || !ret.contains(','))]
pub(crate) fn render_spelling(
    chars: &[char],
    marks: &[Breve],
    offset: usize,
    brivla: bool,
) -> String {
    let mut next = marks.partition_point(|m| m.position < offset);
    let index = NucleusIndex::new(chars);
    let nuclei = index.read();
    let mut out = String::new();
    for (index, value) in chars.iter().copied().enumerate() {
        count_recognition_work!(Emission, Read);
        count_recognition_work!(Emission, Emit);
        if value == ',' {
            if !brivla {
                out.push(value);
            }
            continue;
        }
        let output = if marks
            .get(next)
            .is_some_and(|m| m.position == offset + index)
        {
            next += 1;
            value
        } else {
            nuclei
                .semivowel(index)
                .unwrap_or_else(|| normalize_vowel(value))
        };
        // A falling diphthong is one nucleus. Put the acute on its first vowel.
        let marked = nuclei
            .diphthong_end(index, chars.len())
            .is_some_and(|(_, end)| syllable_has_explicit_stress(chars, index, end));
        out.push(if marked { acute_vowel(output) } else { output });
    }
    if brivla {
        mark_predictable_stress(&out)
    } else {
        out
    }
}

#[cfg(test)]
#[requires(true)]
#[ensures(normalized_word.is_empty() -> ret.is_empty())]
#[bityzba::expensive_ensures(
    !ret.contains(',') && ret.is_empty() == normalized_word.chars().all(|value| value == ',')
)]
pub(crate) fn canonicalize_brivla_phonemes(normalized_word: &str) -> String {
    render_spelling(&text_chars(normalized_word), &[], 0, true)
}

#[requires(true)]
#[ensures(!ret.is_empty() || phonemes.is_empty())]
fn mark_predictable_stress(phonemes: &str) -> String {
    if has_explicit_stress(phonemes) {
        return phonemes.to_owned();
    }
    let stressable = stressable_nucleus_byte_starts(phonemes);
    let Some(&stress_index) = stressable.iter().rev().nth(1) else {
        return phonemes.to_owned();
    };
    let mut out = String::with_capacity(phonemes.len() + 1);
    for (index, ch) in phonemes.char_indices() {
        if index == stress_index {
            out.push(acute_vowel(ch));
        } else {
            out.push(ch);
        }
    }
    out
}

#[requires(true)]
#[ensures(true)]
fn has_explicit_stress(phonemes: &str) -> bool {
    phonemes
        .chars()
        .any(|ch| matches!(ch, 'á' | 'é' | 'í' | 'ó' | 'ú' | 'ý'))
}

#[requires(true)]
#[ensures(true)]
fn stressable_nucleus_byte_starts(phonemes: &str) -> Vec<usize> {
    let chars = text_chars(phonemes);
    let index = NucleusIndex::new(&chars);
    let nuclei = index.read();
    let byte_starts = phonemes
        .char_indices()
        .map(|(index, _)| index)
        .collect::<Vec<_>>();
    let mut starts = Vec::new();
    let mut index = 0;
    while index < chars.len() {
        if chars[index] == ',' {
            index += 1;
            continue;
        }
        if let Some((_, end)) = nuclei.diphthong_end(index, chars.len()) {
            if let Some(byte_start) = byte_starts.get(index).copied() {
                starts.push(byte_start);
            }
            index = end;
        } else if let Some(end) = nuclei.single_end(index, chars.len()) {
            if !matches!(chars[index], 'y' | 'ý')
                && let Some(byte_start) = byte_starts.get(index).copied()
            {
                starts.push(byte_start);
            }
            index = end;
        } else {
            index += 1;
        }
    }
    starts
}

#[requires(true)]
#[ensures(true)]
fn acute_vowel(ch: char) -> char {
    match ch {
        'a' | 'á' => 'á',
        'e' | 'é' => 'é',
        'i' | 'í' => 'í',
        'o' | 'ó' => 'ó',
        'u' | 'ú' => 'ú',
        other => other,
    }
}

#[cfg(test)]
#[requires(true)]
#[bityzba::expensive_requires(!word.contains(','))]
#[ensures(ret.as_ref().is_none_or(|parts| !parts.is_empty()))]
pub(crate) fn parse_canonical_lujvo_parts(word: &str) -> Option<Vec1<LujvoPart>> {
    let chars = text_chars(word);
    if chars.is_empty() {
        return None;
    }
    let cache = MorphologyRecognitionCache::new(&chars);
    let kind = recognize_brivla(0, chars.len(), &cache)?;
    if kind != WordKind::Lujvo {
        return None;
    }
    let phonemes = canonicalize_brivla_phonemes(word);
    lujvo_parts_with_cache(&RecognitionSpelling::whole(cache), &phonemes)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|parts| !parts.is_empty()))]
pub(crate) fn lujvo_parts_with_cache(
    spelling: &RecognitionSpelling,
    canonical_word: &str,
) -> Option<Vec1<LujvoPart>> {
    let canonical_chars = text_chars(canonical_word);
    if spelling.span.len() != canonical_chars.len() {
        return None;
    }
    let ranges = analyze_lujvo_part_ranges_chars_with_cache(spelling).ok()?;
    let offset = spelling.span.start;
    let ranges = ranges
        .into_iter()
        .map(|range| {
            range.with_data(data! { start: range.start - offset, end: range.end - offset })
        })
        .collect();
    let parts = lujvo_ranges_to_parts(&canonical_chars, ranges)?;
    Vec1::try_from_vec(parts).ok()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn invalid_lujvo_error_detail(
    spelling: &RecognitionSpelling,
) -> Option<MorphologyErrorDetail> {
    let chars = &spelling.cache.chars()[spelling.span.clone()];
    let Err(failure) = analyze_lujvo_part_ranges_chars_with_cache(spelling) else {
        return None;
    };
    // A word with no y keeps its old diagnostic.
    // A bare stressed y-less rafsi reaches the end, so the lujvo is incomplete.
    // A stressed initial rafsi with input left expects a short final rafsi.
    // That failure is invalid lujvo even when the word has no y.
    let expects_short_final = failure.expected == LujvoParseExpectation::ShortFinalRafsi;
    if !failure.incomplete && !expects_short_final && !chars.iter().any(|value| is_y(*value)) {
        return None;
    }
    let offset = spelling.span.start;
    failure
        .with_data(data! {
            index: failure.index - offset,
            rafsi_start: failure.rafsi_start - offset,
        })
        .to_detail(chars)
}

#[invariant(
    self.rafsi_start <= self.index
        && (self.expected != LujvoParseExpectation::ShortFinalRafsi || self.rafsi_start < self.index)
        && (!self.incomplete
            || (self.rafsi_start < self.index
                && matches!(
                    self.expected,
                    LujvoParseExpectation::ShortFinalRafsi
                        | LujvoParseExpectation::FinalOrInitialRafsi
                )))
)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct LujvoParseFailure {
    /// End of the recognized prefix, as a char index into the candidate.
    index: usize,
    /// Start of the recognized trailing rafsi.
    /// The span is `chars[rafsi_start..index]`.
    /// A failure with no trailing rafsi keeps this equal to `index`.
    rafsi_start: usize,
    /// The continuation this rafsi still needs.
    /// A stressed initial rafsi expects a short final rafsi.
    /// That rafsi is a stressed extended rafsi, a stressed y-rafsi, or a stressed y-less rafsi.
    /// An unstressed initial rafsi expects another initial rafsi or a final part.
    expected: LujvoParseExpectation,
    /// True when that rafsi reaches the end of the span.
    /// No input remains, so the lujvo is incomplete.
    incomplete: bool,
    /// True when the matched rafsi production ends on y.
    /// The renderer reads this flag. It does not scan the letters.
    ends_on_y: bool,
}

impl LujvoParseFailure {
    #[requires(true)]
    #[ensures(ret.index == index)]
    #[ensures(ret.rafsi_start == index)]
    #[ensures(ret.expected == expected)]
    #[ensures(!ret.incomplete)]
    #[ensures(!ret.ends_on_y)]
    fn new(index: usize, expected: LujvoParseExpectation) -> Self {
        new!(LujvoParseFailure {
            index: index,
            rafsi_start: index,
            expected: expected,
            incomplete: false,
            ends_on_y: false,
        })
    }

    #[requires(rafsi_start < index)]
    #[requires(
        !incomplete
            || matches!(
                expected,
                LujvoParseExpectation::ShortFinalRafsi | LujvoParseExpectation::FinalOrInitialRafsi
            )
    )]
    #[ensures(ret.index == index)]
    #[ensures(ret.rafsi_start == rafsi_start)]
    #[ensures(ret.expected == expected)]
    #[ensures(ret.incomplete == incomplete)]
    #[ensures(ret.ends_on_y == ends_on_y)]
    fn with_rafsi(
        rafsi_start: usize,
        index: usize,
        expected: LujvoParseExpectation,
        incomplete: bool,
        ends_on_y: bool,
    ) -> Self {
        new!(LujvoParseFailure {
            index: index,
            rafsi_start: rafsi_start,
            expected: expected,
            incomplete: incomplete,
            ends_on_y: ends_on_y,
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn to_detail(self, chars: &[char]) -> Option<MorphologyErrorDetail> {
        if self.index == 0 || self.index > chars.len() || self.rafsi_start > self.index {
            return None;
        }
        let parsed_prefix = chars[..self.index].iter().collect::<String>();
        let rafsi_start = self.rafsi_start;
        if self.incomplete {
            Some(new!(MorphologyErrorDetail::IncompleteLujvo {
                parsed_prefix: parsed_prefix,
                rafsi_start: rafsi_start,
                expected: self.expected,
                ends_on_y: self.ends_on_y,
            }))
        } else {
            Some(new!(MorphologyErrorDetail::InvalidLujvo {
                parsed_prefix: Some(parsed_prefix),
                rafsi_start: rafsi_start,
                expected: self.expected,
                ends_on_y: self.ends_on_y,
            }))
        }
    }
}

#[invariant(self.start < self.end, "lujvo part ranges must cover a non-empty span")]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct LujvoPartRange {
    kind: LujvoPartRangeKind,
    start: usize,
    end: usize,
}

impl LujvoPartRange {
    #[requires(start < end)]
    #[ensures(ret.kind == LujvoPartRangeKind::Rafsi)]
    #[ensures(ret.start == start)]
    #[ensures(ret.end == end)]
    fn rafsi(start: usize, end: usize) -> Self {
        new!(LujvoPartRange {
            kind: LujvoPartRangeKind::Rafsi,
            start: start,
            end: end,
        })
    }

    #[requires(start < end)]
    #[ensures(ret.kind == LujvoPartRangeKind::Hyphen)]
    #[ensures(ret.start == start)]
    #[ensures(ret.end == end)]
    fn hyphen(start: usize, end: usize) -> Self {
        new!(LujvoPartRange {
            kind: LujvoPartRangeKind::Hyphen,
            start: start,
            end: end,
        })
    }
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum LujvoPartRangeKind {
    Rafsi,
    Hyphen,
}

#[cfg(test)]
#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|ranges| !ranges.is_empty()) || ret.is_err())]
fn analyze_lujvo_part_ranges_chars(
    chars: &[char],
) -> Result<Vec1<LujvoPartRange>, LujvoParseFailure> {
    let spelling = RecognitionSpelling::whole(MorphologyRecognitionCache::new(chars));
    analyze_lujvo_part_ranges_chars_with_cache(&spelling)
}

#[requires(true)]
#[ensures(ret.as_ref().is_ok_and(|ranges| !ranges.is_empty()) || ret.is_err())]
fn analyze_lujvo_part_ranges_chars_with_cache(
    spelling: &RecognitionSpelling,
) -> Result<Vec1<LujvoPartRange>, LujvoParseFailure> {
    let cache = &spelling.cache;
    let start = spelling.span.start;
    let end = spelling.span.end;
    if cache.is_cancelled() {
        return Err(LujvoParseFailure::new(
            start,
            LujvoParseExpectation::InitialOrStandaloneFinalRafsi,
        ));
    }

    let mut failure = None;
    if !cache.ranges().allows_lujvo(start, end) {
        record_lujvo_failure(&mut failure, start, false);
        return Err(failure.expect("initial lujvo failure was recorded"));
    }
    // Every length uses the same analysis. A stressed initial rafsi that
    // reaches the end records an incomplete short-final failure there.
    if let Some(ranges) = lujvo_paths::analyze(cache, start, end, &mut failure)
        && let Ok(ranges) = Vec1::try_from_vec(ranges)
    {
        return Ok(ranges);
    }
    Err(failure.unwrap_or_else(|| {
        LujvoParseFailure::new(start, LujvoParseExpectation::InitialOrStandaloneFinalRafsi)
    }))
}

#[requires(true)]
#[ensures(true)]
fn merge_lujvo_failure(
    failure: &mut Option<LujvoParseFailure>,
    candidate: Option<LujvoParseFailure>,
) {
    if let Some(candidate) = candidate
        && failure.is_none_or(|current| candidate.index > current.index)
    {
        *failure = Some(candidate);
    }
}

#[requires(true)]
#[ensures(true)]
fn record_lujvo_failure(
    failure: &mut Option<LujvoParseFailure>,
    index: usize,
    has_initial_rafsi: bool,
) {
    let expected = if has_initial_rafsi {
        LujvoParseExpectation::FinalOrInitialRafsi
    } else {
        LujvoParseExpectation::InitialOrStandaloneFinalRafsi
    };
    let candidate = LujvoParseFailure::new(index, expected);
    if failure.is_none_or(|current| candidate.index > current.index) {
        *failure = Some(candidate);
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|syllables| syllables.iter().all(|syllable| !syllable.is_empty())))]
pub(crate) fn pronunciation_syllable_texts(phonemes: &str) -> Option<Vec<String>> {
    let chars = pronunciation_chars(phonemes)?;
    if chars.is_empty() {
        return None;
    }
    strict_pronunciation_syllable_texts(&chars)
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn classify_lujvo_rafsi(text: &str) -> crate::ValsiLujvoRafsiKind {
    // A comma marks a syllable. Filter it once, while this list is built.
    // The recognizers read letters only.
    // The class rules read canonical letters: no stress or glide marks, and
    // one apostrophe spelling. A comma marks a syllable; canonical text has
    // none.
    let canonical = crate::canonicalize_text(text);
    let chars: Vec<char> = canonical.chars().filter(|value| *value != ',').collect();
    let nucleus_index = NucleusIndex::new(&chars);
    let nuclei = nucleus_index.read();
    if chars.is_empty() {
        return crate::ValsiLujvoRafsiKind::Unknown;
    }
    let end = chars.len();
    if is_cultural_rafsi_slice(&chars, 0, end) {
        return crate::ValsiLujvoRafsiKind::Cultural;
    }
    if is_gismu_slice(&chars, 0, end) {
        return crate::ValsiLujvoRafsiKind::Gismu;
    }
    if is_fuhivla_shape_slice(&chars, 0, end) {
        return crate::ValsiLujvoRafsiKind::Fuhivla;
    }
    if cvc_rafsi_end(nuclei, 0) == Some(end) {
        return crate::ValsiLujvoRafsiKind::Cvc;
    }
    if ccv_rafsi_end(nuclei, 0) == Some(end) {
        return crate::ValsiLujvoRafsiKind::Ccv;
    }
    if cvv_rafsi_ends(nuclei, 0)
        .into_iter()
        .any(|rafsi_end| rafsi_end == end)
    {
        return crate::ValsiLujvoRafsiKind::Cvv;
    }
    if long_rafsi_ends(nuclei, 0)
        .into_iter()
        .any(|rafsi_end| rafsi_end == end)
    {
        return crate::ValsiLujvoRafsiKind::Long;
    }
    if rafsi_string_slice(&chars, 0, end) {
        return crate::ValsiLujvoRafsiKind::Extended;
    }
    crate::ValsiLujvoRafsiKind::Unknown
}

#[requires(true)]
#[ensures(!ret || !text.is_empty())]
pub(crate) fn is_lujvo_rafsi_fragment(text: &str) -> bool {
    let canonical = crate::canonicalize_text(text.trim_matches(','));
    if classify_lujvo_rafsi(&canonical) != crate::ValsiLujvoRafsiKind::Unknown
        || crate::is_fuhivla_rafsi_form(&canonical)
    {
        return true;
    }

    // `is_fuhivla_shape_slice` reads canonical letters only.
    let mut chars: Vec<char> = canonical.chars().filter(|value| *value != ',').collect();
    if chars.is_empty() {
        return false;
    }

    // Extended and cultural fu'ivla rafsi are the fu'ivla stem with its final
    // vowel removed. Test that exact segmenter shape rule with each possible
    // final vowel; unlike jvozba's RafsiShape, this also covers consonant-final
    // pieces such as `spaget`, `kulnrfars`, and `akt`.
    //
    // Each trial appends a different vowel, so the five strings are not one
    // candidate and cannot share a table. A sparse cache starts empty, so
    // these trials do not allocate a square.
    for final_vowel in ['a', 'e', 'i', 'o', 'u'] {
        chars.push(final_vowel);
        let is_fuhivla = is_fuhivla_shape_slice(&chars, 0, chars.len());
        chars.pop();
        if is_fuhivla {
            return true;
        }
    }
    false
}

/// Match every exact CLL 4.7 stage-3 form split of a fu'ivla's canonical phonemes.
#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|form| form.splits.len() <= 2))]
#[bityzba::expensive_ensures(ret.as_ref().is_none_or(|form| {
    let comma_free: String = text.chars().filter(|&value| value != ',').collect();
    form.splits.iter().all(|split| {
        split
            .classifier
            .as_str()
            .chars()
            .chain(std::iter::once(split.hyphen.as_char()))
            .chain(split.rest.as_str().chars())
            .eq(comma_free.chars())
    })
}))]
pub(crate) fn fuhivla_stage_3_form(text: &str) -> Option<crate::ValsiStage3Form> {
    // Keep original non-comma phonemes (including stress and glide marks) so
    // display pieces preserve the original phoneme boundaries.
    let marked: Vec<char> = text.chars().filter(|&value| value != ',').collect();
    if marked.len() < 5 {
        return None;
    }
    // Exclude experimental CGV and `mz` spellings on marked phonemes before
    // matching (CLL 3.6 and 4.7 step 4).
    let nuclei = NucleusIndex::new(&marked);
    if cgv_range(nuclei.read()).is_some() || mz_pair_range(&marked).is_some() {
        return None;
    }

    let mut splits = Vec::new();
    for classifier_len in [3, 4] {
        if marked.len() < classifier_len + 2 {
            continue;
        }
        if !is_stage_3_classifier_chars(&marked[..classifier_len]) {
            continue;
        }
        let rest_first = marked[classifier_len + 1];
        let rest_second = marked.get(classifier_len + 2).copied();
        let Some(expected_hyphen) =
            expected_stage_3_hyphen_chars(marked[classifier_len - 1], rest_first, rest_second)
        else {
            continue;
        };
        if marked[classifier_len] != expected_hyphen.as_char() {
            continue;
        }
        let classifier = Phonemes::from_canonical(marked[..classifier_len].iter().collect())
            .expect("stage-3 classifier is canonical non-empty phonemes");
        let rest = Phonemes::from_canonical(marked[classifier_len + 1..].iter().collect())
            .expect("stage-3 rest is canonical non-empty phonemes");
        splits.push(new!(crate::ValsiStage3Split {
            classifier,
            hyphen: expected_hyphen,
            rest,
        }));
    }

    Vec1::try_from_vec(splits)
        .ok()
        .map(|splits| new!(crate::ValsiStage3Form { splits }))
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn is_valid_stage_3_classifier(text: &str) -> bool {
    if text.contains(',') {
        return false;
    }
    let mut iter = text.chars();
    let (Some(c0), Some(c1), Some(c2)) = (iter.next(), iter.next(), iter.next()) else {
        return false;
    };
    match (iter.next(), iter.next()) {
        (None, None) => is_stage_3_classifier_chars(&[c0, c1, c2]),
        (Some(c3), None) => is_stage_3_classifier_chars(&[c0, c1, c2, c3]),
        _ => false,
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn expected_stage_3_hyphen(
    classifier: &str,
    rest: &str,
) -> Option<crate::ValsiStage3Hyphen> {
    if classifier.contains(',') || rest.contains(',') {
        return None;
    }
    let classifier_last = classifier.chars().last()?;
    let mut rest_chars = rest.chars();
    let rest_first = rest_chars.next()?;
    let rest_second = rest_chars.next();
    expected_stage_3_hyphen_chars(classifier_last, rest_first, rest_second)
}

#[requires(true)]
#[ensures(true)]
fn is_stage_3_classifier_chars(chars: &[char]) -> bool {
    match *chars {
        [c0, c1, c2] => {
            (is_consonant(c0) && is_vowel(c1) && is_consonant(c2))
                || (initial_pair_chars(c0, c1) && is_vowel(c2))
        }
        [c0, c1, c2, c3] => {
            (is_consonant(c0) && is_vowel(c1) && permissible_consonant_pair(c2, c3))
                || (initial_pair_chars(c0, c1) && is_vowel(c2) && is_consonant(c3))
        }
        _ => false,
    }
}

#[requires(true)]
#[ensures(ret.is_some() == is_consonant(rest_first))]
fn expected_stage_3_hyphen_chars(
    classifier_last: char,
    rest_first: char,
    rest_second: Option<char>,
) -> Option<crate::ValsiStage3Hyphen> {
    if !is_consonant(rest_first) {
        return None;
    }
    let use_l = (classifier_last == 'r' && rest_first == 'n')
        || (classifier_last == 'n' && rest_first == 'r')
        || (classifier_last == 'r'
            && matches!(
                (rest_first, rest_second),
                ('t', Some('c' | 's')) | ('d', Some('j' | 'z'))
            ));
    if use_l {
        Some(crate::ValsiStage3Hyphen::L)
    } else if classifier_last == 'r' || rest_first == 'r' {
        Some(crate::ValsiStage3Hyphen::N)
    } else {
        Some(crate::ValsiStage3Hyphen::R)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[invariant(true)]
struct PronunciationChar {
    original: char,
    annotated: char,
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|chars| {
    chars.iter().all(|value| value.original != ',' && value.annotated != ',')
}))]
fn pronunciation_chars(phonemes: &str) -> Option<Vec<PronunciationChar>> {
    let mut chars = phonemes
        .chars()
        .filter(|value| *value != ',')
        .map(|original| {
            pronunciation_base_char(original).map(|annotated| PronunciationChar {
                original,
                annotated,
            })
        })
        .collect::<Option<Vec<_>>>()?;
    mark_pronunciation_glides(&mut chars)?;
    Some(chars)
}

#[requires(chars.iter().all(|value| value.annotated != ','))]
#[ensures(ret.as_ref().is_some_and(|syllables| syllables.iter().all(|syllable| !syllable.is_empty())) || ret.is_none())]
fn strict_pronunciation_syllable_texts(chars: &[PronunciationChar]) -> Option<Vec<String>> {
    if !chars
        .iter()
        .any(|value| is_pronunciation_vowel(value.annotated))
    {
        return None;
    }
    let ranges = split_pronunciation_after_nuclei(chars);
    let mut syllables = Vec::new();
    for (index, range) in ranges.iter().enumerate() {
        let piece = &chars[range.clone()];
        if index == ranges.len() - 1
            && !piece
                .iter()
                .any(|value| is_pronunciation_vowel(value.annotated))
        {
            apply_pronunciation_coda(&mut syllables, piece, None)?;
            continue;
        }
        if piece
            .last()
            .is_some_and(|value| is_pronunciation_offglide(value.annotated))
            && (piece.len() < 2 || !is_pronunciation_vowel(piece[piece.len() - 2].annotated))
        {
            return None;
        }
        let nucleus_len = if piece
            .last()
            .is_some_and(|value| is_pronunciation_offglide(value.annotated))
        {
            2
        } else {
            1
        };
        let onset = &piece[..piece.len().checked_sub(nucleus_len)?];
        let nucleus = pronunciation_original_text(&piece[piece.len() - nucleus_len..]);
        if onset.is_empty() {
            if index != 0 {
                return None;
            }
            syllables.push(nucleus);
            continue;
        }
        if onset.len() == 1 && onset[0].annotated == '\'' {
            if index == 0 {
                return None;
            }
            syllables.push(format!("'{}", nucleus));
            continue;
        }
        if onset.len() == 1 && is_pronunciation_onglide(onset[0].annotated) {
            let mut syllable = String::with_capacity(onset[0].original.len_utf8() + nucleus.len());
            syllable.push(onset[0].original);
            syllable.push_str(&nucleus);
            syllables.push(syllable);
            continue;
        }
        if pronunciation_hard_onset(onset) {
            let mut syllable = pronunciation_original_text(onset);
            syllable.push_str(&nucleus);
            syllables.push(syllable);
            continue;
        }
        if onset.iter().any(|value| value.annotated == '\'') {
            return None;
        }
        split_pronunciation_onset(&mut syllables, onset, &nucleus)?;
    }
    Some(syllables)
}

#[requires(chars.iter().all(|value| value.annotated != ','))]
#[ensures(ret.iter().all(|range| range.start < range.end && range.end <= chars.len()))]
fn split_pronunciation_after_nuclei(chars: &[PronunciationChar]) -> Vec<Range<usize>> {
    let mut pieces = Vec::new();
    let mut start = 0;
    for index in 0..chars.len() {
        let current = chars[index].annotated;
        let next = chars.get(index + 1).map(|value| value.annotated);
        if (is_pronunciation_vowel(current) && !next.is_some_and(is_pronunciation_offglide))
            || is_pronunciation_offglide(current)
        {
            pieces.push(start..index + 1);
            start = index + 1;
        }
    }
    if start < chars.len() {
        pieces.push(start..chars.len());
    }
    pieces
}

#[requires(true)]
#[ensures(ret.is_none_or(|_| {
    chars.iter().all(|value| {
        is_consonant(value.annotated)
            || is_pronunciation_vowel(value.annotated)
            || matches!(value.annotated, 'q' | 'w' | 'ĭ' | 'ŭ' | '\'')
    })
}))]
fn mark_pronunciation_glides(chars: &mut [PronunciationChar]) -> Option<()> {
    for index in (0..chars.len()).rev() {
        let value = chars[index].annotated;
        if !matches!(value, 'i' | 'u') {
            continue;
        }
        let (onglide, offglide) = if value == 'i' {
            ('q', 'ĭ')
        } else {
            ('w', 'ŭ')
        };
        if chars
            .get(index + 1)
            .is_some_and(|next| is_pronunciation_vowel(next.annotated))
        {
            chars[index].annotated = onglide;
            continue;
        }
        if index == 0 {
            continue;
        }
        let previous = chars[index - 1].annotated;
        if !matches!(previous, 'a' | 'e' | 'o' | 'y') {
            continue;
        }
        if !pronunciation_diphthong(previous, value) {
            return None;
        }
        chars[index].annotated = offglide;
        if chars
            .get(index + 1)
            .is_some_and(|next| next.annotated == onglide)
        {
            return None;
        }
    }
    Some(())
}

#[requires(true)]
#[ensures(true)]
fn pronunciation_diphthong(first: char, second: char) -> bool {
    matches!((first, second), ('a' | 'e' | 'o', 'i') | ('a', 'u'))
}

#[requires(chars.iter().all(|value| value.original != ','))]
#[ensures(!ret.is_empty() || chars.is_empty())]
fn pronunciation_original_text(chars: &[PronunciationChar]) -> String {
    chars.iter().map(|value| value.original).collect()
}

#[requires(true)]
#[ensures(ret.is_some() == (is_consonant(value) || pronunciation_base_vowel(value).is_some() || matches!(value, 'ĭ' | 'ŭ' | '\'')))]
fn pronunciation_base_char(value: char) -> Option<char> {
    pronunciation_base_vowel(value)
        .or_else(|| is_consonant(value).then_some(value))
        .or_else(|| matches!(value, 'ĭ').then_some('i'))
        .or_else(|| matches!(value, 'ŭ').then_some('u'))
        .or_else(|| matches!(value, '\'').then_some('\''))
}

#[requires(true)]
#[ensures(ret.is_none_or(|value| matches!(value, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')))]
fn pronunciation_base_vowel(value: char) -> Option<char> {
    match value {
        'a' | 'á' => Some('a'),
        'e' | 'é' => Some('e'),
        'i' | 'í' => Some('i'),
        'o' | 'ó' => Some('o'),
        'u' | 'ú' => Some('u'),
        'y' | 'ý' => Some('y'),
        _ => None,
    }
}

#[requires(true)]
#[ensures(ret == matches!(value, 'a' | 'e' | 'i' | 'o' | 'u' | 'y'))]
fn is_pronunciation_vowel(value: char) -> bool {
    matches!(value, 'a' | 'e' | 'i' | 'o' | 'u' | 'y')
}

#[requires(true)]
#[ensures(ret == matches!(value, 'q' | 'w'))]
fn is_pronunciation_onglide(value: char) -> bool {
    matches!(value, 'q' | 'w')
}

#[requires(true)]
#[ensures(ret == matches!(value, 'ĭ' | 'ŭ'))]
fn is_pronunciation_offglide(value: char) -> bool {
    matches!(value, 'ĭ' | 'ŭ')
}

#[requires(true)]
#[ensures(true)]
fn pronunciation_hard_onset(chars: &[PronunciationChar]) -> bool {
    match chars {
        [] => true,
        [value] => is_consonant(value.annotated),
        [first, second] => {
            initial_pair_chars(first.annotated, second.annotated)
                || (is_consonant(first.annotated) && is_pronunciation_onglide(second.annotated))
        }
        [first, second, third] => {
            (initial_pair_chars(first.annotated, second.annotated)
                && is_pronunciation_onglide(third.annotated))
                || is_sibilant(first.annotated)
                    && initial_pair_chars(first.annotated, second.annotated)
                    && initial_pair_chars(second.annotated, third.annotated)
                    && is_liquid(third.annotated)
        }
        [first, second, third, fourth] => {
            valid_three_consonant_initial(&[first.annotated, second.annotated, third.annotated], 0)
                && is_pronunciation_onglide(fourth.annotated)
        }
        _ => false,
    }
}

#[requires(chars.iter().all(|value| is_consonant(value.annotated)))]
#[ensures(ret.as_ref().is_none_or(|(_, syllables)| syllables.iter().all(|syllable| !syllable.is_empty())))]
fn parse_previous_pronunciation_coda(
    chars: &[PronunciationChar],
) -> Option<(Option<PronunciationChar>, Vec<String>)> {
    if chars.is_empty() {
        return Some((None, Vec::new()));
    }
    if (chars.len() - 1).is_multiple_of(2)
        && is_consonant(chars[0].annotated)
        && let Some(syllables) = pronunciation_consonantal_syllables(&chars[1..])
    {
        return Some((Some(chars[0]), syllables));
    }
    if chars.len().is_multiple_of(2)
        && let Some(syllables) = pronunciation_consonantal_syllables(chars)
    {
        return Some((None, syllables));
    }
    None
}

#[requires(chars.len().is_multiple_of(2))]
#[ensures(ret.as_ref().is_none_or(|syllables| syllables.iter().all(|syllable| !syllable.is_empty())))]
fn pronunciation_consonantal_syllables(chars: &[PronunciationChar]) -> Option<Vec<String>> {
    let mut syllables = Vec::new();
    for chunk in chars.chunks(2) {
        let [first, second] = chunk else {
            return None;
        };
        if is_consonant(first.annotated)
            && is_syllabic(second.annotated)
            && first.annotated != second.annotated
        {
            syllables.push(pronunciation_original_text(chunk));
        } else {
            return None;
        }
    }
    Some(syllables)
}

#[requires(chars.iter().all(|value| is_consonant(value.annotated) || is_pronunciation_onglide(value.annotated) || value.annotated == '\''))]
#[ensures(true)]
fn apply_pronunciation_coda(
    syllables: &mut Vec<String>,
    chars: &[PronunciationChar],
    next_consonant: Option<PronunciationChar>,
) -> Option<()> {
    if next_consonant.is_none()
        && chars
            .iter()
            .any(|value| is_pronunciation_onglide(value.annotated) || value.annotated == '\'')
    {
        return None;
    }
    let (coda, consonantal_syllables) = parse_previous_pronunciation_coda(chars)?;
    if let Some(coda) = coda {
        let next = consonantal_syllables
            .first()
            .and_then(|syllable| syllable.chars().next())
            .or(next_consonant.map(|value| value.annotated));
        if let Some(next) = next
            && !pronunciation_pair_permissible(coda.annotated, next)
        {
            return None;
        }
        let previous = syllables.last_mut()?;
        previous.push(coda.original);
    }
    syllables.extend(consonantal_syllables);
    Some(())
}

#[requires(!onset.is_empty())]
#[requires(nucleus.chars().count() <= 2)]
#[ensures(true)]
fn split_pronunciation_onset(
    syllables: &mut Vec<String>,
    onset: &[PronunciationChar],
    nucleus: &str,
) -> Option<()> {
    let (suffix_len, hard_onset) = (1..=onset.len().min(4)).rev().find_map(|suffix_len| {
        let hard_onset = &onset[onset.len() - suffix_len..];
        if !pronunciation_hard_onset(hard_onset) {
            return None;
        }
        let prefix = &onset[..onset.len() - suffix_len];
        let (coda, consonantal_syllables) = parse_previous_pronunciation_coda(prefix)?;
        if consonantal_syllables.is_empty()
            && let (Some(coda), Some(first)) = (coda, hard_onset.first())
            && !pronunciation_pair_permissible(coda.annotated, first.annotated)
        {
            return None;
        }
        if !consonantal_syllables.is_empty()
            && let (Some(previous), Some(first)) = (prefix.last(), hard_onset.first())
            && !pronunciation_pair_permissible(previous.annotated, first.annotated)
        {
            return None;
        }
        let triple_prefix = if consonantal_syllables.is_empty() {
            coda
        } else {
            prefix.last().copied()
        };
        if let Some(previous) = triple_prefix
            && hard_onset.len() >= 2
            && forbidden_consonant_triple_chars(
                previous.annotated,
                hard_onset[0].annotated,
                hard_onset[1].annotated,
            )
        {
            return None;
        }
        Some((suffix_len, hard_onset))
    })?;
    let prefix = &onset[..onset.len() - suffix_len];
    apply_pronunciation_coda(syllables, prefix, hard_onset.first().copied())?;
    let mut syllable = pronunciation_original_text(hard_onset);
    syllable.push_str(nucleus);
    syllables.push(syllable);
    Some(())
}

#[requires(true)]
#[ensures(ret == experimental_permissible_consonant_pair(first, second))]
fn pronunciation_pair_permissible(first: char, second: char) -> bool {
    experimental_permissible_consonant_pair(first, second)
}

#[requires(true)]
#[ensures(ret == matches!((first, second, third), ('n', 'd', 'j' | 'z') | ('n', 't', 'c' | 's')))]
fn forbidden_consonant_triple_chars(first: char, second: char, third: char) -> bool {
    matches!(
        (first, second, third),
        ('n', 'd', 'j' | 'z') | ('n', 't', 'c' | 's')
    )
}

#[invariant(::Emit { value, .. } => is_valid_normalized_char(*value))]
#[invariant(::EmitText { text } => !text.is_empty() && text.chars().all(is_valid_normalized_char))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum NormalizedCharEvent {
    Emit {
        value: char,
        implicit_apostrophe_vowel: bool,
    },
    EmitText {
        text: &'static str,
    },
    StressPrevious,
    StressPreviousVowel,
    Ignore,
}

#[requires(true)]
#[ensures(true)]
fn normalize_char_event(value: char, options: &MorphologyOptions) -> Option<NormalizedCharEvent> {
    if (options.accept_latin || options.accept_cyrillic || options.accept_zbalermorna)
        && is_combining_stress_mark(value)
    {
        return Some(new!(NormalizedCharEvent::StressPrevious));
    }
    if options.accept_zbalermorna && is_zbalermorna_stress_mark(value) {
        return Some(new!(NormalizedCharEvent::StressPreviousVowel));
    }
    if options.accept_zbalermorna && is_zbalermorna_ignored_mark(value) {
        return Some(new!(NormalizedCharEvent::Ignore));
    }
    if options.accept_latin && is_latin_apostrophe(value) {
        return Some(normalized_emit('\'', false));
    }
    if options.accept_cyrillic && is_cyrillic_apostrophe(value) {
        return Some(normalized_emit('\'', false));
    }
    if value.is_ascii_digit() {
        return Some(normalized_emit(value, false));
    }
    if options.accept_latin
        && let Some(normalized) = normalize_latin_char(value, options)
    {
        return Some(normalized_emit(normalized, false));
    }
    if options.accept_cyrillic
        && let Some((normalized, implicit_apostrophe_vowel)) =
            normalize_cyrillic_char(value, options)
    {
        return Some(normalized_emit(normalized, implicit_apostrophe_vowel));
    }
    if options.accept_zbalermorna
        && let Some(normalized) = normalize_zbalermorna_text(value)
    {
        return Some(new!(NormalizedCharEvent::EmitText { text: normalized }));
    }
    None
}

#[requires(is_valid_normalized_char(value))]
#[ensures(matches!(ret.as_data(), data!(NormalizedCharEvent::Emit { value: emitted, implicit_apostrophe_vowel }) if *emitted == value && *implicit_apostrophe_vowel == insert_implicit_apostrophe))]
fn normalized_emit(value: char, insert_implicit_apostrophe: bool) -> NormalizedCharEvent {
    new!(NormalizedCharEvent::Emit {
        value,
        implicit_apostrophe_vowel: insert_implicit_apostrophe,
    })
}

#[requires(true)]
#[ensures(true)]
fn normalize_latin_char(value: char, options: &MorphologyOptions) -> Option<char> {
    let normalized = match value {
        'A' => {
            return Some(if options.uppercase_marks_stress {
                'á'
            } else {
                'a'
            });
        }
        'E' => {
            return Some(if options.uppercase_marks_stress {
                'é'
            } else {
                'e'
            });
        }
        'I' => {
            return Some(if options.uppercase_marks_stress {
                'í'
            } else {
                'i'
            });
        }
        'O' => {
            return Some(if options.uppercase_marks_stress {
                'ó'
            } else {
                'o'
            });
        }
        'U' => {
            return Some(if options.uppercase_marks_stress {
                'ú'
            } else {
                'u'
            });
        }
        'Y' => {
            return Some(if options.uppercase_marks_stress {
                'ý'
            } else {
                'y'
            });
        }
        'Á' | 'À' | 'à' => 'á',
        'É' | 'È' | 'è' => 'é',
        'Í' | 'Ì' | 'ì' => 'í',
        'Ó' | 'Ò' | 'ò' => 'ó',
        'Ú' | 'Ù' | 'ù' => 'ú',
        'Ý' | 'Ỳ' | 'ỳ' => 'ý',
        'Ĭ' => 'ĭ',
        'Ŭ' => 'ŭ',
        _ => value.to_ascii_lowercase(),
    };
    is_valid_normalized_char(normalized).then_some(normalized)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|(value, _)| is_valid_normalized_char(*value)))]
fn normalize_cyrillic_char(value: char, options: &MorphologyOptions) -> Option<(char, bool)> {
    match value {
        'а' => Some(('a', true)),
        'А' => Some((stressable_uppercase_vowel('a', options), true)),
        'е' | 'э' | 'є' => Some(('e', true)),
        'Е' | 'Э' | 'Є' => Some((stressable_uppercase_vowel('e', options), true)),
        'и' | 'і' => Some(('i', true)),
        'И' | 'І' => Some((stressable_uppercase_vowel('i', options), true)),
        'о' => Some(('o', true)),
        'О' => Some((stressable_uppercase_vowel('o', options), true)),
        'у' => Some(('u', true)),
        'У' => Some((stressable_uppercase_vowel('u', options), true)),
        'ъ' | 'ы' | 'ә' => Some(('y', true)),
        'Ъ' | 'Ы' | 'Ә' => Some((stressable_uppercase_vowel('y', options), true)),
        'й' | 'Й' | 'ј' | 'Ј' => Some(('ĭ', false)),
        'ў' | 'Ў' => Some(('ŭ', false)),
        'б' | 'Б' => Some(('b', false)),
        'ш' | 'Ш' | 'щ' | 'Щ' => Some(('c', false)),
        'д' | 'Д' => Some(('d', false)),
        'ф' | 'Ф' => Some(('f', false)),
        'г' | 'Г' | 'ґ' | 'Ґ' => Some(('g', false)),
        'ж' | 'Ж' => Some(('j', false)),
        'к' | 'К' => Some(('k', false)),
        'л' | 'Л' => Some(('l', false)),
        'м' | 'М' => Some(('m', false)),
        'н' | 'Н' => Some(('n', false)),
        'п' | 'П' => Some(('p', false)),
        'р' | 'Р' => Some(('r', false)),
        'с' | 'С' => Some(('s', false)),
        'т' | 'Т' => Some(('t', false)),
        'в' | 'В' => Some(('v', false)),
        'х' | 'Х' => Some(('x', false)),
        'з' | 'З' => Some(('z', false)),
        ',' => Some((',', false)),
        _ => None,
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| text.chars().all(is_valid_normalized_char)))]
fn normalize_zbalermorna_text(value: char) -> Option<&'static str> {
    match value {
        '\u{ed80}' => Some("p"),
        '\u{ed81}' => Some("t"),
        '\u{ed82}' => Some("k"),
        '\u{ed83}' => Some("f"),
        '\u{ed84}' => Some("l"),
        '\u{ed85}' => Some("s"),
        '\u{ed86}' => Some("c"),
        '\u{ed87}' => Some("m"),
        '\u{ed88}' => Some("x"),
        '\u{ed8a}' => Some("'"),
        '\u{ed90}' => Some("b"),
        '\u{ed91}' => Some("d"),
        '\u{ed92}' => Some("g"),
        '\u{ed93}' => Some("v"),
        '\u{ed94}' => Some("r"),
        '\u{ed95}' => Some("z"),
        '\u{ed96}' => Some("j"),
        '\u{ed97}' => Some("n"),
        '\u{ed9a}' => Some(","),
        '\u{eda0}' | '\u{edb0}' => Some("a"),
        '\u{eda1}' | '\u{edb1}' => Some("e"),
        '\u{eda2}' | '\u{edb2}' => Some("i"),
        '\u{eda3}' | '\u{edb3}' => Some("o"),
        '\u{eda4}' | '\u{edb4}' => Some("u"),
        '\u{eda5}' | '\u{edb5}' => Some("y"),
        '\u{eda6}' => Some("aĭ"),
        '\u{eda7}' => Some("eĭ"),
        '\u{eda8}' => Some("oĭ"),
        '\u{eda9}' => Some("aŭ"),
        '\u{edaa}' => Some("ĭ"),
        '\u{edab}' => Some("ŭ"),
        _ => None,
    }
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|text| text.chars().all(is_valid_normalized_char)))]
fn normalize_zbalermorna_shorthand_payload(value: char) -> Option<&'static str> {
    match value {
        '\u{eda0}'..='\u{eda9}' | '\u{edb0}'..='\u{edb5}' => normalize_zbalermorna_text(value),
        _ => None,
    }
}

#[requires(matches!(value, 'a' | 'e' | 'i' | 'o' | 'u' | 'y'))]
#[ensures(true)]
fn stressable_uppercase_vowel(value: char, options: &MorphologyOptions) -> char {
    if options.uppercase_marks_stress {
        stress_vowel(value).unwrap_or(value)
    } else {
        value
    }
}

#[requires(true)]
#[ensures(true)]
fn is_latin_apostrophe(value: char) -> bool {
    crate::LATIN_APOSTROPHE_CHARACTERS.contains(&value)
}

#[requires(true)]
#[ensures(true)]
fn is_cyrillic_apostrophe(value: char) -> bool {
    matches!(value, 'һ' | 'Һ')
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn is_cyrillic_period(value: char) -> bool {
    matches!(value, 'ӏ' | 'Ӏ')
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn is_zbalermorna_period(value: char) -> bool {
    matches!(value, '\u{ed89}')
}

#[requires(true)]
#[ensures(ret == (value == '\u{ed8b}'))]
fn is_zbalermorna_attitudinal_shorthand(value: char) -> bool {
    value == '\u{ed8b}'
}

#[requires(true)]
#[ensures(true)]
fn is_combining_stress_mark(value: char) -> bool {
    matches!(value, '\u{0301}' | '\u{0300}')
}

#[requires(true)]
#[ensures(true)]
fn is_zbalermorna_stress_mark(value: char) -> bool {
    matches!(value, '\u{ed98}')
}

#[requires(true)]
#[ensures(true)]
fn is_zbalermorna_ignored_mark(value: char) -> bool {
    matches!(value, '\u{ed8c}' | '\u{ed99}' | '\u{ed9b}')
}

/// Extend the last unit's source range to `source_end`.
///
/// Every letter of the unit that ends where the unit ends moves with it, so
/// the unit stays atomic: a Zbalermorna diphthong keeps its glide, and a
/// shorthand keeps its apostrophe. An implicit apostrophe keeps its empty
/// range.
#[requires(chars.last().is_none_or(|last| last.ends_unit))]
#[ensures(chars.last().is_none_or(|last| last.source_end >= source_end))]
fn extend_last_normalized_unit_end(chars: &mut [NormalizedSourceChar], source_end: usize) {
    let Some(old_end) = chars
        .last()
        .map(|last| last.source_end)
        .filter(|old_end| *old_end < source_end)
    else {
        return;
    };
    let unit_start = chars[..chars.len() - 1]
        .iter()
        .rposition(|source_char| source_char.ends_unit)
        .map_or(0, |index| index + 1);
    for source_char in &mut chars[unit_start..] {
        if source_char.source_start < source_char.source_end && source_char.source_end == old_end {
            *source_char = new!(NormalizedSourceChar {
                source_start: source_char.source_start,
                source_end: source_end,
                source_value: source_char.source_value,
                value: source_char.value,
                ends_unit: source_char.ends_unit,
            });
        }
    }
}

#[requires(true)]
#[ensures(true)]
fn stress_last_normalized_char(chars: &mut [NormalizedSourceChar]) {
    if let Some(last) = chars.last_mut()
        && let Some(stressed) = stress_vowel(last.value)
    {
        *last = new!(NormalizedSourceChar {
            source_start: last.source_start,
            source_end: last.source_end,
            source_value: last.source_value,
            value: stressed,
            ends_unit: last.ends_unit,
        });
    }
}

#[requires(true)]
#[ensures(true)]
fn stress_last_normalized_vowel_char(chars: &mut [NormalizedSourceChar]) {
    if let Some(last) = chars
        .iter_mut()
        .rev()
        .find(|source_char| stress_vowel(source_char.value).is_some())
        && let Some(stressed) = stress_vowel(last.value)
    {
        *last = new!(NormalizedSourceChar {
            source_start: last.source_start,
            source_end: last.source_end,
            source_value: last.source_value,
            value: stressed,
            ends_unit: last.ends_unit,
        });
    }
}

#[requires(true)]
#[ensures(true)]
fn stress_vowel(value: char) -> Option<char> {
    match value {
        'a' | 'á' => Some('á'),
        'e' | 'é' => Some('é'),
        'i' | 'í' => Some('í'),
        'o' | 'ó' => Some('ó'),
        'u' | 'ú' => Some('ú'),
        'y' | 'ý' => Some('ý'),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn is_valid_normalized_char(value: char) -> bool {
    is_vowel(value)
        || is_consonant(value)
        || matches!(value, 'y' | 'ý' | '\'' | ',' | 'ĭ' | 'ŭ' | '0'..='9')
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn text_chars(text: &str) -> Vec<char> {
    text.chars().collect()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn parse_cmavo_form(text: &str) -> Option<String> {
    // A comma marks a syllable. Filter it once, while this list is built.
    // The parser reads the letters only.
    let chars = text
        .chars()
        .filter(|value| *value != ',')
        .collect::<Vec<_>>();
    parse_cmavo_form_chars(&chars)
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|value| !value.is_empty()))]
fn parse_cmavo_form_chars(chars: &[char]) -> Option<String> {
    let cache = MorphologyRecognitionCache::new(chars);
    cmavo_tail::form(&cache, 0, chars.len(), chars.len()).map(|witness| witness.render())
}

#[requires(index <= limit && limit <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|(_, nucleus)| nucleus == index + 1 && nucleus < limit))]
fn cmavo_span_glide_end(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    limit: usize,
) -> Option<(char, usize)> {
    let chars = nuclei.chars;
    // The glide check sees only the cmavo span. A vowel past `limit` is lookahead.
    if index >= limit {
        return None;
    }
    let glide = match chars[index] {
        'i' | 'í' | 'ĭ' => 'ĭ',
        'u' | 'ú' | 'ŭ' => 'ŭ',
        _ => return None,
    };
    let nucleus = index + 1;
    if nucleus >= limit || !nuclei.starts_within(nucleus, limit) {
        return None;
    }
    Some((glide, nucleus))
}

#[requires(start <= span_end && span_end <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|nucleus| nucleus == start + 1 && nucleus <= span_end))]
fn cmavo_consonant_nucleus(
    nuclei: NucleusLookahead<'_>,
    start: usize,
    span_end: usize,
) -> Option<usize> {
    let chars = nuclei.chars;
    // One consonant. `!cluster` already rejects two consonants and three consonants.
    if start >= span_end || !is_consonant(chars[start]) {
        return None;
    }
    let nucleus = start + 1;
    if nucleus < span_end
        && (is_consonant(chars[nucleus])
            || cmavo_span_glide_end(nuclei, nucleus, span_end).is_some())
    {
        return None;
    }
    Some(nucleus)
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[bityzba::expensive_requires(cache.nuclei().is_comma_free(start, lookahead_end))]
#[ensures(true)]
fn parse_cmavo_form_span_into(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
    lookahead_end: usize,
    output: &mut Option<&mut String>,
) -> Option<()> {
    let nuclei = cache.nuclei();
    let chars = cache.chars();
    // The caller strips commas before this call. This parser reads letters only.
    if start >= end {
        return None;
    }
    let span = &chars[start..end];
    // `y+` and a single digit stay whole-span matches. The cluster rule
    // belongs to the nucleus alternative only.
    // `y+` consumes every following y. The caller already removed commas.
    if nuclei.reference_all_y(start, end) {
        if end < lookahead_end && is_y(chars[end]) {
            return None;
        }
        append_cmavo_chars(output, span);
        return Some(());
    }
    if span.len() == 1 && span[0].is_ascii_digit() {
        append_cmavo_str(output, digit_to_cmavo(span[0])?);
        return Some(());
    }
    parse_cmavo_form_main_span_into(nuclei, start, end, lookahead_end, output)
}

#[requires(true)]
#[ensures(true)]
fn append_cmavo_chars(output: &mut Option<&mut String>, chars: &[char]) {
    if let Some(text) = output.as_mut() {
        count_recognition_work!(Emission, Emit, chars.len() as u64);
        text.extend(chars.iter().copied());
    }
}

#[requires(true)]
#[ensures(true)]
fn append_cmavo_str(output: &mut Option<&mut String>, value: &str) {
    if let Some(text) = output.as_mut() {
        count_recognition_work!(Emission, Emit, value.len() as u64);
        text.push_str(value);
    }
}

#[requires(true)]
#[ensures(true)]
fn append_cmavo_char(output: &mut Option<&mut String>, value: char) {
    if let Some(text) = output.as_mut() {
        count_recognition_work!(Emission, Emit);
        text.push(value);
    }
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(true)]
fn parse_cmavo_form_main_span_into(
    nuclei: NucleusLookahead<'_>,
    start: usize,
    end: usize,
    lookahead_end: usize,
    output: &mut Option<&mut String>,
) -> Option<()> {
    let chars = nuclei.chars;
    // cmavo_form <- !h !cluster onset (nucleus h)* (!stressed nucleus / nucleus !cluster)
    // The buffer has no comma. `!cluster` already rejects two consonants.
    if start >= end
        || chars[start] == '\''
        || consonant_cluster_follows(chars, start, lookahead_end)
    {
        return None;
    }
    if let Some((glide, nucleus)) = cmavo_span_glide_end(nuclei, start, end) {
        return with_cmavo_output_rollback(output, |output| {
            append_cmavo_char(output, glide);
            parse_cmavo_form_tail_span_into(nuclei, nucleus, end, lookahead_end, output)
        });
    }
    if is_consonant(chars[start]) {
        let nucleus = cmavo_consonant_nucleus(nuclei, start, end)?;
        return with_cmavo_output_rollback(output, |output| {
            append_cmavo_char(output, chars[start]);
            parse_cmavo_form_tail_span_into(nuclei, nucleus, end, lookahead_end, output)
        });
    }
    parse_cmavo_form_tail_span_into(nuclei, start, end, lookahead_end, output)
}

#[requires(index <= cmavo_end && cmavo_end <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(true)]
fn parse_cmavo_form_tail_span_into(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    cmavo_end: usize,
    lookahead_end: usize,
    output: &mut Option<&mut String>,
) -> Option<()> {
    count_recognition_work!(CmavoTail, Evaluate);
    let chars = nuclei.chars;
    // The nucleus productions read through `lookahead_end`. Cutting the buffer
    // at `cmavo_end` would hide a following vowel, and `!nucleus` would succeed
    // on a letter that is still inside a diphthong.
    if let Some((semivowel, after_nucleus)) = nuclei.diphthong_end(index, lookahead_end)
        && after_nucleus <= cmavo_end
    {
        if after_nucleus == cmavo_end {
            if last_cmavo_nucleus_is_allowed(chars, index, after_nucleus, lookahead_end) {
                append_cmavo_diphthong_nucleus(output, chars, index, after_nucleus, semivowel);
                return Some(());
            }
        } else if chars.get(after_nucleus) == Some(&'\'')
            && with_cmavo_output_rollback(output, |output| {
                append_cmavo_diphthong_nucleus(output, chars, index, after_nucleus, semivowel);
                append_cmavo_char(output, '\'');
                parse_cmavo_form_tail_span_into(
                    nuclei,
                    after_nucleus + 1,
                    cmavo_end,
                    lookahead_end,
                    output,
                )
            })
            .is_some()
        {
            return Some(());
        }
    }
    if let Some(after_nucleus) = nuclei.single_end(index, lookahead_end)
        && after_nucleus <= cmavo_end
    {
        let value = chars[index];
        if after_nucleus == cmavo_end {
            if last_cmavo_nucleus_is_allowed(chars, index, after_nucleus, lookahead_end) {
                append_cmavo_single_nucleus(output, value);
                return Some(());
            }
        } else if chars.get(after_nucleus) == Some(&'\'')
            && with_cmavo_output_rollback(output, |output| {
                append_cmavo_single_nucleus(output, value);
                append_cmavo_char(output, '\'');
                parse_cmavo_form_tail_span_into(
                    nuclei,
                    after_nucleus + 1,
                    cmavo_end,
                    lookahead_end,
                    output,
                )
            })
            .is_some()
        {
            return Some(());
        }
    }
    None
}

#[requires(nucleus_start < nucleus_end && nucleus_end <= lookahead_end && lookahead_end <= chars.len())]
#[ensures(true)]
fn last_cmavo_nucleus_is_allowed(
    chars: &[char],
    nucleus_start: usize,
    nucleus_end: usize,
    lookahead_end: usize,
) -> bool {
    // (!stressed nucleus / nucleus !cluster)
    // `stressed` is a marked nucleus. Implicit stress is a different rule.
    // `syllable_has_explicit_stress` reads every vowel of this nucleus.
    // A mark on the second vowel of `kaí` makes that nucleus stressed.
    // Camxes reads only the first vowel of the diphthong.
    if !syllable_has_explicit_stress(chars, nucleus_start, nucleus_end) {
        return true;
    }
    !consonant_cluster_follows(chars, nucleus_end, lookahead_end)
}

#[requires(nucleus_start < nucleus_end && nucleus_end <= chars.len())]
#[ensures(true)]
fn append_cmavo_diphthong_nucleus(
    output: &mut Option<&mut String>,
    chars: &[char],
    nucleus_start: usize,
    nucleus_end: usize,
    semivowel: char,
) {
    // The acute sits on the first vowel. A mark on the off-glide moves there.
    let first = normalize_vowel(chars[nucleus_start]);
    let first = if syllable_has_explicit_stress(chars, nucleus_start, nucleus_end) {
        acute_vowel(first)
    } else {
        first
    };
    append_cmavo_char(output, first);
    append_cmavo_char(output, semivowel);
}

#[requires(true)]
#[ensures(true)]
fn append_cmavo_single_nucleus(output: &mut Option<&mut String>, value: char) {
    let nucleus = if is_y(value) {
        value
    } else {
        normalize_vowel(value)
    };
    append_cmavo_char(output, nucleus);
}

#[requires(true)]
#[ensures(true)]
fn with_cmavo_output_rollback(
    output: &mut Option<&mut String>,
    parse: impl FnOnce(&mut Option<&mut String>) -> Option<()>,
) -> Option<()> {
    let original_len = output.as_ref().map(|text| text.len());
    if parse(output).is_some() {
        return Some(());
    }
    if let Some(original_len) = original_len
        && let Some(text) = output.as_mut()
    {
        text.truncate(original_len);
    }
    None
}

#[requires(start <= chars.len())]
#[ensures(ret >= start && ret <= chars.len())]
fn max_initial_end(chars: &[char], start: usize) -> usize {
    chars.len().min(start + 3)
}

#[requires(start <= nuclei.chars.len())]
#[requires(ends.iter().all(|end| *end <= nuclei.chars.len()))]
#[ensures(ends.iter().all(|end| *end <= nuclei.chars.len()))]
fn append_parse_onset_ends(nuclei: NucleusLookahead<'_>, start: usize, ends: &mut Vec<usize>) {
    let chars = nuclei.chars;
    if let Some(end) = parse_glide_end(nuclei, start) {
        ends.push(end);
    }
    for end in (start..=max_initial_end(chars, start)).rev() {
        if parse_initial_end(nuclei, start, end).is_some() {
            ends.push(end);
        }
    }
}

#[requires(start <= nuclei.chars.len())]
#[requires(target_end <= nuclei.chars.len())]
#[ensures(true)]
fn has_parse_onset_end(nuclei: NucleusLookahead<'_>, start: usize, target_end: usize) -> bool {
    let chars = nuclei.chars;
    if parse_glide_end(nuclei, start) == Some(target_end) {
        return true;
    }
    target_end >= start
        && target_end <= max_initial_end(chars, start)
        && parse_initial_end(nuclei, start, target_end).is_some()
}

#[requires(start <= nuclei.chars.len())]
#[ensures(true)]
fn has_parse_onset(nuclei: NucleusLookahead<'_>, start: usize) -> bool {
    let chars = nuclei.chars;
    parse_glide_end(nuclei, start).is_some()
        || (start..=max_initial_end(chars, start))
            .rev()
            .any(|end| parse_initial_end(nuclei, start, end).is_some())
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|value| value == end))]
fn parse_initial_end(nuclei: NucleusLookahead<'_>, start: usize, end: usize) -> Option<usize> {
    let chars = nuclei.chars;
    if !valid_initial_shape(chars, start, end) {
        return None;
    }
    if end < chars.len() && (is_consonant(chars[end]) || nuclei.glide(end)) {
        return None;
    }
    Some(end)
}

#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
fn valid_initial_shape(chars: &[char], start: usize, end: usize) -> bool {
    match end - start {
        0 => true,
        1 => is_consonant(chars[start]),
        2 => initial_pair_chars(chars[start], chars[start + 1]),
        3 => valid_three_consonant_initial(chars, start),
        _ => false,
    }
}

#[requires(start <= nuclei.chars.len())]
#[requires(ends.iter().all(|end| *end <= nuclei.chars.len()))]
#[ensures(ends.iter().all(|end| *end <= nuclei.chars.len()))]
fn append_parse_nucleus_ends(nuclei: NucleusLookahead<'_>, start: usize, ends: &mut Vec<usize>) {
    if let Some((_, end)) = nuclei.diphthong_end(start, nuclei.chars.len()) {
        ends.push(end);
    }
    if let Some(end) = nuclei.single_end(start, nuclei.chars.len()) {
        ends.push(end);
    }
}

#[requires(start <= nuclei.chars.len())]
#[requires(target_end <= nuclei.chars.len())]
#[ensures(true)]
fn has_parse_nucleus_end(nuclei: NucleusLookahead<'_>, start: usize, target_end: usize) -> bool {
    nuclei
        .diphthong_end(start, nuclei.chars.len())
        .is_some_and(|(_, end)| end == target_end)
        || nuclei.single_end(start, nuclei.chars.len()) == Some(target_end)
}

#[requires(start <= nuclei.chars.len())]
#[requires(limit <= nuclei.chars.len())]
#[ensures(true)]
fn has_parse_nucleus_end_at_or_before(
    nuclei: NucleusLookahead<'_>,
    start: usize,
    limit: usize,
) -> bool {
    nuclei
        .diphthong_end(start, nuclei.chars.len())
        .is_some_and(|(_, end)| end <= limit)
        || nuclei
            .single_end(start, nuclei.chars.len())
            .is_some_and(|end| end <= limit)
}

#[cfg(test)]
#[requires(start <= chars.len())]
#[ensures(ret.is_none_or(|(_, end)| end > start && end <= chars.len()))]
pub(crate) fn parse_diphthong_end(chars: &[char], start: usize) -> Option<(char, usize)> {
    let (semivowel, end) = raw_diphthong_end(chars, start)?;
    if next_non_comma_index(chars, end)
        .is_some_and(|next| matches_diphthong_semivowel(chars[next], semivowel))
    {
        return None;
    }
    if nucleus::reference_starts(chars, end) {
        return None;
    }
    Some((semivowel, end))
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn matches_diphthong_semivowel(value: char, semivowel: char) -> bool {
    match semivowel {
        'ĭ' => matches!(value, 'i' | 'í' | 'ĭ'),
        'ŭ' => matches!(value, 'u' | 'ú' | 'ŭ'),
        _ => false,
    }
}

#[cfg(test)]
#[requires(start <= chars.len())]
#[ensures(ret.is_none_or(|end| end == start + 1))]
pub(crate) fn parse_single_vowel_end(chars: &[char], start: usize) -> Option<usize> {
    let end = start + 1;
    (single_vowel(*chars.get(start)?) && !nucleus::reference_starts(chars, end)).then_some(end)
}

#[cfg(test)]
#[requires(start <= chars.len())]
#[ensures(ret.is_none_or(|(_, end)| end > start && end <= chars.len()))]
pub(crate) fn parse_explicit_stress_nucleus_end(
    chars: &[char],
    start: usize,
) -> Option<(bool, usize)> {
    if let Some((_, end)) = parse_diphthong_end(chars, start) {
        return Some((true, end));
    }
    let value = *chars.get(start)?;
    parse_single_vowel_end(chars, start).map(|end| (!is_y(value), end))
}

#[requires(start <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|end| end > start && end <= nuclei.chars.len()))]
fn parse_glide_end(nuclei: NucleusLookahead<'_>, start: usize) -> Option<usize> {
    nuclei.glide(start).then_some(start + 1)
}

#[requires(start <= chars.len())]
#[ensures(true)]
pub(crate) fn starts_with_nucleus(chars: &[char], start: usize) -> bool {
    // The second letter of a diphthong can only form a single vowel.
    // If the pair passes the repeated-semivowel test, either the diphthong
    // or the first single vowel succeeds, regardless of the nucleus after it.
    let mut letters = chars[start..].iter().copied().filter(|&value| value != ',');
    let Some(first) = letters.next().filter(|&value| single_vowel(value)) else {
        return false;
    };
    let mut current = Some(first);
    let mut next = letters.next();
    let mut after_next = letters.next();
    let mut invert = false;
    while let Some(value) = current {
        nucleus::count_forward_work!();
        if !single_vowel(value) {
            break;
        }
        if accepted_diphthong_pair(value, next, after_next) {
            return !invert;
        }
        invert = !invert;
        current = next;
        next = after_next;
        after_next = letters.next();
    }
    invert
}

#[requires(limit <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|end| end == start + 1 && end <= limit))]
fn vowel_production_end(nuclei: NucleusLookahead<'_>, start: usize, limit: usize) -> Option<usize> {
    let chars = nuclei.chars;
    // vowel <- (a / e / i / o / u) !nucleus
    // `limit` is the candidate bound. The check reads through that bound.
    // It does not stop at a shorter proposed rafsi end.
    if start >= limit || !is_vowel(chars[start]) {
        return None;
    }
    let end = start + 1;
    if nuclei.starts_within(end, limit) {
        return None;
    }
    Some(end)
}

#[requires(limit <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|end| end > start && end <= limit))]
fn diphthong_production_end(
    nuclei: NucleusLookahead<'_>,
    start: usize,
    limit: usize,
) -> Option<usize> {
    // diphthong <- (a i !i / a u !u / e i !i / o i !i) !nucleus
    // The same candidate bound keeps a following nucleus visible.
    if start >= limit {
        return None;
    }
    nuclei.diphthong_end(start, limit).map(|(_, end)| end)
}

#[requires(lookahead_end <= chars.len())]
#[ensures(true)]
fn consonant_cluster_follows(chars: &[char], index: usize, lookahead_end: usize) -> bool {
    // cluster <- consonant consonant+.
    // Each consonant starts with comma*. A comma does not end the cluster.
    // A pause ends the lookahead: a space, a period, or the end of the input.
    let Some(first) = consonant_index_within(chars, index, lookahead_end) else {
        return false;
    };
    consonant_index_within(chars, first + 1, lookahead_end).is_some()
}

#[requires(lookahead_end <= chars.len())]
#[ensures(ret.is_none_or(|found| found >= index && found < lookahead_end))]
fn consonant_index_within(chars: &[char], index: usize, lookahead_end: usize) -> Option<usize> {
    // `next_non_comma_index` reads the whole buffer. The lookahead end still bounds the cluster.
    let found = next_non_comma_index(chars, index)?;
    if found >= lookahead_end {
        return None;
    }
    let value = chars[found];
    if is_separator(value) || !is_consonant(value) {
        None
    } else {
        Some(found)
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn is_cmevla_chars(chars: &[char]) -> bool {
    chars.last().is_some_and(|last| is_consonant(*last))
        && chars.first().is_some_and(|first| *first != '\'')
        && !blocks_word_shape(NucleusIndex::new(chars).read())
        && chars.iter().all(|value| {
            is_consonant(*value)
                || is_vowel(*value)
                || matches!(*value, 'ĭ' | 'ŭ')
                || matches!(*value, 'y' | 'ý' | '\'' | ',' | '0'..='9')
        })
}

#[requires(true)]
#[ensures(true)]
fn blocks_word_shape(nuclei: NucleusLookahead<'_>) -> bool {
    count_recognition_work!(WordShape, Evaluate);
    let chars = nuclei.chars;
    invalid_apostrophe_range(nuclei).is_some()
        || digit_followed_by_nucleus_range(nuclei).is_some()
        || has_geminated_consonant(chars)
        || y_hiatus_range(nuclei).is_some()
        || vowel_hiatus_range(nuclei).is_some()
        || has_voicing_mismatch(chars)
        || has_forbidden_consonant_triple(chars)
        || has_forbidden_consonant_pair(chars)
}

#[requires(true)]
#[ensures(true)]
fn has_voicing_mismatch(chars: &[char]) -> bool {
    voicing_mismatch_range(chars).is_some()
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= nuclei.chars.len()))]
fn invalid_apostrophe_range(nuclei: NucleusLookahead<'_>) -> Option<Range<usize>> {
    let chars = nuclei.chars;
    chars.iter().enumerate().find_map(|(index, value)| {
        count_recognition_work!(WordShape, Read);
        if *value != '\'' {
            return None;
        }
        // A comma before the next vowel is a syllable mark. It does not break the apostrophe.
        let preceded = nuclei
            .previous(index)
            .is_some_and(|previous| can_precede_apostrophe(chars[previous]));
        let followed = nuclei.starts(index + 1);
        (!preceded || !followed).then_some(index..index + 1)
    })
}

#[requires(true)]
#[ensures(true)]
fn can_precede_apostrophe(value: char) -> bool {
    is_vowel(value) || is_y(value) || matches!(value, 'ĭ' | 'ŭ')
}

#[requires(true)]
#[ensures(true)]
fn has_geminated_consonant(chars: &[char]) -> bool {
    geminated_consonant_range(chars).is_some()
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= chars.len()))]
fn geminated_consonant_range(chars: &[char]) -> Option<Range<usize>> {
    chars.iter().enumerate().find_map(|(index, value)| {
        count_recognition_work!(WordShape, Read);
        if !is_consonant(*value) {
            return None;
        }
        let next = next_non_comma_index(chars, index + 1)?;
        (chars[next] == *value).then_some(index..next + 1)
    })
}

#[requires(true)]
#[ensures(true)]
fn has_forbidden_consonant_triple(chars: &[char]) -> bool {
    forbidden_consonant_triple_range(chars).is_some()
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= chars.len()))]
fn forbidden_consonant_triple_range(chars: &[char]) -> Option<Range<usize>> {
    let mut first: Option<(usize, char)> = None;
    let mut second: Option<(usize, char)> = None;
    for (index, value) in chars.iter().copied().enumerate() {
        count_recognition_work!(WordShape, Read);
        // A comma is not a consonant. It does not split a forbidden triple.
        if value == ',' {
            continue;
        }
        if !is_consonant(value) {
            first = None;
            second = None;
            continue;
        }
        if let (Some((first_index, first_value)), Some((_, second_value))) = (first, second)
            && matches!(
                (first_value, second_value, value),
                ('n', 'd', 'j' | 'z') | ('n', 't', 'c' | 's')
            )
        {
            return Some(first_index..index + 1);
        }
        first = second;
        second = Some((index, value));
    }
    None
}

#[requires(true)]
#[ensures(true)]
fn has_forbidden_consonant_pair(chars: &[char]) -> bool {
    forbidden_consonant_pair_range(chars).is_some()
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= chars.len()))]
fn forbidden_consonant_pair_range(chars: &[char]) -> Option<Range<usize>> {
    chars.iter().enumerate().find_map(|(index, value)| {
        count_recognition_work!(WordShape, Read);
        if !is_consonant(*value) {
            return None;
        }
        let next = next_non_comma_index(chars, index + 1)?;
        (is_consonant(chars[next])
            && !mz_pair(*value, chars[next])
            && !permissible_consonant_pair(*value, chars[next]))
        .then_some(index..next + 1)
    })
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= chars.len()))]
fn mz_pair_range(chars: &[char]) -> Option<Range<usize>> {
    chars.iter().enumerate().find_map(|(index, value)| {
        count_recognition_work!(WordShape, Read);
        if !is_consonant(*value) {
            return None;
        }
        let next = next_non_comma_index(chars, index + 1)?;
        mz_pair(*value, chars[next]).then_some(index..next + 1)
    })
}

#[requires(true)]
#[ensures(ret == (first == 'm' && second == 'z'))]
fn mz_pair(first: char, second: char) -> bool {
    first == 'm' && second == 'z'
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= nuclei.chars.len()))]
fn digit_followed_by_nucleus_range(nuclei: NucleusLookahead<'_>) -> Option<Range<usize>> {
    let chars = nuclei.chars;
    chars.iter().enumerate().find_map(|(index, value)| {
        count_recognition_work!(WordShape, Read);
        if !value.is_ascii_digit() {
            return None;
        }
        let next = nuclei.next(index + 1)?;
        nuclei
            .starts(next)
            .then_some(index..nucleus_end_for_span(nuclei, next))
    })
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= nuclei.chars.len()))]
fn y_hiatus_range(nuclei: NucleusLookahead<'_>) -> Option<Range<usize>> {
    let chars = nuclei.chars;
    chars.iter().enumerate().find_map(|(index, value)| {
        count_recognition_work!(WordShape, Read);
        if !is_y(*value) {
            return None;
        }
        let next = nuclei.next(index + 1)?;
        (!is_y(chars[next]) && nuclei.starts(next))
            .then_some(index..nucleus_end_for_span(nuclei, next))
    })
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn is_vowel(value: char) -> bool {
    base_vowel(value).is_some()
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn base_vowel(value: char) -> Option<char> {
    match value {
        'a' | 'á' => Some('a'),
        'e' | 'é' => Some('e'),
        'i' | 'í' => Some('i'),
        'o' | 'ó' => Some('o'),
        'u' | 'ú' => Some('u'),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn normalize_vowel(value: char) -> char {
    match value {
        'á' => 'á',
        'é' => 'é',
        'í' => 'í',
        'ó' => 'ó',
        'ú' => 'ú',
        'ĭ' => 'i',
        'ŭ' => 'u',
        _ => base_vowel(value).unwrap_or(value),
    }
}

#[requires(true)]
#[ensures(true)]
fn is_consonant(value: char) -> bool {
    matches!(
        value,
        'b' | 'c'
            | 'd'
            | 'f'
            | 'g'
            | 'j'
            | 'k'
            | 'l'
            | 'm'
            | 'n'
            | 'p'
            | 'r'
            | 's'
            | 't'
            | 'v'
            | 'x'
            | 'z'
    )
}

#[cfg(test)]
#[requires(index <= chars.len())]
#[ensures(true)]
fn is_diphthong_semivowel(chars: &[char], index: usize, semivowel: char) -> bool {
    let Some((_, previous)) = previous_non_comma(chars, index) else {
        return false;
    };
    if starts_with_nucleus(chars, index + 1) {
        return false;
    }
    matches!(
        (base_vowel(previous), semivowel),
        (Some('a'), 'i') | (Some('e'), 'i') | (Some('o'), 'i') | (Some('a'), 'u')
    )
}

#[requires(true)]
#[ensures(true)]
fn can_be_glide(value: char) -> bool {
    matches!(value, 'i' | 'í' | 'ĭ' | 'u' | 'ú' | 'ŭ')
}

#[cfg(test)]
#[requires(index <= chars.len())]
#[ensures(ret.as_ref().is_none_or(|(found, _)| *found < index))]
fn previous_non_comma(chars: &[char], index: usize) -> Option<(usize, char)> {
    let mut cursor = index;
    while cursor > 0 {
        cursor -= 1;
        let value = chars[cursor];
        if value != ',' {
            return Some((cursor, value));
        }
    }
    None
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= nuclei.chars.len()))]
fn cgv_range(nuclei: NucleusLookahead<'_>) -> Option<Range<usize>> {
    let chars = nuclei.chars;
    for index in 0..chars.len() {
        count_recognition_work!(WordShape, Read);
        if !nuclei.glide(index) {
            continue;
        }
        if let Some(previous) = nuclei.previous(index)
            && is_consonant(chars[previous])
        {
            return Some(previous..glide_end_for_span(nuclei, index));
        }
    }
    None
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= chars.len()))]
fn digit_apostrophe_range(chars: &[char]) -> Option<Range<usize>> {
    chars.iter().enumerate().find_map(|(index, value)| {
        count_recognition_work!(WordShape, Read);
        if !value.is_ascii_digit() {
            return None;
        }
        let next = next_non_comma_index(chars, index + 1)?;
        (chars[next] == '\'').then_some(index..next + 1)
    })
}

#[requires(true)]
#[ensures(ret == matches!(value, 'ĭ' | 'Ĭ' | 'ŭ' | 'Ŭ'))]
fn is_latin_breve_source(value: char) -> bool {
    matches!(value, 'ĭ' | 'Ĭ' | 'ŭ' | 'Ŭ')
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= chars.len()))]
fn voicing_mismatch_range(chars: &[char]) -> Option<Range<usize>> {
    chars.iter().enumerate().find_map(|(index, value)| {
        count_recognition_work!(WordShape, Read);
        let first_voicing = obstruent_voicing(*value)?;
        let next = next_non_comma_index(chars, index + 1)?;
        let second_voicing = obstruent_voicing(chars[next])?;
        (first_voicing != second_voicing).then_some(index..next + 1)
    })
}

#[requires(true)]
#[ensures(true)]
fn obstruent_voicing(value: char) -> Option<bool> {
    match value {
        'b' | 'd' | 'g' | 'j' | 'v' | 'z' => Some(true),
        'c' | 'f' | 'k' | 'p' | 's' | 't' | 'x' => Some(false),
        _ => None,
    }
}

#[requires(start < nuclei.chars.len())]
#[ensures(ret > start && ret <= nuclei.chars.len())]
fn nucleus_end_for_span(nuclei: NucleusLookahead<'_>, start: usize) -> usize {
    nuclei
        .diphthong_pair(start, nuclei.chars.len())
        .map(|(_, end)| end)
        .unwrap_or(start + 1)
}

#[requires(start < nuclei.chars.len())]
#[ensures(ret > start && ret <= nuclei.chars.len())]
fn glide_end_for_span(nuclei: NucleusLookahead<'_>, start: usize) -> usize {
    nuclei
        .next(start + 1)
        .filter(|next| nuclei.starts(*next))
        .map(|next| nucleus_end_for_span(nuclei, next))
        .unwrap_or(start + 1)
}

#[requires(true)]
#[ensures(true)]
fn is_gismu_chars(chars: &[char]) -> bool {
    match chars {
        [a, b, c, d, e] => {
            (is_consonant(*a)
                && is_vowel(*b)
                && is_consonant(*c)
                && is_consonant(*d)
                && is_vowel(*e)
                && experimental_permissible_consonant_pair(*c, *d))
                || (initial_pair_chars(*a, *b) && is_vowel(*c) && is_consonant(*d) && is_vowel(*e))
        }
        _ => false,
    }
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(true)]
fn lujvo_from_until_with_cache(
    index: usize,
    end: usize,
    has_initial_rafsi: bool,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }
    let nuclei = cache.nuclei();

    if let Some(result) = cache.lujvo_from(index, end, has_initial_rafsi) {
        return result;
    }
    // This checker only needs a yes or no. The failure record belongs to the
    // part-range analysis that builds the diagnostic.
    let mut ignored_failure = None;
    let result = if index >= end {
        false
    } else if has_initial_rafsi
        && lujvo_core_part_ranges_until(index, end, &mut ignored_failure, cache).is_some()
    {
        true
    } else if !has_initial_rafsi
        && lujvo_core_part_ranges_until(index, end, &mut ignored_failure, cache)
            .is_some_and(|ranges| ranges.len() > 1)
    {
        true
    } else if !has_initial_rafsi && is_lujvo_final_rafsi_alone_until(nuclei, index, end) {
        true
    } else {
        initial_rafsi_ends_until_with_cache(index, end, cache)
            .iter()
            .copied()
            .any(|next| next > index && lujvo_from_until_with_cache(next, end, true, cache))
    };
    cache.record_lujvo_from(index, end, has_initial_rafsi, result);
    result
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.as_ref().is_none_or(|ranges| !ranges.is_empty()))]
#[ensures(ret.as_ref().is_none_or(|ranges| ranges.iter().all(|range| range.start < range.end && range.end <= end)))]
fn fresh_lujvo_part_ranges(
    index: usize,
    end: usize,
    has_initial_rafsi: bool,
    failure: &mut Option<LujvoParseFailure>,
    cache: &MorphologyRecognitionCache,
) -> Option<Vec<LujvoPartRange>> {
    let mut search = LujvoReference {
        failed: HashSet::new(),
        ranges: Vec::new(),
        failure,
    };
    fresh_lujvo_path(index, end, has_initial_rafsi, &mut search, cache).then_some(search.ranges)
}

#[invariant(true)]
struct LujvoReference<'a> {
    failed: HashSet<usize>,
    ranges: Vec<LujvoPartRange>,
    failure: &'a mut Option<LujvoParseFailure>,
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(true)]
fn fresh_lujvo_path(
    index: usize,
    end: usize,
    has_initial_rafsi: bool,
    search: &mut LujvoReference<'_>,
    cache: &MorphologyRecognitionCache,
) -> bool {
    // Failed suffixes can be skipped after their first visit. The failure
    // record keeps the earliest candidate at the farthest reached position.
    if search.failed.contains(&index) {
        return false;
    }
    let nuclei = cache.nuclei();
    if index >= end {
        record_lujvo_failure(search.failure, index, has_initial_rafsi);
        search.failed.insert(index);
        return false;
    }
    if has_initial_rafsi
        && let Some(ranges) = lujvo_core_part_ranges_until(index, end, search.failure, cache)
    {
        search.ranges.extend(ranges);
        return true;
    }
    if !has_initial_rafsi
        && let Some(ranges) = lujvo_core_part_ranges_until(index, end, search.failure, cache)
        && ranges.len() > 1
    {
        search.ranges.extend(ranges);
        return true;
    }
    if !has_initial_rafsi && is_lujvo_final_rafsi_alone_until(nuclei, index, end) {
        search.ranges.push(LujvoPartRange::rafsi(index, end));
        return true;
    }
    for next in initial_rafsi_ends_until_with_cache(index, end, cache)
        .iter()
        .copied()
    {
        if next <= index {
            continue;
        }
        // The rafsi consumed this span and ends on y. No input remains after
        // that y. The lujvo is incomplete. Stress comes from the parser
        // predicate in this span. A stressed initial rafsi needs a short final
        // rafsi. An unstressed initial rafsi can take another initial rafsi or
        // a brivla core. A tail after the y stays on the invalid-lujvo path.
        if next == end && initial_rafsi_reaches_end_on_y(index, end, cache) {
            let expected = if stressed_y_ending_rafsi_in_context(index, end, cache) {
                LujvoParseExpectation::ShortFinalRafsi
            } else {
                LujvoParseExpectation::FinalOrInitialRafsi
            };
            // This branch runs only after a y-ending rafsi production matched.
            merge_lujvo_failure(
                search.failure,
                Some(LujvoParseFailure::with_rafsi(
                    index, end, expected, true, true,
                )),
            );
            continue;
        }
        let previous_len = search.ranges.len();
        search.ranges.extend(
            initial_rafsi_ranges(cache, index, next)
                .expect("a matched initial rafsi has part ranges"),
        );
        let visit = || fresh_lujvo_path(next, end, true, search, cache);
        #[cfg(not(target_arch = "wasm32"))]
        let found = stacker::maybe_grow(64 * 1024, 1024 * 1024, visit);
        #[cfg(target_arch = "wasm32")]
        let found = {
            let mut visit = visit;
            visit()
        };
        if found {
            return true;
        }
        search.ranges.truncate(previous_len);
    }
    record_lujvo_failure(search.failure, index, has_initial_rafsi);
    search.failed.insert(index);
    false
}

#[requires(!ranges.is_empty())]
#[requires(ranges.iter().all(|range| range.start < range.end && range.end <= chars.len()))]
#[ensures(ret.as_ref().is_none_or(|parts| !parts.is_empty()))]
fn lujvo_ranges_to_parts(chars: &[char], ranges: Vec<LujvoPartRange>) -> Option<Vec<LujvoPart>> {
    ranges
        .into_iter()
        .map(|range| match range.kind {
            LujvoPartRangeKind::Rafsi => rafsi_part(chars, range.start, range.end),
            LujvoPartRangeKind::Hyphen => hyphen_part(chars, range.start, range.end),
        })
        .collect()
}

#[requires(start < end && end <= cache.char_count())]
#[ensures(ret.as_ref().is_none_or(|ranges| !ranges.is_empty()))]
#[ensures(ret.as_ref().is_none_or(|ranges| ranges.iter().all(|range| range.start < range.end && range.end <= end)))]
fn initial_rafsi_ranges(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
) -> Option<Vec<LujvoPartRange>> {
    let nuclei = cache.nuclei();
    if let Some(hyphen_start) = cache.ranges().first_hyphen(start + 1, end) {
        return Some(vec![
            LujvoPartRange::rafsi(start, hyphen_start),
            LujvoPartRange::hyphen(hyphen_start, end),
        ]);
    }
    if let Some(hyphen_start) = cvv_rafsi_hyphen_start_for_initial_end(nuclei, start, end) {
        return Some(vec![
            LujvoPartRange::rafsi(start, hyphen_start),
            LujvoPartRange::hyphen(hyphen_start, end),
        ]);
    }
    Some(vec![LujvoPartRange::rafsi(start, end)])
}

#[requires(index < chars.len())]
#[ensures(true)]
fn is_rafsi_hyphen_start(chars: &[char], index: usize) -> bool {
    chars.get(index).is_some_and(|value| is_y(*value))
        || (chars.get(index) == Some(&'\'')
            && chars.get(index + 1).is_some_and(|value| is_y(*value)))
}

#[requires(start < end && end <= chars.len())]
#[ensures(true)]
fn rafsi_part(chars: &[char], start: usize, end: usize) -> Option<LujvoPart> {
    phonemes_part(chars, start, end).map(LujvoPart::rafsi)
}

#[requires(start < end && end <= chars.len())]
#[ensures(true)]
fn hyphen_part(chars: &[char], start: usize, end: usize) -> Option<LujvoPart> {
    phonemes_part(chars, start, end).map(LujvoPart::hyphen)
}

#[requires(start < end && end <= chars.len())]
#[ensures(ret.as_ref().is_none_or(|phonemes| !phonemes.as_str().is_empty()))]
fn phonemes_part(chars: &[char], start: usize, end: usize) -> Option<Phonemes> {
    Phonemes::from_canonical(chars[start..end].iter().collect()).ok()
}

#[cfg(test)]
#[requires(index <= chars.len())]
#[ensures(true)]
fn starts_with_cvcy_lujvo_chars(chars: &[char], index: usize) -> bool {
    let cache = MorphologyRecognitionCache::new(chars);
    starts_with_cvcy_lujvo_chars_with_cache(index, chars.len(), &cache)
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(true)]
pub(crate) fn starts_with_cvcy_lujvo_chars_with_cache(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    // CVCy_lujvo <- CVC_rafsi y h? initial_rafsi* brivla_core
    //             / stressed_CVC_rafsi y short_final_rafsi
    // The first rafsi needs an unstressed vowel. A stressed vowel takes the
    // second alternative, and that tail is only a short final. CV'V is not one.
    // Stress uses the predicates for this span. An accent mark alone does not.
    cvcy_lujvo_from_unstressed_cvc(index, end, cache)
        || cvcy_lujvo_from_stressed_cvc(index, end, cache)
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(true)]
fn cvcy_lujvo_from_unstressed_cvc(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    // CVC_rafsi <- consonant unstressed_vowel consonant
    let Some(base_end) = cvc_rafsi_end(nuclei, index) else {
        return false;
    };
    if base_end >= end || !chars.get(base_end).is_some_and(|value| is_y(*value)) {
        return false;
    }
    if !y_less_rafsi_is_unstressed_in_context(index, base_end, end, cache) {
        return false;
    }
    // `h?` stays inside this span. The apostrophe counts only when a nucleus follows.
    let after_y = optional_rafsi_h_end(nuclei, base_end + 1, end);
    // The whole tail can be one lujvo. It can also be initial_rafsi* brivla_core
    // ending before this candidate. Stress and lookahead keep `end`.
    after_y < end
        && (lujvo_from_until_with_cache(after_y, end, true, cache)
            || cvcy_initial_rafsi_star_core_before_end(after_y, end, cache))
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(true)]
fn cvcy_lujvo_from_stressed_cvc(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    // stressed_CVC_rafsi y short_final_rafsi
    // This alternative has no h. The short final can end before this span.
    // `post_word` then reads the next word. `klama` is `kla` plus `ma`.
    let Some(base_end) = stressed_cvc_rafsi_end_in_context(index, end, cache) else {
        return false;
    };
    let after_y = base_end + 1;
    if base_end >= end
        || after_y >= end
        || !chars.get(base_end).is_some_and(|value| is_y(*value))
        || chars[after_y] == '\''
    {
        return false;
    }
    let short_end = after_y + 3;
    short_end <= end
        && is_unaccented_short_final_rafsi_slice(nuclei, after_y, short_end)
        && prefix_post_word_slice_with_cache(short_end, end, cache)
}

#[requires(index <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
// The reference check is main's inlined stack walk; the table access goes
// through `storage()` because this branch keeps the cache opaque.
#[bityzba::expensive_ensures(cache.storage().cvcy_core_before.check_once(cache, recognition_cache::LookaheadPoint::new(index, context_end), ||
    ret == (|| {
        // Walk the reference alternatives with a local stack. The result only
        // asks whether any path succeeds, so a repeated position adds no answer.
        let mut visited = std::collections::HashSet::new();
        let mut pending = vec![index];
        while let Some(at) = pending.pop() {
            if cache.is_cancelled() {
                return false;
            }
            if at == context_end || !visited.insert(at) {
                continue;
            }
            if cvcy_brivla_core_before_end(at, context_end, cache) {
                return true;
            }
            let ends = initial_rafsi_ends_until_with_cache(at, context_end, cache);
            pending.extend(
                ends.iter()
                    .rev()
                    .copied()
                    .filter(|&end| at < end && end < context_end),
            );
        }
        false
    })()
))]
fn cvcy_initial_rafsi_star_core_before_end(
    index: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    // initial_rafsi* brivla_core, with the core ending before `context_end`.
    // `context_end` stays the stress pause and the lookahead. A shorter core
    // end is not a pause.
    let root = recognition_cache::LookaheadPoint::new(index, context_end);
    let result = cache.storage().cvcy_core_before.evaluate(
        root,
        || cache.is_cancelled(),
        |point| {
            count_recognition_work!(CvcyCore, Evaluate);
            cache.note_context(point.at.0, point.lookahead_end.0, point.lookahead_end.0);
        },
        |point| {
            let at = point.at.0;
            let limit = point.lookahead_end.0;
            if at == limit {
                recognition_eval::Step::Complete(false)
            } else if cvcy_brivla_core_before_end(at, limit, cache) {
                recognition_eval::Step::Complete(true)
            } else {
                cvcy_next_alternative(
                    point,
                    new!(CvcyAlternatives {
                        ends: initial_rafsi_ends_until_with_cache(at, limit, cache),
                        cursor: 0,
                    }),
                )
            }
        },
        |point, remaining, accepted| {
            if accepted {
                recognition_eval::Step::Complete(true)
            } else {
                cvcy_next_alternative(point, remaining)
            }
        },
    );
    cache.sync_accounted();
    result.unwrap_or(false)
}

#[invariant(*cursor <= ends.len())]
struct CvcyAlternatives {
    ends: Rc<[usize]>,
    cursor: usize,
}

#[requires(true)]
#[ensures(true)]
fn cvcy_next_alternative(
    point: recognition_cache::LookaheadPoint,
    mut remaining: CvcyAlternatives,
) -> recognition_eval::Step<recognition_cache::LookaheadPoint, bool, CvcyAlternatives> {
    while let Some(&next) = remaining.ends.get(remaining.cursor) {
        let cursor = remaining.cursor + 1;
        remaining = remaining.with_data(data! { cursor: cursor });
        count_recognition_work!(CvcyCore, VisitCandidate);
        if point.at.0 < next && next < point.lookahead_end.0 {
            return recognition_eval::Step::Read {
                child: recognition_cache::LookaheadPoint::new(next, point.lookahead_end.0),
                continuation: remaining,
            };
        }
    }
    recognition_eval::Step::Complete(false)
}

#[requires(index <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn cvcy_brivla_core_before_end(
    index: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    // brivla_core <- fuhivla / gismu / CVV_final_rafsi
    //              / stressed_initial_rafsi short_final_rafsi
    cvcy_gismu_core_before_end(index, context_end, cache)
        || cvcy_cvv_core_before_end(index, context_end, cache)
        || cvcy_stressed_initial_short_final_before_end(index, context_end, cache)
        || cvcy_fuhivla_core_before_end(index, context_end, cache)
}

#[requires(index <= context_end && context_end <= cache.char_count())]
#[bityzba::expensive_requires(cache.nuclei().is_comma_free(index, cache.char_count()))]
#[ensures(true)]
#[bityzba::expensive_ensures(reference_checks::compare(|| { let fresh = fresh_cvcy_fuhivla_core_before_end(index, context_end, cache); cache.is_cancelled_uninstrumented() || ret == fresh }), "the stress window keeps every passing end (K0, K, K2)")]
fn cvcy_fuhivla_core_before_end(
    index: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    // fuhivla <- fuhivla_head stressed_syllable consonantal_syllable* final_syllable
    // The shape checker reads stress to its own end. An early core therefore
    // needs an explicit mark on the penultimate nucleus. Implicit stress from
    // that shorter end does not count. `context_end` still bounds post_word.
    if !cache.ranges().has_stress(index, context_end) {
        return false;
    }
    cache
        .penultimate_stress_ends(index)
        .as_slice()
        .iter()
        .copied()
        .filter(|&core_end| core_end < context_end)
        .any(|core_end| {
            cache.is_later_stressable_end(index, core_end)
                && !crate::grammar::boundary_repeats_diphthong_semivowel_chars(
                    &chars[index..core_end],
                    &chars[core_end..context_end],
                )
                && is_fuhivla_shape_slice_with_cache(index, core_end, cache)
                && prefix_post_word_slice_with_cache(core_end, context_end, cache)
        })
}

/// The walk over every stressable end that `cvcy_fuhivla_core_before_end`
/// replaces. Its contract compares the two.
#[requires(index <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn fresh_cvcy_fuhivla_core_before_end(
    index: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    let prefix_stress = ExplicitStressPrefixes::new(&chars[index..context_end]);
    if !prefix_stress.has_marks() {
        return false;
    }
    cache
        .stressable_nucleus_ends(index, context_end)
        .skip(1)
        .any(|core_end| {
            let prefix = &chars[index..core_end];
            prefix_stress.at(prefix.len()) == ExplicitStress::Penultimate
                && !crate::grammar::boundary_repeats_diphthong_semivowel_chars(
                    prefix,
                    &chars[core_end..context_end],
                )
                && is_fuhivla_shape_slice_with_cache(index, core_end, cache)
                && prefix_post_word_slice_with_cache(core_end, context_end, cache)
        })
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(ret.iter().all(|nucleus_end| *nucleus_end > start && *nucleus_end < end))]
fn fresh_cvcy_stressable_nucleus_ends(
    nuclei: NucleusLookahead<'_>,
    start: usize,
    end: usize,
) -> Vec<usize> {
    let chars = nuclei.chars;
    let mut nucleus_ends = Vec::new();
    let mut index = start;
    while index < end {
        if let Some((_, nucleus_end)) = nuclei.diphthong_end(index, chars.len()) {
            if nucleus_end < end {
                nucleus_ends.push(nucleus_end);
            }
            index = nucleus_end;
        } else {
            if index + 1 < end
                && !is_y(chars[index])
                && nuclei.single_end(index, chars.len()).is_some()
            {
                nucleus_ends.push(index + 1);
            }
            index += 1;
        }
    }
    nucleus_ends
}

#[requires(index <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn cvcy_gismu_core_before_end(
    index: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    // gismu <- (initial_pair stressed_vowel / consonant stressed_vowel consonant)
    //          &final_syllable consonant vowel &post_word
    // The shape is `is_gismu_slice`. Both shapes put the final syllable at
    // the last two letters. `stressed_vowel` uses this candidate.
    // `final_syllable` uses `!stressed`, an explicit mark, not implicit stress
    // from the next word.
    let core_end = index + 5;
    if core_end >= context_end || !is_gismu_slice(chars, index, core_end) {
        return false;
    }
    let final_start = index + 3;
    syllable_is_stressed_in_context(cache, index, final_start, context_end)
        && syllables::final_syllable(cache, final_start, core_end)
        && prefix_post_word_slice_with_cache(core_end, context_end, cache)
}

#[requires(index <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn cvcy_cvv_core_before_end(
    index: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    // CVV_final_rafsi <- consonant stressed_vowel h &final_syllable vowel &post_word
    let core_end = index + 4;
    core_end < context_end
        && is_consonant(chars[index])
        && vowel_production_end(nuclei, index + 1, context_end) == Some(index + 2)
        && chars[index + 2] == '\''
        && vowel_production_end(nuclei, index + 3, context_end) == Some(index + 4)
        && vowel_is_stressed_in_context(index + 1, context_end, cache)
        && syllables::final_syllable(cache, index + 3, core_end)
        && prefix_post_word_slice_with_cache(core_end, context_end, cache)
}

#[requires(index <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn cvcy_stressed_initial_short_final_before_end(
    index: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let nuclei = cache.nuclei();
    // stressed_initial_rafsi short_final_rafsi, ending before `context_end`.
    // The stressed rafsi reads stress from `context_end`, not from its own end.
    if cache.is_cancelled() {
        return false;
    }
    let mut splits = stressed_y_rafsi_ends_in_context(index, context_end, cache);
    splits.extend(stressed_y_less_rafsi_ends_in_context(
        index,
        context_end,
        cache,
    ));
    splits.extend(
        stressed_extended_rafsi_ends_until_with_cache(index, context_end, cache)
            .iter()
            .copied(),
    );
    splits.into_iter().any(|split| {
        let core_end = split.saturating_add(3);
        split > index
            && core_end < context_end
            && is_unaccented_short_final_rafsi_slice(nuclei, split, core_end)
            && prefix_post_word_slice_with_cache(core_end, context_end, cache)
    })
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(true)]
fn prefix_post_word_slice_with_cache(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    word_continuations::recognize(
        cache,
        word_continuations::Query::post_word(index, end, word_continuations::WordMode::Prefix),
    )
}

#[requires(start <= end && end <= cache.char_count())]
#[bityzba::expensive_requires(cache.nuclei().is_comma_free(start, cache.char_count()))]
#[ensures(true)]
#[bityzba::expensive_ensures(reference_checks::compare(|| { let fresh = fresh_prefix_brivla_word_before_end(start, end, cache); cache.is_cancelled_uninstrumented() || ret == fresh }), "the stress window keeps every passing end (K0, K, K2)")]
fn prefix_brivla_word_before_end(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    // A brivla that runs to `end` meets `post_word` at that pause.
    // A brivla that ends earlier needs the explicit-stress rule from
    // `post_word_ok_for_brivla`, then this same post_word.
    if start >= end {
        return false;
    }
    if brivla_word_slice_with_cache(start, end, cache) {
        return true;
    }
    if !cache.ranges().has_stress(start, end) {
        return false;
    }
    cache
        .penultimate_stress_ends(start)
        .as_slice()
        .iter()
        .copied()
        .filter(|&brivla_end| brivla_end < end)
        .any(|brivla_end| {
            cache.is_later_stressable_end(start, brivla_end)
                && !crate::grammar::boundary_repeats_diphthong_semivowel_chars(
                    &chars[start..brivla_end],
                    &chars[brivla_end..end],
                )
                && brivla_word_slice_with_cache(start, brivla_end, cache)
                && prefix_post_word_slice_with_cache(brivla_end, end, cache)
        })
}

/// The walk over every stressable end that `prefix_brivla_word_before_end`
/// replaces. Its contract compares the two.
#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn fresh_prefix_brivla_word_before_end(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    if start >= end {
        return false;
    }
    if brivla_word_slice_with_cache(start, end, cache) {
        return true;
    }
    let prefix_stress = ExplicitStressPrefixes::new(&chars[start..end]);
    if !prefix_stress.has_marks() {
        return false;
    }
    cache
        .stressable_nucleus_ends(start, end)
        .skip(1)
        .any(|brivla_end| {
            let prefix = &chars[start..brivla_end];
            prefix_stress.at(prefix.len()) == ExplicitStress::Penultimate
                && !crate::grammar::boundary_repeats_diphthong_semivowel_chars(
                    prefix,
                    &chars[brivla_end..end],
                )
                && brivla_word_slice_with_cache(start, brivla_end, cache)
                && prefix_post_word_slice_with_cache(brivla_end, end, cache)
        })
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.as_ref().is_none_or(|ranges| !ranges.is_empty()))]
#[ensures(ret.as_ref().is_none_or(|ranges| ranges.iter().all(|range| range.start < range.end && range.end <= end)))]
fn lujvo_core_part_ranges_until(
    index: usize,
    end: usize,
    failure: &mut Option<LujvoParseFailure>,
    cache: &MorphologyRecognitionCache,
) -> Option<Vec<LujvoPartRange>> {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    if is_gismu_slice(chars, index, end)
        || is_unaccented_short_final_rafsi_slice(nuclei, index, end)
        || is_cvv_final_rafsi_slice(nuclei, index, end)
        || is_fuhivla_shape_slice_with_cache(index, end, cache)
    {
        return Some(vec![LujvoPartRange::rafsi(index, end)]);
    }
    // brivla_core <- ... / stressed_initial_rafsi short_final_rafsi
    if let Some(split) = stressed_initial_rafsi_short_final_split_with_cache(index, end, cache) {
        let mut ranges = initial_rafsi_ranges(cache, index, split)?;
        ranges.push(LujvoPartRange::rafsi(split, end));
        return Some(ranges);
    }
    record_stressed_extended_short_final_failure(index, end, failure, cache);
    None
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(true)]
fn record_stressed_extended_short_final_failure(
    index: usize,
    end: usize,
    failure: &mut Option<LujvoParseFailure>,
    cache: &MorphologyRecognitionCache,
) {
    // brivla_core <- ... / stressed_initial_rafsi short_final_rafsi.
    // stressed_initial_rafsi is a stressed extended rafsi, a stressed y-rafsi,
    // or a stressed y-less rafsi. The split search above returns only a match
    // whose tail is a short final. When that search fails, keep the furthest
    // stressed initial rafsi. Input after it is a bad tail. No input after it
    // means the short final is missing. Stress uses the parser predicate in
    // this span. A rafsi shape alone does not decide stress.
    let Some((split, ends_on_y)) = stressed_initial_rafsi_failure_split(index, end, cache) else {
        return;
    };
    // `index` is the start of this stressed rafsi. `split` is its end.
    // The diagnostic names that span. It does not rebuild the boundary.
    // `ends_on_y` records the production. A stressed extended rafsi and a
    // stressed y-rafsi end on y. A stressed y-less rafsi does not.
    let candidate = LujvoParseFailure::with_rafsi(
        index,
        split,
        LujvoParseExpectation::ShortFinalRafsi,
        split == end,
        ends_on_y,
    );
    merge_lujvo_failure(failure, Some(candidate));
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.is_none_or(|(split, _ends_on_y)| split > index && split <= end))]
fn stressed_initial_rafsi_failure_split(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> Option<(usize, bool)> {
    if cache.is_cancelled() {
        return None;
    }
    let nuclei = cache.nuclei();
    // The bool is true when that production ends on y.
    // A later candidate replaces an earlier one only when its end is greater.
    // A tie keeps the earlier production.
    let mut best: Option<(usize, bool)> = None;
    let mut consider = |split: usize, ends_on_y: bool| {
        if split > index
            && split <= end
            && !is_unaccented_short_final_rafsi_slice(nuclei, split, end)
            && best.is_none_or(|(current, _)| split > current)
        {
            best = Some((split, ends_on_y));
        }
    };
    for split in stressed_extended_rafsi_ends_until_with_cache(index, end, cache)
        .iter()
        .copied()
    {
        consider(split, true);
    }
    for split in stressed_y_rafsi_ends_in_context(index, end, cache) {
        consider(split, true);
    }
    // stressed_y_less_rafsi has no y. A tail after it, as in `klá'y`, is
    // invalid. No tail means the short final is missing.
    for split in stressed_y_less_rafsi_ends_in_context(index, end, cache) {
        consider(split, false);
    }
    best
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(true)]
fn stressed_y_ending_rafsi_in_context(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() || index >= end {
        return false;
    }
    // stressed_extended_rafsi and stressed_y_rafsi end on y.
    // The vowel stress predicate runs in this span. The rafsi shape is not
    // evidence that the rafsi is unstressed.
    stressed_extended_rafsi_slice_with_cache(index, end, end, cache)
        || stressed_y_rafsi_ends_in_context(index, end, cache).contains(&end)
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.iter().all(|next| *next > index && *next <= end))]
fn stressed_y_rafsi_ends_in_context(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> Vec<usize> {
    let chars = cache.chars();
    // stressed_y_rafsi <- (stressed_long_rafsi / stressed_CVC_rafsi) y
    if cache.is_cancelled() {
        return Vec::new();
    }
    let mut ends = Vec::new();
    for base_end in stressed_long_rafsi_ends_in_context(index, end, cache) {
        if chars.get(base_end).is_some_and(|value| is_y(*value)) && base_end + 1 <= end {
            ends.push(base_end + 1);
        }
    }
    if let Some(base_end) = stressed_cvc_rafsi_end_in_context(index, end, cache)
        && chars.get(base_end).is_some_and(|value| is_y(*value))
        && base_end + 1 <= end
    {
        ends.push(base_end + 1);
    }
    ends
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.iter().all(|next| *next > index && *next <= end))]
fn stressed_y_less_rafsi_ends_in_context(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> Vec<usize> {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    // stressed_y_less_rafsi <- stressed_CVC_rafsi !y / stressed_CCV_rafsi / stressed_CVV_rafsi
    if cache.is_cancelled() {
        return Vec::new();
    }
    let mut ends = Vec::new();
    if let Some(cvc_end) = stressed_cvc_rafsi_end_in_context(index, end, cache)
        && !chars.get(cvc_end).is_some_and(|value| is_y(*value))
    {
        ends.push(cvc_end);
    }
    // stressed_CCV_rafsi <- initial_pair stressed_vowel
    // stressed_vowel uses vowel, and vowel requires !nucleus.
    // In `flai` the `a` starts the diphthong `ai`, so `fla` is not a CCV.
    if index + 3 <= end
        && initial_pair_chars(chars[index], chars[index + 1])
        && vowel_production_end(nuclei, index + 2, end) == Some(index + 3)
        && vowel_is_stressed_in_context(index + 2, end, cache)
    {
        ends.push(index + 3);
    }
    ends.extend(stressed_cvv_rafsi_ends_in_context(index, end, cache));
    ends
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.iter().all(|next| *next > index && *next <= end))]
fn stressed_long_rafsi_ends_in_context(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> Vec<usize> {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    // stressed_long_rafsi <- initial_pair stressed_vowel consonant
    //                      / consonant stressed_vowel consonant consonant
    if cache.is_cancelled() {
        return Vec::new();
    }
    let mut ends = Vec::new();
    if index + 4 <= end
        && initial_pair_chars(chars[index], chars[index + 1])
        && vowel_production_end(nuclei, index + 2, end) == Some(index + 3)
        && is_consonant(chars[index + 3])
        && vowel_is_stressed_in_context(index + 2, end, cache)
    {
        ends.push(index + 4);
    }
    if index + 4 <= end
        && is_consonant(chars[index])
        && vowel_production_end(nuclei, index + 1, end) == Some(index + 2)
        && is_consonant(chars[index + 2])
        && is_consonant(chars[index + 3])
        && vowel_is_stressed_in_context(index + 1, end, cache)
    {
        ends.push(index + 4);
    }
    ends
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.is_none_or(|next| next > index && next <= end))]
fn stressed_cvc_rafsi_end_in_context(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> Option<usize> {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    // stressed_CVC_rafsi <- consonant stressed_vowel consonant
    // The consonant after the vowel is not a nucleus. The vowel production
    // still applies, with this candidate as the lookahead bound.
    (index + 3 <= end
        && is_consonant(chars[index])
        && vowel_production_end(nuclei, index + 1, end) == Some(index + 2)
        && is_consonant(chars[index + 2])
        && vowel_is_stressed_in_context(index + 1, end, cache))
    .then_some(index + 3)
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.iter().all(|next| *next > index && *next <= end))]
fn stressed_cvv_rafsi_ends_in_context(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> Vec<usize> {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    // stressed_CVV_rafsi <- consonant (unstressed_vowel h stressed_vowel / stressed_diphthong) r_hyphen?
    if cache.is_cancelled() || index >= end || !is_consonant(chars[index]) {
        return Vec::new();
    }
    let mut ends = Vec::new();
    if index + 4 <= end
        && vowel_production_end(nuclei, index + 1, end) == Some(index + 2)
        && chars[index + 2] == '\''
        && vowel_production_end(nuclei, index + 3, end) == Some(index + 4)
        && !vowel_is_stressed_in_context(index + 1, end, cache)
        && vowel_is_stressed_in_context(index + 3, end, cache)
    {
        push_rafsi_with_optional_r_hyphen(&mut ends, chars, index + 4, end);
    }
    if diphthong_production_end(nuclei, index + 1, end) == Some(index + 3)
        && nucleus_is_stressed_in_context(index + 1, index + 3, end, cache)
    {
        push_rafsi_with_optional_r_hyphen(&mut ends, chars, index + 3, end);
    }
    ends
}

#[requires(base_end <= end && end <= chars.len())]
#[ensures(ends[old(ends.len())..].iter().all(|next| *next >= base_end && *next <= end))]
fn push_rafsi_with_optional_r_hyphen(
    ends: &mut Vec<usize>,
    chars: &[char],
    base_end: usize,
    end: usize,
) {
    ends.push(base_end);
    if let Some(hyphen_end) =
        r_hyphen_end(chars, base_end).or_else(|| n_hyphen_end(chars, base_end))
        && hyphen_end <= end
    {
        ends.push(hyphen_end);
    }
}

#[requires(vowel_index < context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn vowel_is_stressed_in_context(
    vowel_index: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    // stressed_vowel <- &stressed vowel / vowel &stress
    nucleus_is_stressed_in_context(vowel_index, vowel_index + 1, context_end, cache)
}

#[requires(index < end && end <= cache.char_count())]
#[ensures(true)]
fn initial_rafsi_reaches_end_on_y(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let nuclei = cache.nuclei();
    // The end came from a rafsi recognizer. y-rafsi, hy-rafsi, brivla rafsi,
    // and fu'ivla rafsi all end on y. A y-less rafsi does not.
    y_rafsi_slice(nuclei, index, end)
        || hy_rafsi_slice(nuclei, index, end)
        || extended_rafsi_ends_until_with_cache(index, end, cache).contains(&end)
        || stressed_extended_rafsi_ends_until_with_cache(index, end, cache).contains(&end)
}

#[requires(index <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn is_lujvo_final_rafsi_alone_until(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    end: usize,
) -> bool {
    is_cvv_final_rafsi_slice(nuclei, index, end)
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.iter().all(|next| *next > index && *next <= end))]
fn initial_rafsi_ends_until_with_cache(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> Rc<[usize]> {
    if cache.is_cancelled() {
        return Rc::from([]);
    }
    let nuclei = cache.nuclei();

    if let Some(ends) = cache.initial_rafsi_ends(index, end) {
        return ends;
    }
    let mut ends = Vec::new();
    let extended = extended_rafsi_ends_until_with_cache(index, end, cache);
    ends.extend(extended.iter().copied());
    // y_rafsi <- (long_rafsi / CVC_rafsi) y h?
    // Both rafsi forms require an unstressed vowel. A stressed y-rafsi is
    // only stressed_initial_rafsi before short_final_rafsi. The predicate
    // reads this span. An accent mark alone does not decide stress.
    for next in y_rafsi_ends(nuclei, index) {
        if next <= end && y_rafsi_vowel_is_unstressed_in_context(index, next, end, cache) {
            ends.push(next);
        }
    }
    if !any_extended_rafsi_starts_until_with_cache(index, end, cache) {
        // y_less_rafsi <- CVC_rafsi !y / CCV_rafsi / CVV_rafsi
        // Each form requires an unstressed vowel. A stressed y-less rafsi is
        // only stressed_initial_rafsi before short_final_rafsi. The predicate
        // reads this span, so implicit stress counts.
        ends.extend(y_less_rafsi_ends(nuclei, index).into_iter().filter(|next| {
            *next <= end
                && y_less_rafsi_is_unstressed_in_context(index, *next, end, cache)
                && !any_extended_rafsi_starts_until_with_cache(*next, end, cache)
        }));
    }

    let mut seen = std::collections::HashSet::new();
    ends.retain(|end| seen.insert(*end));
    let ends = Rc::from(ends);
    cache.record_initial_rafsi_ends(index, end, &ends);
    ends
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(true)]
fn any_extended_rafsi_starts_until_with_cache(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    if let Some(result) = cache.any_extended_rafsi_starts(index, end) {
        return result;
    }
    let result = index < end
        && (is_fuhivla_shape_slice_with_cache(index, end, cache)
            || !extended_rafsi_ends_until_with_cache(index, end, cache).is_empty()
            || !stressed_extended_rafsi_ends_until_with_cache(index, end, cache).is_empty());
    cache.record_any_extended_rafsi_starts(index, end, result);
    result
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.iter().all(|next| *next > index && *next <= end))]
fn stressed_extended_rafsi_ends_until_with_cache(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> Rc<[usize]> {
    if cache.is_cancelled() {
        return Rc::from([]);
    }

    if let Some(ends) = cache.stressed_extended_rafsi_ends(index, end) {
        return ends;
    }
    let ends = Rc::from(stressed_extended_rafsi_end_list(
        index,
        end,
        cache,
        HyphenScan::FirstY,
    ));
    cache.record_stressed_extended_rafsi_ends(index, end, &ends);
    ends
}

/// The ends of the stressed extended rafsi from `index`, after the hyphen
/// starts that `scan` reads.
#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.iter().all(|next| *next > index && *next <= end))]
#[bityzba::expensive_ensures(scan == HyphenScan::Every || reference_checks::compare(|| {
    let every = stressed_extended_rafsi_end_list(index, end, cache, HyphenScan::Every);
    cache.is_cancelled_uninstrumented() || ret == every
}), "the first y letter ends every stressed extended rafsi (claim Y)")]
fn stressed_extended_rafsi_end_list(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
    scan: HyphenScan,
) -> Vec<usize> {
    cache
        .ranges()
        .hyphens(cache.chars(), index, end, scan)
        .filter(|&at| is_y(cache.chars()[at]))
        .map(|at| at + 1)
        .filter(|next| stressed_extended_rafsi_slice_with_cache(index, *next, end, cache))
        .collect()
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.iter().all(|next| *next > index && *next <= end))]
fn extended_rafsi_ends_until_with_cache(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> Rc<[usize]> {
    count_recognition_work!(ExtendedRafsi, Evaluate);
    if cache.is_cancelled() {
        return Rc::from([]);
    }

    if let Some(ends) = cache.extended_rafsi_ends(index, end) {
        return ends;
    }
    let ends = Rc::from(extended_rafsi_end_list(
        index,
        end,
        cache,
        HyphenScan::FirstY,
    ));
    cache.record_extended_rafsi_ends(index, end, &ends);
    ends
}

/// The ends of the unstressed extended rafsi from `index`, after the hyphen
/// starts that `scan` reads.
#[requires(index <= end && end <= cache.char_count())]
#[ensures(ret.iter().all(|next| *next > index && *next <= end))]
#[bityzba::expensive_ensures(scan == HyphenScan::Every || reference_checks::compare(|| {
    let every = extended_rafsi_end_list(index, end, cache, HyphenScan::Every);
    cache.is_cancelled_uninstrumented() || ret == every
}), "the first y letter ends every extended rafsi (claim Y)")]
fn extended_rafsi_end_list(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
    scan: HyphenScan,
) -> Vec<usize> {
    let nuclei = cache.nuclei();
    let base_ends = match scan {
        HyphenScan::FirstY => fuhivla_rafsi_base_ends_until_with_cache(index, end, cache),
        HyphenScan::Every => Rc::from(fuhivla_rafsi_base_end_list(index, end, cache, scan)),
    };
    let mut ends = Vec::new();
    for base_end in base_ends.iter().copied() {
        if let Some(next) = rafsi_hyphen_end(nuclei, base_end)
            && next <= end
            && rafsi::recognize_fuhivla_rafsi_at(
                index,
                base_end,
                next,
                end,
                rafsi::RafsiStressEvidence::UnstressedRule,
                cache,
            )
        {
            ends.push(next);
        }
    }
    // brivla_rafsi <- &(syllable consonantal_syllable* syllable) brivla_head h y h?
    // The `&` is at the rafsi start and reads to the classified end.
    if heads::two_syllables(cache, index, end) {
        for base_end in cache.ranges().hyphens(cache.chars(), index, end, scan) {
            count_recognition_work!(ExtendedRafsi, VisitCandidate);
            if let Some(next) = hy_rafsi_hyphen_end(nuclei, base_end)
                && next <= end
                && base_end > index
                && rafsi::recognize_brivla_rafsi_at(
                    index,
                    base_end,
                    next,
                    end,
                    rafsi::RafsiStressEvidence::UnstressedRule,
                    cache,
                )
            {
                ends.push(next);
            }
        }
    }
    ends
}

#[cfg(test)]
#[requires(index <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(true)]
fn syllable_after_consonantal_chain(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    lookahead_end: usize,
) -> bool {
    count_recognition_work!(ConsonantalChain, Evaluate);
    if syllable_ends(nuclei, index, lookahead_end, lookahead_end)
        .iter()
        .any(|syllable_end| *syllable_end > index)
    {
        return true;
    }
    consonantal_syllable_ends(nuclei, index, lookahead_end, lookahead_end)
        .into_iter()
        .any(|next| next > index && syllable_after_consonantal_chain(nuclei, next, lookahead_end))
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(ret.is_none_or(|split| split > start && split < end))]
fn stressed_initial_rafsi_short_final_split_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> Option<usize> {
    count_recognition_work!(StressedInitialRafsi, Evaluate);
    if cache.is_cancelled() {
        return None;
    }
    let nuclei = cache.nuclei();

    let split = end.checked_sub(3)?;
    (split > start
        && is_unaccented_short_final_rafsi_slice(nuclei, split, end)
        && stressed_initial_rafsi_slice_with_cache(start, split, end, cache))
    .then_some(split)
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn stressed_initial_rafsi_slice_with_cache(
    start: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }
    let nuclei = cache.nuclei();

    stressed_extended_rafsi_slice_with_cache(start, end, lookahead_end, cache)
        || stressed_y_rafsi_slice(nuclei, start, end)
        || stressed_y_less_rafsi_slice(nuclei, start, end)
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn stressed_extended_rafsi_slice_with_cache(
    start: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    if let Some(value) = cache.stressed_extended_rafsi(start, end, lookahead_end) {
        return value;
    }
    count_recognition_work!(StressedInitialRafsi, Evaluate);
    let value = stressed_brivla_rafsi_slice_with_cache(start, end, lookahead_end, cache)
        || stressed_fuhivla_rafsi_slice_with_cache(start, end, lookahead_end, cache);
    cache.record_stressed_extended_rafsi(start, end, lookahead_end, value);
    value
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn stressed_y_rafsi_slice(nuclei: NucleusLookahead<'_>, start: usize, end: usize) -> bool {
    y_rafsi_slice(nuclei, start, end)
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn stressed_y_less_rafsi_slice(nuclei: NucleusLookahead<'_>, start: usize, end: usize) -> bool {
    y_less_rafsi_ends(nuclei, start)
        .into_iter()
        .any(|rafsi_end| rafsi_end == end)
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn stressed_brivla_rafsi_slice_with_cache(
    start: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    if cache.is_cancelled() {
        return false;
    }

    // stressed_brivla_rafsi <- &unstressed_syllable brivla_head stressed_syllable h y
    // The two-syllable lookahead is only on unstressed `brivla_rafsi`.
    // This rule keeps `&unstressed_syllable`, which reads to the pause, not to `'`.
    if end < start + 3
        || chars.get(end - 2) != Some(&'\'')
        || !chars.get(end - 1).is_some_and(|value| is_y(*value))
        || syllables::ends(
            cache,
            start,
            lookahead_end,
            lookahead_end,
            syllables::SyllableKind::Unstressed,
        )
        .is_empty()
    {
        return false;
    }
    let stress_end = end - 2;
    heads::accepts(
        cache,
        start,
        stress_end,
        lookahead_end,
        heads::HeadKind::Brivla,
        heads::HeadTailKind::StressedBrivlaRafsi,
    )
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn stressed_fuhivla_rafsi_slice_with_cache(
    start: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    if cache.is_cancelled() {
        return false;
    }

    // stressed_fuhivla_rafsi <- fuhivla_head stressed_syllable consonantal_syllable* !h onset y
    // `end` is the `y`. Lookaheads read to `lookahead_end`, where pause applies.
    // The onset and the `y` stay inside this rafsi.
    if end < start + 2 || !chars.get(end - 1).is_some_and(|value| is_y(*value)) {
        return false;
    }
    let base_end = end - 1;
    heads::accepts(
        cache,
        start,
        base_end,
        lookahead_end,
        heads::HeadKind::Fuhivla,
        heads::HeadTailKind::StressedFuhivlaRafsi,
    )
}

#[cfg(test)]
#[requires(index <= span_end && span_end <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(true)]
fn consonantal_chain_then_onset(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    span_end: usize,
    lookahead_end: usize,
) -> bool {
    count_recognition_work!(ConsonantalChain, Evaluate);
    let chars = nuclei.chars;
    if chars.get(index) != Some(&'\'') && has_parse_onset_end(nuclei, index, span_end) {
        return true;
    }
    consonantal_syllable_ends(nuclei, index, span_end, lookahead_end)
        .into_iter()
        .any(|next| {
            next > index && consonantal_chain_then_onset(nuclei, next, span_end, lookahead_end)
        })
}

#[requires(index <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret.iter().all(|end| *end > index && *end < lookahead_end))]
fn fuhivla_rafsi_base_ends_until_with_cache(
    index: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> Rc<[usize]> {
    if cache.is_cancelled() {
        return Rc::from([]);
    }
    if let Some(ends) = cache.fuhivla_rafsi_base_ends(index, lookahead_end) {
        return ends;
    }
    let ends = Rc::from(fuhivla_rafsi_base_end_list(
        index,
        lookahead_end,
        cache,
        HyphenScan::FirstY,
    ));
    cache.record_fuhivla_rafsi_base_ends(index, lookahead_end, &ends);
    ends
}

/// The ends of the fu'ivla rafsi bases from `index`, at the hyphen starts
/// after `index` that `scan` reads.
#[requires(index <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret.iter().all(|end| *end > index && *end < lookahead_end))]
#[bityzba::expensive_ensures(scan == HyphenScan::Every || reference_checks::compare(|| {
    let every = fuhivla_rafsi_base_end_list(index, lookahead_end, cache, HyphenScan::Every);
    cache.is_cancelled_uninstrumented() || ret == every
}), "the first y letter ends every fu'ivla rafsi base (claim Y)")]
fn fuhivla_rafsi_base_end_list(
    index: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
    scan: HyphenScan,
) -> Vec<usize> {
    let nuclei = cache.nuclei();
    let mut ends = Vec::new();
    for base_end in cache.ranges().hyphens(
        cache.chars(),
        (index + 1).min(lookahead_end),
        lookahead_end,
        scan,
    ) {
        count_recognition_work!(ExtendedRafsi, VisitCandidate);
        if rafsi_hyphen_end(nuclei, base_end).is_some()
            && fuhivla_rafsi_base_slice_with_cache(index, base_end, lookahead_end, cache)
        {
            ends.push(base_end);
        }
    }
    ends
}

#[requires(true)]
#[ensures(ret -> !stem.is_empty())]
pub(crate) fn is_fuhivla_rafsi_stem(stem: &str) -> bool {
    // The recognizer reads canonical letters.
    let stem = crate::canonicalize_text(stem);
    if stem.is_empty() {
        return false;
    }
    let chars = stem.chars().chain(std::iter::once('y')).collect::<Vec<_>>();
    let cache = MorphologyRecognitionCache::new(&chars);
    rafsi::recognize_fuhivla_rafsi_at(
        0,
        chars.len() - 1,
        chars.len(),
        chars.len(),
        rafsi::RafsiStressEvidence::UnstressedRule,
        &cache,
    )
}

/// Return whether a vowel-final head is a fu'ivla rafsi before `'y`.
///
/// CLL 4.16 gives each fu'ivla F the rafsi F + `'y`. A fu'ivla whose final
/// vowel follows an apostrophe or a glide also has a vowel-final short form
/// with `'y`: the final vowel goes, and an apostrophe before it goes too
/// (`actce'o` gives `actce'y`, and `barbekeiu`, read `barbekéĭu`, gives
/// `barbekei'y`). The morphology reads such a part with
/// `brivla_rafsi <- &(syllable consonantal_syllable* syllable) brivla_head h y`.
/// The part is a fu'ivla rafsi only when the class rules do not read it as
/// an ordinary rafsi or a gismu, because `kla'y` and `klama'y` belong to
/// those words.
#[requires(true)]
#[ensures(ret -> !head.is_empty())]
pub(crate) fn is_fuhivla_rafsi_head_before_apostrophe_y(head: &str) -> bool {
    let head = crate::canonicalize_text(head);
    if head.is_empty() || !head.chars().last().is_some_and(is_vowel) {
        return false;
    }
    // A part that the morphology reads as ordinary rafsi, a string of them,
    // or a gismu belongs to those words (`kla'y`, `jbobau'y`, `klama'y`).
    if matches!(
        classify_lujvo_rafsi(&head),
        crate::ValsiLujvoRafsiKind::Cvc
            | crate::ValsiLujvoRafsiKind::Ccv
            | crate::ValsiLujvoRafsiKind::Cvv
            | crate::ValsiLujvoRafsiKind::Long
            | crate::ValsiLujvoRafsiKind::Gismu
            | crate::ValsiLujvoRafsiKind::Extended
    ) {
        return false;
    }
    let chars = head.chars().chain(['\'', 'y']).collect::<Vec<_>>();
    let head_end = chars.len() - 2;
    let cache = MorphologyRecognitionCache::new(&chars);
    rafsi::recognize_brivla_rafsi_at(
        0,
        head_end,
        chars.len(),
        chars.len(),
        rafsi::RafsiStressEvidence::UnstressedRule,
        &cache,
    )
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn fuhivla_rafsi_base_slice_with_cache(
    start: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    // fuhivla_rafsi <- &unstressed_syllable fuhivla_head !h onset y h?
    // `&unstressed_syllable` and `!rafsi_string` read to `lookahead_end`.
    // The head stops before the onset. The onset stays inside this base.
    if start >= end
        || cache.ranges().y_count(start, end) > 0
        || syllables::ends(
            cache,
            start,
            lookahead_end,
            lookahead_end,
            syllables::SyllableKind::Unstressed,
        )
        .is_empty()
    {
        return false;
    }
    heads::accepts(
        cache,
        start,
        end,
        lookahead_end,
        heads::HeadKind::Fuhivla,
        heads::HeadTailKind::FuhivlaBaseOnset,
    )
}

#[requires(index <= span_end && span_end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret.iter().all(|head_end| *head_end >= index && *head_end <= span_end))]
fn fresh_brivla_head_ends(
    index: usize,
    span_end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> Rc<[usize]> {
    let chars = cache.chars();
    if cache.is_cancelled() {
        return Rc::from([]);
    }
    let nuclei = cache.nuclei();

    // brivla_head <- !cmavo !slinkuhi !h &onset unstressed_syllable*
    // The three predicates are lookaheads. They read to `lookahead_end`.
    // The syllables themselves stop at `span_end`.
    let ends = if index > span_end
        || chars.get(index) == Some(&'\'')
        || !starts_with_onset(nuclei, index)
        || cmavo_word_slice_with_cache(index, lookahead_end, cache)
        || slinkuhi_slice_with_cache(index, lookahead_end, cache)
    {
        Vec::new()
    } else {
        fresh_brivla_head_ends_without_lookahead(cache, index, span_end, lookahead_end)
    };
    Rc::from(ends)
}

#[requires(index <= span_end && span_end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret.iter().all(|head_end| *head_end >= index && *head_end <= span_end))]
fn fresh_fuhivla_head_ends(
    index: usize,
    span_end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> Rc<[usize]> {
    if cache.is_cancelled() {
        return Rc::from([]);
    }

    // fuhivla_head <- !rafsi_string brivla_head
    // `!rafsi_string` reads past the head, through a following `y`.
    if rafsi_string_starts_slice_with_cache(index, lookahead_end, cache) {
        Rc::from([])
    } else {
        fresh_brivla_head_ends(index, span_end, lookahead_end, cache)
    }
}

#[requires(index <= span_end && span_end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret.iter().all(|head_end| *head_end >= index && *head_end <= span_end))]
fn fresh_brivla_head_ends_without_lookahead(
    cache: &MorphologyRecognitionCache,
    index: usize,
    span_end: usize,
    lookahead_end: usize,
) -> Vec<usize> {
    let mut ends = vec![index];
    let mut seen = HashSet::from([index]);
    let mut stack = vec![index];
    while let Some(start) = stack.pop() {
        #[cfg(test)]
        count_recognition_work!(HeadEndpoints, Evaluate);
        for syllable_end in syllables::ends(
            cache,
            start,
            span_end,
            lookahead_end,
            syllables::SyllableKind::Unstressed,
        )
        .iter()
        {
            #[cfg(test)]
            count_recognition_work!(HeadEndpoints, Follow);
            #[cfg(test)]
            count_recognition_work!(HeadEndpoints, CompareEndpoint);
            if syllable_end > start && seen.insert(syllable_end) {
                #[cfg(test)]
                count_recognition_work!(HeadEndpoints, RetainEndpoint);
                ends.push(syllable_end);
                stack.push(syllable_end);
            }
        }
    }
    ends.sort_unstable();
    ends
}

#[cfg(test)]
#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
fn slinkuhi_slice(chars: &[char], start: usize, end: usize) -> bool {
    let cache = MorphologyRecognitionCache::new(chars);
    slinkuhi_slice_with_cache(start, end, &cache)
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn slinkuhi_slice_with_cache(start: usize, end: usize, cache: &MorphologyRecognitionCache) -> bool {
    let chars = cache.chars();
    if cache.is_cancelled() {
        return false;
    }

    if let Some(result) = cache.slinkuhi(start, end) {
        return result;
    }
    // slinkuhi <- !rafsi_string consonant rafsi_string
    // The caller strips commas. This recognizer reads letters only.
    let result = start < end
        && !rafsi_string_starts_slice_with_cache(start, end, cache)
        && is_consonant(chars[start])
        && rafsi_string_starts_slice_with_cache(start + 1, end, cache);
    cache.record_slinkuhi(start, end, result);
    result
}

#[cfg(test)]
#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
fn rafsi_string_starts_slice(chars: &[char], start: usize, end: usize) -> bool {
    let cache = MorphologyRecognitionCache::new(chars);
    rafsi_string_starts_slice_with_cache(start, end, &cache)
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn rafsi_string_starts_slice_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    rafsi_prefix::starts(cache, start, end)
}

#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
fn rafsi_string_slice(chars: &[char], start: usize, end: usize) -> bool {
    let cache = MorphologyRecognitionCache::new(chars);
    rafsi_string_slice_for_lookahead_with_cache(start, end, end, &cache)
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn rafsi_string_slice_for_lookahead_with_cache(
    start: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    // The lookahead span is already the third key of `rafsi_string_from`.
    // A second table stored the same bool again.
    rafsi_string_from_with_cache(start, end, lookahead_end, cache)
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn rafsi_string_from_with_cache(
    start: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    if let Some(result) = cache.rafsi_string_from(start, end, lookahead_end) {
        return result;
    }
    let result = if start >= end {
        false
    } else {
        let cursor = rafsi_prefix::landing(cache, start, end, lookahead_end);
        rafsi_string_ending_with_cache(cursor, end, lookahead_end, cache)
    };
    cache.record_rafsi_string_from(start, end, lookahead_end, result);
    result
}

/// Walk the reference rule with the actual consumption bound.
#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret >= start && ret <= end)]
fn fresh_greedy_landing_cursor(
    start: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> usize {
    let mut cursor = start;
    while cursor < end {
        let Some(next) = greedy_y_less_rafsi_end(cursor, end, lookahead_end, cache) else {
            break;
        };
        cursor = next;
    }
    cursor
}

#[cfg(test)]
#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn fresh_rafsi_string_from(
    start: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    start < end
        && rafsi_string_ending_with_cache(
            fresh_greedy_landing_cursor(start, end, lookahead_end, cache),
            end,
            lookahead_end,
            cache,
        )
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn fresh_rafsi_string_starts(start: usize, end: usize, cache: &MorphologyRecognitionCache) -> bool {
    // Walk the greedy chain once at the full lookahead. A shorter cap
    // follows the same chain until its next jump no longer fits. Each
    // jump is at most five letters, so the local departure is bounded.
    let mut chain = vec![start];
    let mut cursor = start;
    while cursor < end {
        let Some(next) = greedy_y_less_rafsi_end(cursor, end, end, cache) else {
            break;
        };
        cursor = next;
        chain.push(cursor);
    }
    let mut chain_index = 0;
    for word_end in start + 1..=end {
        while chain
            .get(chain_index + 1)
            .is_some_and(|&next| next <= word_end)
        {
            chain_index += 1;
        }
        let cursor = chain[chain_index];
        let landing = if chain_index + 1 < chain.len() {
            fresh_greedy_landing_cursor(cursor, word_end, end, cache)
        } else {
            cursor
        };
        if rafsi_string_ending_with_cache(landing, word_end, end, cache) {
            return true;
        }
    }
    false
}

#[requires(index <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret.is_none_or(|next| next > index && next <= end))]
#[bityzba::expensive_ensures({
    let candidates = y_less_rafsi_ends(cache.nuclei(), index);
    let fits = |next| next <= end && y_less_rafsi_is_unstressed_in_context(index, next, lookahead_end, cache);
    if let Some(chosen) = ret {
        candidates.contains(&chosen) && fits(chosen)
            && candidates.into_iter().take_while(|&next| next != chosen).all(|next| !fits(next))
    } else {
        candidates.into_iter().all(|next| !fits(next))
    }
})]
fn greedy_y_less_rafsi_end(
    index: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> Option<usize> {
    let nuclei = cache.nuclei();
    y_less_rafsi_ends(nuclei, index).into_iter().find(|next| {
        *next <= end && y_less_rafsi_is_unstressed_in_context(index, *next, lookahead_end, cache)
    })
}

#[requires(start <= end && end <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn y_less_rafsi_is_unstressed_in_context(
    start: usize,
    end: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let nuclei = cache.nuclei();
    if let Some(result) = cache.y_less_rafsi_unstressed(start, end, context_end) {
        return result;
    }
    let result = if cvc_rafsi_end(nuclei, start) == Some(end) {
        !nucleus_is_stressed_in_context(start + 1, start + 2, context_end, cache)
    } else if ccv_rafsi_end(nuclei, start) == Some(end) {
        !nucleus_is_stressed_in_context(start + 2, start + 3, context_end, cache)
    } else {
        cvv_rafsi_is_unstressed_in_context(start, end, context_end, cache)
    };
    cache.record_y_less_rafsi_unstressed(start, end, context_end, result);
    result
}

#[requires(start <= end && end <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn cvv_rafsi_is_unstressed_in_context(
    start: usize,
    end: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if let Some(result) = cache.cvv_rafsi_unstressed(start, end, context_end) {
        return result;
    }
    let result = cvv_rafsi_is_unstressed_uncached(start, end, context_end, cache);
    cache.record_cvv_rafsi_unstressed(start, end, context_end, result);
    result
}

#[requires(start <= end && end <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn cvv_rafsi_is_unstressed_uncached(
    start: usize,
    end: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    if start >= end || !is_consonant(chars[start]) {
        return false;
    }
    for vowel_end in vowel_pair_ends(nuclei, start + 1) {
        let rafsi_end = if end == vowel_end {
            Some(vowel_end)
        } else if r_hyphen_end(chars, vowel_end) == Some(end) {
            Some(end)
        } else if n_hyphen_end(chars, vowel_end) == Some(end) {
            Some(end)
        } else {
            None
        };
        if rafsi_end.is_none() {
            continue;
        }
        if chars.get(start + 2) == Some(&'\'') && vowel_end == start + 4 {
            return !nucleus_is_stressed_in_context(start + 1, start + 2, context_end, cache)
                && !nucleus_is_stressed_in_context(start + 3, start + 4, context_end, cache);
        }
        if vowel_end == start + 3 {
            return !nucleus_is_stressed_in_context(start + 1, vowel_end, context_end, cache);
        }
    }
    false
}

#[requires(start < end && end <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn nucleus_is_stressed_in_context(
    start: usize,
    end: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if let Some(result) = cache.nucleus_is_stressed(start, end, context_end) {
        return result;
    }
    let result = cache.ranges().has_stress(start, end)
        || nucleus_has_implicit_stress(end, context_end, cache);
    cache.record_nucleus_is_stressed(start, end, context_end, result);
    result
}

#[requires(index <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn nucleus_has_implicit_stress(
    index: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    syllables::stress_tail(
        cache,
        index,
        context_end,
        syllables::StressTerminal::WordBoundary,
    )
}

#[requires(index <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn nucleus_has_implicit_stress_uncached(
    index: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    let mut stack = vec![index];
    let mut seen = HashSet::new();
    while let Some(cursor) = stack.pop() {
        if !seen.insert(cursor) {
            continue;
        }
        if fresh_stress_tail_reaches_boundary(nuclei, cursor, context_end) {
            return true;
        }
        if cursor < context_end && is_consonant(chars[cursor]) {
            stack.push(cursor + 1);
        }
        if let Some(glide_end) = parse_glide_end(nuclei, cursor)
            && glide_end <= context_end
        {
            stack.push(glide_end);
        }
    }

    false
}

#[requires(index <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn stress_tail_reaches_boundary(
    index: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if let Some(result) = cache.stress_tail_reaches_boundary(index, context_end) {
        return result;
    }
    let result = stress_tail_reaches_boundary_uncached(cache, index, context_end);
    cache.record_stress_tail_reaches_boundary(index, context_end, result);
    result
}

#[requires(index <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn stress_tail_reaches_boundary_uncached(
    cache: &MorphologyRecognitionCache,
    index: usize,
    context_end: usize,
) -> bool {
    let chars = cache.chars();
    let mut after_h = vec![index];
    if index < context_end && chars.get(index) == Some(&'\'') {
        after_h.push(index + 1);
    }
    after_h.into_iter().any(|cursor| {
        let mut after_y = vec![cursor];
        if cursor < context_end && chars.get(cursor).is_some_and(|value| is_y(*value)) {
            after_y.push(cursor + 1);
        }
        after_y.into_iter().any(|syllable_start| {
            syllables::ends(
                cache,
                syllable_start,
                context_end,
                context_end,
                syllables::SyllableKind::Vowel,
            )
            .iter()
            .any(|syllable_end| syllable_end == context_end)
        })
    })
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn initial_pair_y_ending_with_cache(
    start: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    let nuclei = cache.nuclei();
    // rafsi_string end: stressed_y_less_rafsi? initial_pair y
    // The pair is the two consonants immediately before `y`.
    // A stressed CCV rafsi ends in a vowel, so it cannot eat that pair.
    if end - start < 3 || !chars.get(end - 1).is_some_and(|value| is_y(*value)) {
        return false;
    }
    let pair_start = end - 3;
    if !initial_pair_chars(chars[pair_start], chars[pair_start + 1]) {
        return false;
    }
    if pair_start == start {
        return true;
    }
    y_less_rafsi_ends(nuclei, start).into_iter().any(|mid| {
        mid == pair_start
            && !y_less_rafsi_is_unstressed_in_context(start, mid, lookahead_end, cache)
    })
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn rafsi_string_ending_with_cache(
    start: usize,
    end: usize,
    lookahead_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }
    let nuclei = cache.nuclei();

    if let Some(result) = cache.rafsi_string_ending(start, end, lookahead_end) {
        return result;
    }
    let result = (is_gismu_slice_for_rafsi_string(cache, start, end, lookahead_end)
        && post_word_slice_with_cache(end, lookahead_end, cache))
        || (is_cvv_final_rafsi_slice_for_rafsi_string(cache, start, end, lookahead_end)
            && post_word_slice_with_cache(end, lookahead_end, cache))
        || y_less_rafsi_ends(nuclei, start).into_iter().any(|mid| {
            mid > start
                && mid < end
                && is_short_final_rafsi_slice_for_rafsi_string(cache, mid, end, lookahead_end)
                && post_word_slice_with_cache(end, lookahead_end, cache)
        })
        || y_rafsi_slice(nuclei, start, end)
        || hy_rafsi_slice(nuclei, start, end)
        || initial_pair_y_ending_with_cache(start, end, lookahead_end, cache);
    cache.record_rafsi_string_ending(start, end, lookahead_end, result);
    result
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn is_gismu_slice_for_rafsi_string(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
    lookahead_end: usize,
) -> bool {
    let nuclei = cache.nuclei();
    let chars = nuclei.chars;
    // `is_gismu_slice` owns the two gismu shapes. The final syllable starts at start + 3.
    if !is_gismu_slice(chars, start, end) {
        return false;
    }
    let final_start = start + 3;
    syllable_is_stressed_in_context(cache, start, final_start, lookahead_end)
        && final_syllable_slice_in_context(cache, final_start, end, lookahead_end)
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn is_cvv_final_rafsi_slice_for_rafsi_string(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
    lookahead_end: usize,
) -> bool {
    let nuclei = cache.nuclei();
    let chars = nuclei.chars;
    end == start + 4
        && is_consonant(chars[start])
        && vowel_production_end(nuclei, start + 1, lookahead_end) == Some(start + 2)
        && chars[start + 2] == '\''
        && vowel_production_end(nuclei, start + 3, lookahead_end) == Some(start + 4)
        && syllable_is_stressed_in_context(cache, start, start + 2, lookahead_end)
        && final_syllable_slice_in_context(cache, start + 3, end, lookahead_end)
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(true)]
fn is_short_final_rafsi_slice_for_rafsi_string(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
    lookahead_end: usize,
) -> bool {
    let nuclei = cache.nuclei();
    is_short_final_rafsi_slice(nuclei, start, end)
        && final_syllable_slice_in_context(cache, start, end, lookahead_end)
}

#[requires(start <= syllable_end && syllable_end <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn syllable_is_stressed_in_context(
    cache: &MorphologyRecognitionCache,
    start: usize,
    syllable_end: usize,
    context_end: usize,
) -> bool {
    cache.ranges().has_stress(start, syllable_end)
        || syllables::implicit_stress(cache, syllable_end, context_end)
}

#[requires(start <= end && end <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn final_syllable_slice_in_context(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
    context_end: usize,
) -> bool {
    syllables::final_syllable(cache, start, end)
        && !syllables::implicit_stress(cache, end, context_end)
}

#[cfg(test)]
#[requires(index <= end && end <= chars.len())]
#[ensures(true)]
fn post_word_slice(chars: &[char], index: usize, end: usize) -> bool {
    let cache = MorphologyRecognitionCache::new(chars);
    post_word_slice_with_cache(index, end, &cache)
}

#[requires(index <= end && end <= cache.char_count())]
#[ensures(true)]
fn post_word_slice_with_cache(
    index: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    word_continuations::recognize(
        cache,
        word_continuations::Query::post_word(index, end, word_continuations::WordMode::Whole),
    )
}

#[requires(index <= rafsi_end && rafsi_end <= context_end && context_end <= cache.char_count())]
#[ensures(true)]
fn y_rafsi_vowel_is_unstressed_in_context(
    index: usize,
    rafsi_end: usize,
    context_end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let nuclei = cache.nuclei();
    let Some((vowel_start, vowel_end)) = y_rafsi_vowel_span(nuclei, index, rafsi_end, context_end)
    else {
        return false;
    };
    !nucleus_is_stressed_in_context(vowel_start, vowel_end, context_end, cache)
}

#[requires(index <= rafsi_end && rafsi_end <= context_end && context_end <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|(start, end)| index <= start && start < end && end <= rafsi_end))]
fn y_rafsi_vowel_span(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    rafsi_end: usize,
    context_end: usize,
) -> Option<(usize, usize)> {
    let chars = nuclei.chars;
    // (long_rafsi / CVC_rafsi) y h?
    // The recognizer names the base that ends at y. The vowel is that base's nucleus.
    if rafsi_end <= index {
        return None;
    }
    let y_index = if chars.get(rafsi_end - 1) == Some(&'\'') {
        rafsi_end.checked_sub(2)?
    } else {
        rafsi_end - 1
    };
    if y_index <= index || !chars.get(y_index).is_some_and(|value| is_y(*value)) {
        return None;
    }
    let vowel_start = if cvc_rafsi_end(nuclei, index) == Some(y_index) {
        // CVC_rafsi <- consonant vowel consonant
        index + 1
    } else if long_rafsi_ends(nuclei, index).contains(&y_index) {
        // long_rafsi <- initial_pair vowel consonant
        //             / consonant vowel consonant consonant
        if chars
            .get(index + 1)
            .is_some_and(|second| initial_pair_chars(chars[index], *second))
        {
            index + 2
        } else {
            index + 1
        }
    } else {
        return None;
    };
    // The base rafsi vowel uses `vowel <- (a / e / i / o / u) !nucleus`.
    // The lookahead bound is the candidate, which reaches past this vowel.
    if vowel_production_end(nuclei, vowel_start, context_end) != Some(vowel_start + 1)
        || vowel_start + 1 > y_index
    {
        return None;
    }
    Some((vowel_start, vowel_start + 1))
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.iter().all(|end| *end > index && *end <= nuclei.chars.len()))]
fn y_rafsi_ends(nuclei: NucleusLookahead<'_>, index: usize) -> Vec<usize> {
    let chars = nuclei.chars;
    let mut ends = Vec::new();
    for base_end in long_rafsi_ends(nuclei, index)
        .into_iter()
        .chain(cvc_rafsi_end(nuclei, index))
    {
        if chars.get(base_end).is_some_and(|value| is_y(*value)) {
            ends.push(optional_rafsi_h_end(nuclei, base_end + 1, chars.len()));
        }
    }
    ends
}

#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
fn is_cultural_rafsi_slice(chars: &[char], start: usize, end: usize) -> bool {
    if end <= start {
        return false;
    }
    let Some(base_end) = rafsi_hyphen_start(chars, start, end) else {
        return false;
    };
    let base = &chars[start..base_end];
    (base.len() == 5
        && initial_pair_chars(base[0], base[1])
        && is_vowel(base[2])
        && is_vowel(base[3])
        && is_consonant(base[4]))
        || (base.len() == 6
            && initial_pair_chars(base[0], base[1])
            && is_vowel(base[2])
            && base[3] == '\''
            && is_vowel(base[4])
            && is_consonant(base[5]))
}

#[requires(start <= end && end <= chars.len())]
#[ensures(ret.is_none_or(|index| start < index && index < end))]
fn rafsi_hyphen_start(chars: &[char], start: usize, end: usize) -> Option<usize> {
    (start + 1..end).find(|index| is_rafsi_hyphen_start(chars, *index))
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn y_rafsi_slice(nuclei: NucleusLookahead<'_>, start: usize, end: usize) -> bool {
    long_rafsi_ends(nuclei, start)
        .into_iter()
        .chain(cvc_rafsi_end(nuclei, start))
        .any(|base_end| rafsi_hyphen_end(nuclei, base_end) == Some(end))
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.iter().all(|end| *end > index && *end <= nuclei.chars.len()))]
fn y_less_rafsi_ends(nuclei: NucleusLookahead<'_>, index: usize) -> Vec<usize> {
    let chars = nuclei.chars;
    if !y_rafsi_ends(nuclei, index).is_empty() || !hy_rafsi_ends(nuclei, index).is_empty() {
        return Vec::new();
    }

    let mut ends = Vec::new();
    if let Some(end) = cvc_rafsi_end(nuclei, index) {
        ends.push(end);
    }
    if let Some(end) = ccv_rafsi_end(nuclei, index) {
        ends.push(end);
    }
    ends.extend(initial_cvv_rafsi_ends(nuclei, index));
    ends.retain(|end| chars.get(*end) != Some(&'\''));
    ends
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn hy_rafsi_slice(nuclei: NucleusLookahead<'_>, start: usize, end: usize) -> bool {
    hy_rafsi_ends(nuclei, start)
        .into_iter()
        .any(|hy_rafsi_end| hy_rafsi_end == end)
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.iter().all(|end| *end > index && *end <= nuclei.chars.len()))]
fn hy_rafsi_ends(nuclei: NucleusLookahead<'_>, index: usize) -> Vec<usize> {
    let chars = nuclei.chars;
    let mut ends = Vec::new();
    for base_end in long_rafsi_ends(nuclei, index) {
        if chars.get(base_end).is_some_and(|value| is_vowel(*value))
            && let Some(end) = hy_rafsi_hyphen_end(nuclei, base_end + 1)
        {
            ends.push(end);
        }
    }
    for base_end in ccv_rafsi_end(nuclei, index)
        .into_iter()
        .chain(cvv_rafsi_base_ends(nuclei, index))
    {
        if let Some(end) = hy_rafsi_hyphen_end(nuclei, base_end) {
            ends.push(end);
        }
    }
    ends
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|end| end > index && end <= nuclei.chars.len()))]
fn rafsi_hyphen_end(nuclei: NucleusLookahead<'_>, index: usize) -> Option<usize> {
    let chars = nuclei.chars;
    if chars.get(index).is_some_and(|value| is_y(*value)) {
        Some(optional_rafsi_h_end(nuclei, index + 1, chars.len()))
    } else {
        None
    }
}

#[requires(index <= limit && limit <= nuclei.chars.len())]
#[ensures(ret >= index && ret <= limit)]
fn optional_rafsi_h_end(nuclei: NucleusLookahead<'_>, index: usize, limit: usize) -> usize {
    let chars = nuclei.chars;
    // `h <- comma* ['h] &nucleus`. The apostrophe counts only when a nucleus follows.
    let Some(apostrophe_at) = nuclei.next(index) else {
        return index;
    };
    if apostrophe_at >= limit || chars[apostrophe_at] != '\'' {
        return index;
    }
    if nuclei.starts(apostrophe_at + 1) {
        return apostrophe_at + 1;
    }
    index
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|end| end > index && end <= nuclei.chars.len()))]
fn hy_rafsi_hyphen_end(nuclei: NucleusLookahead<'_>, index: usize) -> Option<usize> {
    let chars = nuclei.chars;
    // The first apostrophe of `hy` takes `y` as its nucleus. `klama'ybra` is the case.
    // The second apostrophe still uses `optional_rafsi_h_end`.
    if chars.get(index) == Some(&'\'') && chars.get(index + 1).is_some_and(|value| is_y(*value)) {
        Some(optional_rafsi_h_end(nuclei, index + 2, chars.len()))
    } else {
        None
    }
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.iter().all(|end| *end > index && *end <= nuclei.chars.len()))]
fn long_rafsi_ends(nuclei: NucleusLookahead<'_>, index: usize) -> Vec<usize> {
    let chars = nuclei.chars;
    let mut ends = Vec::new();
    if index + 4 <= chars.len()
        && initial_pair_chars(chars[index], chars[index + 1])
        && vowel_production_end(nuclei, index + 2, chars.len()) == Some(index + 3)
        && is_consonant(chars[index + 3])
    {
        ends.push(index + 4);
    }
    if index + 4 <= chars.len()
        && is_consonant(chars[index])
        && vowel_production_end(nuclei, index + 1, chars.len()) == Some(index + 2)
        && is_consonant(chars[index + 2])
        && is_consonant(chars[index + 3])
    {
        ends.push(index + 4);
    }
    ends
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|end| end > index && end <= nuclei.chars.len()))]
fn cvc_rafsi_end(nuclei: NucleusLookahead<'_>, index: usize) -> Option<usize> {
    let chars = nuclei.chars;
    // CVC_rafsi <- consonant unstressed_vowel consonant
    // unstressed_vowel uses vowel, so the letter needs !nucleus.
    // The following consonant is not a nucleus. The bound is the whole buffer.
    (index + 3 <= chars.len()
        && is_consonant(chars[index])
        && vowel_production_end(nuclei, index + 1, chars.len()) == Some(index + 2)
        && is_consonant(chars[index + 2]))
    .then_some(index + 3)
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|end| end > index && end <= nuclei.chars.len()))]
fn ccv_rafsi_end(nuclei: NucleusLookahead<'_>, index: usize) -> Option<usize> {
    let chars = nuclei.chars;
    // CCV_rafsi <- initial_pair unstressed_vowel
    // vowel <- (a / e / i / o / u) !nucleus
    // `flai` fails: `a` is followed by `i`, and `ai` is a nucleus.
    // The bound is this buffer, not the third letter.
    (index + 3 <= chars.len()
        && initial_pair_chars(chars[index], chars[index + 1])
        && vowel_production_end(nuclei, index + 2, chars.len()) == Some(index + 3))
    .then_some(index + 3)
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.iter().all(|end| *end > index && *end <= nuclei.chars.len()))]
fn cvv_rafsi_ends(nuclei: NucleusLookahead<'_>, index: usize) -> Vec<usize> {
    cvv_rafsi_base_ends(nuclei, index)
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.iter().all(|end| *end > index && *end <= nuclei.chars.len()))]
fn initial_cvv_rafsi_ends(nuclei: NucleusLookahead<'_>, index: usize) -> Vec<usize> {
    let chars = nuclei.chars;
    let mut ends = Vec::new();
    for base_end in cvv_rafsi_base_ends(nuclei, index) {
        if let Some(end) = r_hyphen_end(chars, base_end).or_else(|| n_hyphen_end(chars, base_end)) {
            ends.push(end);
        }
        ends.push(base_end);
    }
    ends
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.iter().all(|end| *end > index && *end <= nuclei.chars.len()))]
fn cvv_rafsi_base_ends(nuclei: NucleusLookahead<'_>, index: usize) -> Vec<usize> {
    let chars = nuclei.chars;
    let mut ends = Vec::new();
    if index < chars.len() && is_consonant(chars[index]) {
        ends.extend(vowel_pair_ends(nuclei, index + 1));
    }
    ends
}

#[requires(start < end && end <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|hyphen_start| start < hyphen_start && hyphen_start < end))]
fn cvv_rafsi_hyphen_start_for_initial_end(
    nuclei: NucleusLookahead<'_>,
    start: usize,
    end: usize,
) -> Option<usize> {
    let chars = nuclei.chars;
    cvv_rafsi_base_ends(nuclei, start)
        .into_iter()
        .find(|base_end| {
            r_hyphen_end(chars, *base_end) == Some(end)
                || n_hyphen_end(chars, *base_end) == Some(end)
        })
}

#[requires(index <= chars.len())]
#[ensures(ret.is_none_or(|end| end == index + 1 && end <= chars.len()))]
fn r_hyphen_end(chars: &[char], index: usize) -> Option<usize> {
    (chars.get(index) == Some(&'r')
        && chars
            .get(index + 1)
            .is_some_and(|value| is_consonant(*value)))
    .then_some(index + 1)
}

#[requires(index <= chars.len())]
#[ensures(ret.is_none_or(|end| end == index + 1 && end <= chars.len()))]
fn n_hyphen_end(chars: &[char], index: usize) -> Option<usize> {
    (chars.get(index) == Some(&'n') && chars.get(index + 1) == Some(&'r')).then_some(index + 1)
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.iter().all(|end| *end > index && *end <= nuclei.chars.len()))]
fn vowel_pair_ends(nuclei: NucleusLookahead<'_>, index: usize) -> Vec<usize> {
    let chars = nuclei.chars;
    // CVV_rafsi uses unstressed_vowel h unstressed_vowel, or unstressed_diphthong.
    // Both vowel and diphthong stop before a following nucleus.
    let mut ends = Vec::new();
    let limit = chars.len();
    if vowel_production_end(nuclei, index, limit) == Some(index + 1)
        && chars.get(index + 1) == Some(&'\'')
        && vowel_production_end(nuclei, index + 2, limit) == Some(index + 3)
    {
        ends.push(index + 3);
    }
    if diphthong_production_end(nuclei, index, limit) == Some(index + 2) {
        ends.push(index + 2);
    }
    ends
}

#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
fn is_gismu_slice(chars: &[char], start: usize, end: usize) -> bool {
    end > start && is_gismu_chars(&chars[start..end])
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn is_unaccented_short_final_rafsi_slice(
    nuclei: NucleusLookahead<'_>,
    start: usize,
    end: usize,
) -> bool {
    let chars = nuclei.chars;
    // final_syllable <- onset !y !stressed nucleus
    // short_final_rafsi is that one syllable: consonant plus diphthong, or
    // an initial pair plus a vowel.
    // A capital or acute nucleus is not a short final. `klá` keeps the
    // stressed rafsi in front of it, and the tail stays a failure.
    // CV'V is two syllables. It is CVV_final_rafsi, not a short final.
    is_short_final_rafsi_slice(nuclei, start, end)
        && !syllable_has_explicit_stress(chars, start, end)
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn is_short_final_rafsi_slice(nuclei: NucleusLookahead<'_>, start: usize, end: usize) -> bool {
    let chars = nuclei.chars;
    if start >= end {
        return false;
    }
    // short_final_rafsi <- &final_syllable (consonant diphthong / initial_pair vowel)
    // `end` is the candidate bound. The vowel or diphthong reads through it.
    if end == start + 3
        && is_consonant(chars[start])
        && diphthong_production_end(nuclei, start + 1, end) == Some(start + 3)
    {
        return true;
    }
    end == start + 3
        && initial_pair_chars(chars[start], chars[start + 1])
        && vowel_production_end(nuclei, start + 2, end) == Some(start + 3)
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn is_cvv_final_rafsi_slice(nuclei: NucleusLookahead<'_>, start: usize, end: usize) -> bool {
    let chars = nuclei.chars;
    if start >= end || !is_consonant(chars[start]) {
        return false;
    }
    vowel_pair_ends(nuclei, start + 1)
        .into_iter()
        .any(|vowel_end| vowel_end == end)
}

#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
fn is_fuhivla_shape_slice(chars: &[char], start: usize, end: usize) -> bool {
    let cache = MorphologyRecognitionCache::new(chars);
    is_fuhivla_shape_slice_with_cache(start, end, &cache)
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn is_fuhivla_shape_slice_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    is_fuhivla_shape_slice_with_y_policy_with_cache(start, end, false, cache)
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn fuhivla_shape_slice_rejected_by_y_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    start < end
        && cache.ranges().y_count(start, end) > 0
        && is_fuhivla_shape_slice_with_y_policy_with_cache(start, end, true, cache)
}

/// A test of the BPFK borrowing shape.
///
/// The variants follow the order in which
/// `borrowing_shape_failure_with_y_policy_with_cache` runs its tests. That
/// order matters, because some tests call back into the same grammar: a later
/// test runs only when every earlier test passed.
#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum BorrowingShapeRule {
    /// A borrowing has at least four letters.
    MinimumLength,
    /// A borrowing ends in a vowel nucleus.
    FinalVowel,
    /// A borrowing has at least two vowel nuclei.
    TwoVowelNuclei,
    /// A borrowing has no `y`, unless the query permits one.
    NoY,
    /// Two vowel nuclei do not meet with nothing between them.
    NoVowelHiatus,
    /// The spelling matches the borrowing grammar (the BPFK `fuhivla`
    /// production).
    BorrowingGrammar,
    /// The spelling does not read as a string of rafsi.
    NoRafsiString,
    /// The spelling is not a slinku'i: a cmavo before it would not make a
    /// lujvo.
    NoSlinkuhi,
    /// No cmavo breaks off the start of the spelling.
    NoCmavoPrefix,
    /// The spelling does not start with a rafsi that continues as a lujvo.
    NoInitialRafsiContinuation,
    /// A spelling that starts with a vowel passes the vowel-initial rule.
    VowelInitialShape,
    /// The spelling starts with a valid word onset.
    Onset,
    /// A borrowing has a consonant pair.
    ConsonantCluster,
    /// The spelling does not end in a cmavo.
    NoCmavoTail,
}

impl BorrowingShapeRule {
    /// The rule, as a short phrase for a diagnostic.
    #[requires(true)]
    #[ensures(!ret.is_empty())]
    pub fn description(self) -> &'static str {
        match self {
            Self::MinimumLength => "a borrowing has at least four letters",
            Self::FinalVowel => "a borrowing ends in a vowel",
            Self::TwoVowelNuclei => "a borrowing has at least two vowel nuclei",
            Self::NoY => "a borrowing has no `y`",
            Self::NoVowelHiatus => "a borrowing has no vowel hiatus",
            Self::BorrowingGrammar => "a borrowing matches the borrowing grammar",
            Self::NoRafsiString => "a borrowing does not read as a string of rafsi",
            Self::NoSlinkuhi => "a borrowing is not a slinku'i",
            Self::NoCmavoPrefix => "no cmavo breaks off the start of a borrowing",
            Self::NoInitialRafsiContinuation => {
                "a borrowing does not start with a rafsi that continues as a lujvo"
            }
            Self::VowelInitialShape => "a vowel-initial borrowing passes the vowel-initial rule",
            Self::Onset => "a borrowing starts with a valid onset",
            Self::ConsonantCluster => "a borrowing has a consonant pair",
            Self::NoCmavoTail => "a borrowing does not end in a cmavo",
        }
    }
}

/// The first borrowing rule that a span fails. A vowel hiatus keeps the
/// character offset of the hiatus in the spelling.
#[invariant(offset.is_some() == (*rule == BorrowingShapeRule::NoVowelHiatus))]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct BorrowingShapeFailure {
    pub rule: BorrowingShapeRule,
    pub offset: Option<usize>,
}

impl BorrowingShapeFailure {
    #[requires(rule != BorrowingShapeRule::NoVowelHiatus)]
    #[ensures(ret.rule == rule && ret.offset.is_none())]
    fn without_offset(rule: BorrowingShapeRule) -> Self {
        new!(BorrowingShapeFailure { rule, offset: None })
    }
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn is_fuhivla_shape_slice_with_y_policy_with_cache(
    start: usize,
    end: usize,
    allows_y: bool,
    cache: &MorphologyRecognitionCache,
) -> bool {
    borrowing_shape_failure_with_y_policy_with_cache(start, end, allows_y, cache)
        .is_some_and(|result| result.is_ok())
}

/// The final borrowing body test of `recognize_piece`, with the failed guard.
///
/// `None` means that the cache was cancelled, so no verdict exists. The
/// caller must not report a failure then.
#[requires(start <= end && end <= cache.char_count())]
#[ensures(ret.is_some() || cache.is_cancelled_uninstrumented())]
pub(crate) fn borrowing_shape_failure_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> Option<Result<(), BorrowingShapeFailure>> {
    borrowing_shape_failure_with_y_policy_with_cache(start, end, false, cache)
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn borrowing_shape_failure_with_y_policy_with_cache(
    start: usize,
    end: usize,
    allows_y: bool,
    cache: &MorphologyRecognitionCache,
) -> Option<Result<(), BorrowingShapeFailure>> {
    let chars = cache.chars();
    if cache.is_cancelled() {
        return None;
    }
    let nuclei = cache.nuclei();

    if let Some(result) = cache.fuhivla_shape_y(start, end, allows_y) {
        return Some(result);
    }
    // The checks stay in the original order. Each one can call back into this
    // cycle, so a later check must not run when an earlier check already failed.
    let result = if end <= start || end - start < 4 {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::MinimumLength,
        ))
    } else if !ends_with_vocalic_nucleus(chars, start, end) {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::FinalVowel,
        ))
    } else if !cache.has_two_vocalic_nuclei(start, end) {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::TwoVowelNuclei,
        ))
    } else if !allows_y && cache.ranges().y_count(start, end) > 0 {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::NoY,
        ))
    } else if let Some(event) =
        word_shape::ShapeIndex::first(cache, start, end, word_shape::ShapeEventKind::VowelHiatus)
    {
        Err(new!(BorrowingShapeFailure {
            rule: BorrowingShapeRule::NoVowelHiatus,
            offset: Some(event.start),
        }))
    } else if !parse_fuhivla_shape_with_cache(start, end, cache) {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::BorrowingGrammar,
        ))
    } else if rafsi_string_slice_for_lookahead_with_cache(start, end, end, cache) {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::NoRafsiString,
        ))
    } else if slinkuhi_slice_with_cache(start, end, cache) {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::NoSlinkuhi,
        ))
    } else if has_blocking_cmavo_prefix_slice_with_cache(start, end, cache) {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::NoCmavoPrefix,
        ))
    } else if invalid_initial_rafsi_continuation(nuclei, start, end) {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::NoInitialRafsiContinuation,
        ))
    } else if invalid_vowel_initial_fuhivla_shape_with_cache(start, end, cache) {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::VowelInitialShape,
        ))
    } else if !starts_with_valid_word_onset(chars, start) {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::Onset,
        ))
    } else if !(cache.ranges().has_consonant(start, end)
        && cache.ranges().has_consonant_pair(start, end))
    {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::ConsonantCluster,
        ))
    } else if cmavo_tail::form(cache, start, end, end).is_some() {
        Err(BorrowingShapeFailure::without_offset(
            BorrowingShapeRule::NoCmavoTail,
        ))
    } else {
        Ok(())
    };
    // A check that saw the flag can return a false failure. Such a value is
    // not a verdict: `record_fuhivla_shape_y` does not store it, and the
    // caller sees no result.
    if cache.is_cancelled() {
        return None;
    }
    cache.record_fuhivla_shape_y(start, end, allows_y, result);
    Some(result)
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn has_blocking_cmavo_prefix_slice_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    if start >= end {
        return false;
    }
    cmavo_word_slice_with_cache(start, end, cache)
}

#[cfg(test)]
#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
fn lojban_word_slice(chars: &[char], start: usize, end: usize) -> bool {
    let cache = MorphologyRecognitionCache::new(chars);
    lojban_word_slice_with_cache(start, end, &cache)
}

#[cfg(test)]
#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn lojban_word_slice_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    word_continuations::recognize(
        cache,
        word_continuations::Query::word(start, end, word_continuations::WordMode::Whole),
    )
}

#[cfg(test)]
#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
fn cmavo_word_slice(chars: &[char], start: usize, end: usize) -> bool {
    let cache = MorphologyRecognitionCache::new(chars);
    cmavo_word_slice_with_cache(start, end, &cache)
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn cmavo_word_slice_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    word_continuations::recognize(
        cache,
        word_continuations::Query::cmavo(start, end, word_continuations::WordMode::Whole),
    )
}

#[cfg(test)]
#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
fn brivla_word_slice(chars: &[char], start: usize, end: usize) -> bool {
    let cache = MorphologyRecognitionCache::new(chars);
    brivla_word_slice_with_cache(start, end, &cache)
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn brivla_word_slice_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    if cache.is_cancelled() {
        return false;
    }

    if let Some(result) = cache.brivla_word(start, end) {
        return result;
    }
    let result = !cmavo_word_slice_with_cache(start, end, cache)
        && (is_gismu_slice(chars, start, end)
            || is_lujvo_slice_with_cache(start, end, cache)
            || is_fuhivla_shape_slice_with_cache(start, end, cache));
    cache.record_brivla_word(start, end, result);
    result
}

#[cfg(test)]
#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
fn is_lujvo_slice(chars: &[char], start: usize, end: usize) -> bool {
    let cache = MorphologyRecognitionCache::new(chars);
    is_lujvo_slice_with_cache(start, end, &cache)
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn is_lujvo_slice_with_cache(start: usize, end: usize, cache: &MorphologyRecognitionCache) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    if let Some(result) = cache.lujvo_slice(start, end) {
        return result;
    }
    let result = cache.ranges().allows_lujvo(start, end)
        && !cmavo_word_slice_with_cache(start, end, cache)
        && !is_fuhivla_shape_slice_with_cache(start, end, cache)
        && lujvo_from_until_with_cache(start, end, false, cache);
    cache.record_lujvo_slice(start, end, result);
    result
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
pub(crate) fn is_cmevla_slice(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    cache.chars()[start..end]
        .last()
        .is_some_and(|&last| is_consonant(last))
        && !word_shape::blocks(cache, start, end)
}

/// Test the last letter of a span without commas.
///
/// The BPFK brivla rules end in a vowel or diphthong. The final letter comes
/// from gismu, fuhivla's final-syllable, or a final rafsi in brivla-core.
#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
pub(crate) fn ends_with_vocalic_nucleus(chars: &[char], start: usize, end: usize) -> bool {
    start < end
        && chars
            .get(end - 1)
            .is_some_and(|value| is_vowel(*value) || matches!(*value, 'ĭ' | 'ŭ'))
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn fresh_has_two_vocalic_nuclei(nuclei: NucleusLookahead<'_>, start: usize, end: usize) -> bool {
    let mut found_one = false;
    let mut index = start;
    while index < end {
        let nucleus_end = nuclei
            .diphthong_end(index, nuclei.chars.len())
            .map(|(_, end)| end)
            .filter(|&nucleus_end| nucleus_end <= end)
            .or_else(|| nuclei.single_end(index, nuclei.chars.len()));
        if let Some(nucleus_end) = nucleus_end {
            if found_one {
                return true;
            }
            found_one = true;
            index = nucleus_end;
        } else {
            index += 1;
        }
    }
    false
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn invalid_initial_rafsi_continuation(
    nuclei: NucleusLookahead<'_>,
    start: usize,
    end: usize,
) -> bool {
    let prefix_end = cvc_rafsi_end(nuclei, start).or_else(|| ccv_rafsi_end(nuclei, start));
    let Some(prefix_end) = prefix_end else {
        return false;
    };
    bad_lujvo_prefix_continuation(nuclei, prefix_end, end)
}

#[requires(index <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn bad_lujvo_prefix_continuation(nuclei: NucleusLookahead<'_>, index: usize, end: usize) -> bool {
    let chars = nuclei.chars;
    if index >= end {
        return false;
    }
    // A glide after this `r` stays on the experimental consonant-glide warning.
    // Camxes rejects that glide by `r <- comma* [rR] !h !glide !r`.
    // `kanria` is the case. The continuation is `r` and then a glide.
    // `starts_cgv_sequence` would reject it, so the warning would not run.
    // `kanrtlti` does not use this return. There `tl` is a consonantal syllable.
    // The onset parser already bans `tl` as an onset.
    if chars[index] == 'r' {
        return false;
    }
    // A consonant and then a glide matches `!glide` on that consonant.
    // `glide <- (i / u) &nucleus`.
    // `j` or `g` before that glide is the same test. `cmajria` and `cmagnia`
    // take the warning. `cmajriti` and `cmagniti` have a vowel, not a glide.
    starts_cgv_sequence(nuclei, index, end)
}

#[requires(index <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn starts_cgv_sequence(nuclei: NucleusLookahead<'_>, index: usize, end: usize) -> bool {
    index < end && is_consonant(nuclei.chars[index]) && nuclei.glide(index + 1)
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn invalid_vowel_initial_fuhivla_shape_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    let chars = cache.chars();
    if cache.is_cancelled() {
        return false;
    }

    chars
        .get(start)
        .is_some_and(|value| is_vowel(*value) || matches!(value, 'ĭ' | 'ŭ'))
        && !parse_fuhivla_shape_with_cache(start, end, cache)
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn parse_fuhivla_shape_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    if let Some(result) = cache.fuhivla_shape(start, end) {
        return result;
    }
    let result = parse_fuhivla_shape_with_head_policy_with_cache(
        start,
        end,
        FuhivlaHeadPolicy::Standard,
        cache,
    ) || parse_experimental_cgv_fuhivla_shape_with_cache(start, end, cache);
    cache.record_fuhivla_shape(start, end, result);
    result
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn parse_experimental_cgv_fuhivla_shape_with_cache(
    start: usize,
    end: usize,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    if let Some(result) = cache.experimental_cgv(start, end) {
        return result;
    }
    let result = word_shape::ShapeIndex::first(cache, start, end, word_shape::ShapeEventKind::Cgv)
        .is_some()
        && parse_fuhivla_shape_with_head_policy_with_cache(
            start,
            end,
            FuhivlaHeadPolicy::ExperimentalCgv,
            cache,
        );
    cache.record_experimental_cgv(start, end, result);
    result
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
fn parse_fuhivla_shape_with_head_policy_with_cache(
    start: usize,
    end: usize,
    head_policy: FuhivlaHeadPolicy,
    cache: &MorphologyRecognitionCache,
) -> bool {
    if cache.is_cancelled() {
        return false;
    }

    if let Some(result) = cache.fuhivla_head_policy(start, end, head_policy) {
        return result;
    }
    let head = match head_policy {
        FuhivlaHeadPolicy::Standard => heads::HeadKind::Fuhivla,
        FuhivlaHeadPolicy::ExperimentalCgv => heads::HeadKind::Brivla,
    };
    let result = heads::accepts(
        cache,
        start,
        end,
        end,
        head,
        heads::HeadTailKind::FuhivlaCore,
    );
    cache.record_fuhivla_head_policy(start, end, head_policy, result);
    result
}

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum FuhivlaHeadPolicy {
    Standard,
    ExperimentalCgv,
}

#[requires(index <= context_end && context_end <= nuclei.chars.len())]
#[ensures(true)]
fn fresh_stress_tail_reaches_boundary(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    context_end: usize,
) -> bool {
    let chars = nuclei.chars;
    let mut after_h = vec![index];
    if index < context_end && chars.get(index) == Some(&'\'') {
        after_h.push(index + 1);
    }
    after_h.into_iter().any(|cursor| {
        let mut after_y = vec![cursor];
        if cursor < context_end && chars.get(cursor).is_some_and(|value| is_y(*value)) {
            after_y.push(cursor + 1);
        }
        after_y.into_iter().any(|syllable_start| {
            syllable_ends(nuclei, syllable_start, context_end, context_end)
                .into_iter()
                .any(|syllable_end| syllable_end == context_end)
        })
    })
}

#[cfg(test)]
#[requires(index <= span_end && span_end <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(ret.iter().all(|syllable_end| *syllable_end > index && *syllable_end <= span_end))]
fn unstressed_syllable_ends_for_fuhivla(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    span_end: usize,
    lookahead_end: usize,
) -> Vec<usize> {
    let chars = nuclei.chars;
    let mut ends: Vec<usize> = syllable_ends(nuclei, index, span_end, lookahead_end)
        .into_iter()
        .filter(|syllable_end| {
            !syllable_has_explicit_stress(chars, index, *syllable_end)
                && !stressed_syllable_has_implicit_stress(nuclei, *syllable_end, lookahead_end)
        })
        .collect();
    ends.extend(consonantal_syllable_ends(
        nuclei,
        index,
        span_end,
        lookahead_end,
    ));
    ends.sort_unstable();
    ends.dedup();
    ends
}

#[cfg(test)]
#[requires(index <= span_end && span_end <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(ret.iter().all(|syllable_end| *syllable_end > index && *syllable_end <= span_end))]
fn stressed_syllable_ends_for_fuhivla(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    span_end: usize,
    lookahead_end: usize,
) -> Vec<usize> {
    let chars = nuclei.chars;
    syllable_ends(nuclei, index, span_end, lookahead_end)
        .into_iter()
        .filter(|syllable_end| {
            syllable_has_explicit_stress(chars, index, *syllable_end)
                || stressed_syllable_has_implicit_stress(nuclei, *syllable_end, lookahead_end)
        })
        .collect()
}

#[cfg(test)]
#[requires(syllable_end <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(true)]
fn stressed_syllable_has_implicit_stress(
    nuclei: NucleusLookahead<'_>,
    syllable_end: usize,
    lookahead_end: usize,
) -> bool {
    count_recognition_work!(ImplicitStress, Evaluate);
    // Camxes: stressed_syllable <- &stressed syllable / syllable &stress.
    // stress <- (consonant / glide)* h? y? syllable pause.
    // `lookahead_end` is that pause. The coda stays in this syllable.
    // The tail is one final syllable, or consonantal syllables and then one
    // final syllable. `h? y?` covers an apostrophe or a y before that syllable.
    if final_syllable_slice(nuclei, syllable_end, lookahead_end) {
        return true;
    }
    if consonantal_syllable_ends(nuclei, syllable_end, lookahead_end, lookahead_end)
        .into_iter()
        .any(|next| {
            next > syllable_end && consonantal_chain_then_final(nuclei, next, lookahead_end)
        })
    {
        return true;
    }
    stress_tail_through_hyphen(nuclei, syllable_end, lookahead_end)
}

#[requires(syllable_end <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(true)]
fn stress_tail_through_hyphen(
    nuclei: NucleusLookahead<'_>,
    syllable_end: usize,
    lookahead_end: usize,
) -> bool {
    let chars = nuclei.chars;
    // `(consonant / glide)* h? y? syllable pause`, and the tail uses `h` or `y`.
    let mut cursors = vec![syllable_end];
    let mut seen = HashSet::from([syllable_end]);
    let mut read = 0;
    while read < cursors.len() {
        count_recognition_work!(HyphenStressTail, Evaluate);
        let cursor = cursors[read];
        read += 1;
        if cursor < lookahead_end && is_consonant(chars[cursor]) {
            let next = cursor + 1;
            if seen.insert(next) {
                cursors.push(next);
            }
        }
        if let Some(glide_end) = parse_glide_end(nuclei, cursor)
            && glide_end <= lookahead_end
            && seen.insert(glide_end)
        {
            cursors.push(glide_end);
        }
    }
    cursors
        .into_iter()
        .any(|cursor| hyphen_then_final_syllable(nuclei, cursor, lookahead_end))
}

#[requires(index <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(true)]
fn hyphen_then_final_syllable(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    lookahead_end: usize,
) -> bool {
    let chars = nuclei.chars;
    let mut syllable_starts = Vec::new();
    if index < lookahead_end && chars[index] == '\'' {
        let after_h = index + 1;
        syllable_starts.push(after_h);
        if after_h < lookahead_end && chars.get(after_h).is_some_and(|value| is_y(*value)) {
            syllable_starts.push(after_h + 1);
        }
    } else if index < lookahead_end && chars.get(index).is_some_and(|value| is_y(*value)) {
        syllable_starts.push(index + 1);
    } else {
        return false;
    }
    syllable_starts.into_iter().any(|syllable_start| {
        syllable_start <= lookahead_end
            && syllable_ends(nuclei, syllable_start, lookahead_end, lookahead_end)
                .into_iter()
                .any(|syllable_end| syllable_end == lookahead_end)
    })
}

#[cfg(test)]
#[requires(index <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn consonantal_chain_then_final(nuclei: NucleusLookahead<'_>, index: usize, end: usize) -> bool {
    count_recognition_work!(ConsonantalChain, Evaluate);
    if final_syllable_slice(nuclei, index, end) {
        return true;
    }
    consonantal_syllable_ends(nuclei, index, end, end)
        .into_iter()
        .any(|next| next > index && consonantal_chain_then_final(nuclei, next, end))
}

#[requires(start <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn final_syllable_slice(nuclei: NucleusLookahead<'_>, start: usize, end: usize) -> bool {
    let mut onsets = Vec::new();
    append_brivla_onset_ends_unsorted(nuclei, start, &mut onsets);
    // Only inspect stress if an onset and one nucleus fill the span.
    onsets.into_iter().any(|at| {
        !nuclei.chars.get(at).is_some_and(|&value| is_y(value))
            && has_parse_nucleus_end(nuclei, at, end)
    }) && !syllable_has_explicit_stress(nuclei.chars, start, end)
}

#[requires(index <= span_end && span_end <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(ret.iter().all(|syllable_end| *syllable_end > index && *syllable_end <= span_end))]
fn syllable_ends(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    span_end: usize,
    lookahead_end: usize,
) -> Vec<usize> {
    count_recognition_work!(SyllableEnds, Evaluate);
    let chars = nuclei.chars;
    let mut ends = Vec::new();
    let mut onset_ends = Vec::with_capacity(6);
    let mut nucleus_ends = Vec::with_capacity(2);
    append_brivla_onset_ends_unsorted(nuclei, index, &mut onset_ends);
    for onset_end in onset_ends.iter().copied() {
        if chars.get(onset_end).is_some_and(|value| is_y(*value)) {
            continue;
        }
        nucleus_ends.clear();
        append_parse_nucleus_ends(nuclei, onset_end, &mut nucleus_ends);
        for nucleus_end in nucleus_ends.iter().copied() {
            // syllable <- onset !y nucleus coda?
            // The nucleus is inside the span. Coda lookahead reads further.
            if nucleus_end <= span_end {
                ends.push(nucleus_end);
                ends.extend(coda_ends(nuclei, nucleus_end, span_end, lookahead_end));
            }
        }
    }
    ends.sort_unstable();
    ends.dedup();
    ends
}

/// Syllable and coda flags at one index.
///
/// All flags are false at `end`. A consonant whose next character
/// is inside the span and whose onset check fails depends on the next index.
/// Every other index is closed: the onset check is bounded, and the flags do
/// not read further. The walk therefore stops at the end of that run.
#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct SyllableFlags {
    starts_any: bool,
    coda_before_syllable: bool,
    has_nonempty_coda: bool,
}

#[requires(index <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(true)]
fn syllable_flags_at(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    lookahead_end: usize,
) -> SyllableFlags {
    let chars = nuclei.chars;
    let end = lookahead_end;
    if index >= end {
        return SyllableFlags {
            starts_any: false,
            coda_before_syllable: false,
            has_nonempty_coda: false,
        };
    }
    let mut pending = Vec::new();
    let mut cursor = index;
    let terminal = loop {
        if cursor >= end {
            break SyllableFlags {
                starts_any: false,
                coda_before_syllable: false,
                has_nonempty_coda: false,
            };
        }
        recognition_cache::note_syllable_step();
        count_recognition_work!(SyllableFlags, Evaluate);
        let onset = brivla_onset_has_nucleus_end_at_or_before(nuclei, cursor, end);
        let consonant = is_consonant(chars[cursor]);
        let next_inside = cursor + 1 < end;
        if !consonant || onset || !next_inside {
            break SyllableFlags {
                starts_any: onset,
                coda_before_syllable: false,
                has_nonempty_coda: coda_reaches_pause(chars, cursor, end),
            };
        }
        pending.push(cursor);
        cursor += 1;
    };
    let mut next_flags = terminal;
    for source in pending.into_iter().rev() {
        count_recognition_work!(SyllableFlags, Follow);
        let next_is_syllabic = is_syllabic(chars[source + 1]);
        let consonantal = next_is_syllabic && next_flags.has_nonempty_coda;
        let starts_any = consonantal;
        next_flags = SyllableFlags {
            starts_any: starts_any,
            coda_before_syllable: !starts_any && next_flags.starts_any,
            has_nonempty_coda: (!starts_any && next_flags.starts_any)
                || coda_reaches_pause(chars, source, end),
        };
    }
    next_flags
}

#[requires(index <= span_end && span_end <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(ret.iter().all(|syllable_end| *syllable_end > index && *syllable_end <= span_end))]
fn consonantal_syllable_ends(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    span_end: usize,
    lookahead_end: usize,
) -> Vec<usize> {
    let chars = nuclei.chars;
    if index >= span_end
        || !is_consonant(chars[index])
        || !chars
            .get(index + 1)
            .is_some_and(|value| is_syllabic(*value))
    {
        return Vec::new();
    }
    // The final coda can contain two consonants. Its boundary remains the
    // real pause, even when this production has a shorter consumption span.
    coda_ends(nuclei, index + 1, span_end, lookahead_end)
        .into_iter()
        .filter(|end| *end > index + 1)
        .collect()
}

#[requires(index <= end && end <= chars.len())]
#[ensures(true)]
fn coda_reaches_pause(chars: &[char], index: usize, end: usize) -> bool {
    match &chars[index..end] {
        [consonant] => is_consonant(*consonant),
        [syllabic, consonant] => is_syllabic(*syllabic) && is_consonant(*consonant),
        _ => false,
    }
}

#[requires(index <= span_end && span_end <= lookahead_end && lookahead_end <= nuclei.chars.len())]
#[ensures(ret.iter().all(|coda_end| *coda_end >= index && *coda_end <= span_end))]
fn coda_ends(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    span_end: usize,
    lookahead_end: usize,
) -> Vec<usize> {
    let chars = nuclei.chars;
    let mut ends = Vec::with_capacity(2);
    ends.push(index);
    // coda <- !any_syllable consonant &any_syllable / syllabic? consonant? &pause
    // The consonant stays in the span. Both syllable tests read to the lookahead.
    if index < span_end && syllable_flags_at(nuclei, index, lookahead_end).coda_before_syllable {
        ends.push(index + 1);
    }
    // BPFK coda-before-pause: [syllabic] consonant &pause.
    // Name contexts need this branch for the real suffix's stress test.
    if span_end == lookahead_end && coda_reaches_pause(chars, index, lookahead_end) {
        ends.push(lookahead_end);
    }
    ends
}

#[cfg(test)]
#[requires(index <= end && end <= nuclei.chars.len())]
#[ensures(true)]
fn starts_any_syllable(nuclei: NucleusLookahead<'_>, index: usize, end: usize) -> bool {
    if index >= end {
        return false;
    }
    syllable_flags_at(nuclei, index, end).starts_any
}

#[requires(index <= nuclei.chars.len())]
#[requires(ends.iter().all(|end| *end <= nuclei.chars.len()))]
#[ensures(ends.iter().all(|end| *end <= nuclei.chars.len()))]
fn append_brivla_onset_ends_unsorted(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    ends: &mut Vec<usize>,
) {
    let chars = nuclei.chars;
    append_parse_onset_ends(nuclei, index, ends);
    if let Some(end) = experimental_cgv_brivla_onset_end(nuclei, index) {
        ends.push(end);
    }
    if chars.get(index) == Some(&'\'') {
        ends.push(index + 1);
    }
}

#[requires(index <= nuclei.chars.len())]
#[requires(nucleus_end <= nuclei.chars.len())]
#[ensures(true)]
fn brivla_onset_has_nucleus_end(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    nucleus_end: usize,
    skip_y_onset: bool,
) -> bool {
    let chars = nuclei.chars;
    if let Some(onset_end) = parse_glide_end(nuclei, index)
        && brivla_onset_candidate_has_nucleus_end(nuclei, onset_end, nucleus_end, skip_y_onset)
    {
        return true;
    }
    for onset_end in (index..=max_initial_end(chars, index)).rev() {
        if parse_initial_end(nuclei, index, onset_end).is_some()
            && brivla_onset_candidate_has_nucleus_end(nuclei, onset_end, nucleus_end, skip_y_onset)
        {
            return true;
        }
    }
    if let Some(onset_end) = experimental_cgv_brivla_onset_end(nuclei, index)
        && brivla_onset_candidate_has_nucleus_end(nuclei, onset_end, nucleus_end, skip_y_onset)
    {
        return true;
    }
    chars.get(index) == Some(&'\'')
        && brivla_onset_candidate_has_nucleus_end(nuclei, index + 1, nucleus_end, skip_y_onset)
}

#[requires(onset_end <= nuclei.chars.len())]
#[requires(nucleus_end <= nuclei.chars.len())]
#[ensures(true)]
fn brivla_onset_candidate_has_nucleus_end(
    nuclei: NucleusLookahead<'_>,
    onset_end: usize,
    nucleus_end: usize,
    skip_y_onset: bool,
) -> bool {
    let chars = nuclei.chars;
    (!skip_y_onset || !chars.get(onset_end).is_some_and(|value| is_y(*value)))
        && has_parse_nucleus_end(nuclei, onset_end, nucleus_end)
}

#[requires(index <= nuclei.chars.len())]
#[requires(limit <= nuclei.chars.len())]
#[ensures(true)]
fn brivla_onset_has_nucleus_end_at_or_before(
    nuclei: NucleusLookahead<'_>,
    index: usize,
    limit: usize,
) -> bool {
    let chars = nuclei.chars;
    if let Some(onset_end) = parse_glide_end(nuclei, index)
        && has_parse_nucleus_end_at_or_before(nuclei, onset_end, limit)
    {
        return true;
    }
    for onset_end in (index..=max_initial_end(chars, index)).rev() {
        if parse_initial_end(nuclei, index, onset_end).is_some()
            && has_parse_nucleus_end_at_or_before(nuclei, onset_end, limit)
        {
            return true;
        }
    }
    if let Some(onset_end) = experimental_cgv_brivla_onset_end(nuclei, index)
        && has_parse_nucleus_end_at_or_before(nuclei, onset_end, limit)
    {
        return true;
    }
    chars.get(index) == Some(&'\'') && has_parse_nucleus_end_at_or_before(nuclei, index + 1, limit)
}

#[requires(index <= nuclei.chars.len())]
#[ensures(ret.is_none_or(|end| end > index && end <= nuclei.chars.len()))]
fn experimental_cgv_brivla_onset_end(nuclei: NucleusLookahead<'_>, index: usize) -> Option<usize> {
    let chars = nuclei.chars;
    let max_initial_end = (index + 3).min(chars.len());
    (index + 1..=max_initial_end).rev().find_map(|initial_end| {
        (valid_initial_shape(chars, index, initial_end) && nuclei.glide(initial_end))
            .then(|| nuclei.next(initial_end + 1))
            .flatten()
    })
}

#[requires(start <= end && end <= chars.len())]
#[ensures(true)]
pub(crate) fn syllable_has_explicit_stress(chars: &[char], start: usize, end: usize) -> bool {
    chars[start..end]
        .iter()
        .copied()
        .any(is_explicit_stress_mark)
}

#[requires(true)]
#[ensures(true)]
fn is_explicit_stress_mark(value: char) -> bool {
    matches!(
        value,
        'á' | 'é' | 'í' | 'ó' | 'ú' | 'Á' | 'É' | 'Í' | 'Ó' | 'Ú'
    )
}

#[requires(true)]
#[ensures(ret == matches!(value, 'l' | 'm' | 'n' | 'r'))]
fn is_syllabic(value: char) -> bool {
    matches!(value, 'l' | 'm' | 'n' | 'r')
}

#[cfg(test)]
#[requires(true)]
#[ensures(true)]
fn has_consonant_cluster(chars: &[char]) -> bool {
    chars
        .windows(2)
        .any(|pair| is_consonant(pair[0]) && is_consonant(pair[1]))
}

#[requires(true)]
#[ensures(ret.as_ref().is_none_or(|range| range.start < range.end && range.end <= nuclei.chars.len()))]
fn vowel_hiatus_range(nuclei: NucleusLookahead<'_>) -> Option<Range<usize>> {
    let chars = nuclei.chars;
    for index in 0..chars.len() {
        if !is_vowel(chars[index]) && !matches!(chars[index], 'ĭ' | 'ŭ') {
            continue;
        }
        if starts_repeated_glide_diphthong_sequence(nuclei, index) {
            let next = nuclei.next(index + 1).unwrap_or(index + 1);
            return Some(index..nucleus_end_for_span(nuclei, next));
        }
        if nuclei.glide(index) {
            continue;
        }
        if nuclei.diphthong_end(index, chars.len()).is_some() {
            continue;
        }
        if nuclei
            .next(index + 1)
            .is_some_and(|next| nuclei.glide(next))
        {
            continue;
        }
        if let Some(next) = nuclei.next(index + 1)
            && nuclei.starts(next)
        {
            return Some(index..nucleus_end_for_span(nuclei, next));
        }
    }
    None
}

#[cfg(test)]
#[requires(start <= chars.len())]
#[ensures(ret.is_none_or(|(_, end)| end > start && end <= chars.len()))]
fn raw_diphthong_end(chars: &[char], start: usize) -> Option<(char, usize)> {
    let first = *chars.get(start)?;
    base_vowel(first)?;
    // The PEG spells each vowel as `comma* [aA]` and so on, so a comma between
    // the two halves of a falling diphthong does not break it - it only marks
    // where the writer wants the syllable read. Glide detection already skips
    // commas; the two have to agree, or `zo,is.` would be rejected as hiatus
    // while `zoi,s.` is accepted.
    let second_index = next_non_comma_index(chars, start + 1)?;
    diphthong_semivowel(first, chars[second_index]).map(|semivowel| (semivowel, second_index + 1))
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn diphthong_semivowel(first: char, second: char) -> Option<char> {
    match (base_vowel(first), second) {
        (Some('a' | 'e' | 'o'), 'i' | 'í' | 'ĭ') => Some('ĭ'),
        (Some('a'), 'u' | 'ú' | 'ŭ') => Some('ŭ'),
        _ => None,
    }
}

#[requires(true)]
#[ensures(true)]
fn accepted_diphthong_pair(first: char, second: Option<char>, third: Option<char>) -> bool {
    second
        .and_then(|second| diphthong_semivowel(first, second))
        .is_some_and(|semivowel| {
            third.is_none_or(|third| !matches_diphthong_semivowel(third, semivowel))
        })
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn single_vowel(value: char) -> bool {
    is_vowel(value) || is_y(value) || matches!(value, 'ĭ' | 'ŭ')
}

#[requires(index <= nuclei.chars.len())]
#[ensures(true)]
fn starts_repeated_glide_diphthong_sequence(nuclei: NucleusLookahead<'_>, index: usize) -> bool {
    let semivowel = match nuclei.chars.get(index).copied() {
        Some('i' | 'í' | 'ĭ') => 'ĭ',
        Some('u' | 'ú' | 'ŭ') => 'ŭ',
        _ => return false,
    };
    nuclei
        .next(index + 1)
        .and_then(|nucleus_start| nuclei.diphthong_pair(nucleus_start, nuclei.chars.len()))
        .and_then(|(diphthong_semivowel, diphthong_end)| {
            (diphthong_semivowel == semivowel)
                .then(|| nuclei.next(diphthong_end))
                .flatten()
        })
        .is_some_and(|next| matches_diphthong_semivowel(nuclei.chars[next], semivowel))
}

#[requires(index <= chars.len())]
#[ensures(ret.is_none_or(|found| found >= index && found < chars.len()))]
pub(crate) fn next_non_comma_index(chars: &[char], mut index: usize) -> Option<usize> {
    while chars.get(index) == Some(&',') {
        index += 1;
    }
    (index < chars.len()).then_some(index)
}

#[cfg(test)]
#[requires(start <= end && end <= lookahead_end && lookahead_end <= chars.len())]
#[ensures(true)]
fn is_cmavo_form_span(chars: &[char], start: usize, end: usize, lookahead_end: usize) -> bool {
    let cache = MorphologyRecognitionCache::new(chars);
    parse_cmavo_form_span_into(&cache, start, end, lookahead_end, &mut None).is_some()
}

#[requires(start <= end && end <= lookahead_end && lookahead_end <= cache.char_count())]
#[ensures(ret.as_ref().is_none_or(|value| !value.is_empty()))]
fn fresh_cmavo_form(
    cache: &MorphologyRecognitionCache,
    start: usize,
    end: usize,
    lookahead_end: usize,
) -> Option<String> {
    let mut normalized = String::new();
    let mut output = Some(&mut normalized);
    parse_cmavo_form_span_into(cache, start, end, lookahead_end, &mut output)?;
    Some(normalized)
}

#[requires(index <= nuclei.chars.len())]
#[ensures(true)]
fn starts_with_onset(nuclei: NucleusLookahead<'_>, index: usize) -> bool {
    let chars = nuclei.chars;
    index <= chars.len()
        && (has_parse_onset(nuclei, index)
            || experimental_cgv_brivla_onset_end(nuclei, index).is_some())
}

#[requires(index <= chars.len())]
#[ensures(true)]
fn starts_with_valid_word_onset(chars: &[char], index: usize) -> bool {
    let Some(first) = chars.get(index).copied() else {
        return false;
    };
    if is_vowel(first) || is_y(first) || matches!(first, 'ĭ' | 'ŭ') {
        return true;
    }
    if !is_consonant(first) {
        return false;
    }
    let Some(second) = chars.get(index + 1).copied() else {
        return true;
    };
    if !is_consonant(second) {
        return true;
    }
    if chars
        .get(index + 2)
        .is_some_and(|value| is_consonant(*value))
    {
        valid_three_consonant_initial(chars, index)
            && !chars
                .get(index + 3)
                .is_some_and(|value| is_consonant(*value))
    } else {
        initial_pair_chars(first, second)
    }
}

#[requires(index <= chars.len())]
#[ensures(true)]
fn valid_three_consonant_initial(chars: &[char], index: usize) -> bool {
    let (Some(first), Some(second), Some(third)) = (
        chars.get(index).copied(),
        chars.get(index + 1).copied(),
        chars.get(index + 2).copied(),
    ) else {
        return false;
    };
    is_sibilant(first)
        && initial_pair_chars(first, second)
        && initial_pair_chars(second, third)
        && is_liquid(third)
}

#[requires(true)]
#[ensures(true)]
fn is_sibilant(value: char) -> bool {
    matches!(value, 'c' | 's' | 'j' | 'z')
}

#[requires(true)]
#[ensures(true)]
fn is_liquid(value: char) -> bool {
    matches!(value, 'l' | 'r')
}

#[requires(true)]
#[ensures(true)]
fn is_lujvo_char(value: char) -> bool {
    is_consonant(value) || is_vowel(value) || is_y(value) || matches!(value, '\'' | 'ĭ' | 'ŭ')
}

#[requires(true)]
#[ensures(true)]
fn is_y(value: char) -> bool {
    matches!(value, 'y' | 'ý')
}

#[requires(true)]
#[ensures(true)]
pub(crate) fn digit_to_cmavo(value: char) -> Option<&'static str> {
    Some(match value {
        '0' => "no",
        '1' => "pa",
        '2' => "re",
        '3' => "ci",
        '4' => "vo",
        '5' => "mu",
        '6' => "xa",
        '7' => "ze",
        '8' => "bi",
        '9' => "so",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use bityzba::try_new;

    use super::*;

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn only_implicit_apostrophes_have_empty_source_spans() {
        for (source_value, value) in [('a', 'a'), ('a', '\''), ('\'', 'a'), ('\'', '\'')] {
            let inserted = source_value == '\'' && value == '\'';
            let letter = try_new!(ConverterStep::Letter {
                source_start: 1,
                source_end: 1,
                source_value: source_value,
                value: value,
                ends_unit: false,
            });
            let normalized = try_new!(NormalizedSourceChar {
                source_start: 1,
                source_end: 1,
                source_value: source_value,
                value: value,
                ends_unit: false,
            });
            assert_eq!(letter.is_ok(), inserted);
            assert_eq!(normalized.is_ok(), inserted);
            if let Ok(normalized) = normalized {
                let violation = first_morphology_violation(&[normalized], &[], || false).unwrap();
                assert_eq!(violation.kind, MorphologyErrorKind::InvalidApostrophe);
                assert_eq!(violation.source, Err(SourceInsertion { position: 1 }));
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn converter_preserves_cyrillic_vowel_adjacency_across_marks() {
        let options = MorphologyOptions::default();
        for (input, expected) in [
            ("а,а", "a,'a"),
            ("а\u{ed9a}а", "a,'a"),
            ("а\u{ed8c}а", "a'a"),
            ("а\u{ed99}а", "a'a"),
            ("а\u{ed9b}а", "a'a"),
            ("а\u{0300},а", "á,'a"),
            ("а\u{0301},а", "á,'a"),
            ("а\u{ed98},а", "á,'a"),
            ("а,а\u{0301}", "a,'á"),
            ("а,йа", "a,ĭa"),
            ("а,a", "a,a"),
            ("а,\u{eda0}", "a,a"),
            ("а\u{eda6}а", "aaĭa"),
            ("аһа", "a'a"),
            ("а💚а", "aa"),
        ] {
            assert_eq!(
                normalize_word_with_options(input, &options),
                expected,
                "{input:?}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn normalized_ranges_distinguish_insertions_from_written_text() {
        let options = MorphologyOptions::default();
        let chars = normalize_source_chars("аа,аа".chars().enumerate(), &options);
        assert_eq!(
            normalized_values(&chars).iter().collect::<String>(),
            "a'a,'a'a"
        );
        assert_eq!(
            source_range_from_normalized_range(&chars, 1..2),
            Err(SourceInsertion { position: 1 })
        );
        assert_eq!(
            source_range_from_normalized_range(&chars, 1..3),
            Ok(SourceRange::new(1, 2))
        );
        assert_eq!(
            source_range_from_normalized_range(&chars, 4..5),
            Err(SourceInsertion { position: 3 })
        );
        assert_eq!(
            crate::grammar::normalized_prefix_letter_counts(5, chars),
            [Some(0), Some(1), Some(3), Some(4), Some(6), Some(8)]
        );

        let chars = normalize_source_chars("lааá".chars().enumerate(), &options);
        assert_eq!(
            normalized_values(&chars).iter().collect::<String>(),
            "la'aá"
        );
        assert_eq!(
            source_range_from_normalized_range(&chars, 2..3),
            Err(SourceInsertion { position: 2 })
        );

        for text in ["a'a", "аһа", "а’а", "\u{eda0}\u{ed8a}\u{eda0}"] {
            let chars = normalize_source_chars(text.chars().enumerate(), &options);
            assert_eq!(
                source_range_from_normalized_range(&chars, 1..2),
                Ok(SourceRange::new(1, 2)),
                "{text:?}"
            );
        }

        let chars =
            normalize_source_chars("\u{ed8b}\u{eda2}\u{ed98}".chars().enumerate(), &options);
        assert_eq!(
            source_range_from_normalized_range(&chars, 1..2),
            Ok(SourceRange::new(0, 3))
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn invalid_implicit_apostrophes_point_to_a_source_boundary() {
        let cases = [
            ("аа,a'a", 1),
            ("аа,\u{eda0}", 1),
            ("mi klama lololololololololmlmlmlmlmlmlmlmlааá", 43),
            ("lааá", 2),
            ("ааá", 1),
            ("lааa", 2),
            ("ааa", 1),
            ("аá", 0),
        ];
        for permissive_lexer in [false, true] {
            let options = MorphologyOptions {
                permissive_lexer,
                ..MorphologyOptions::default()
            };
            for (text, position) in cases {
                let (code, start, end) = match text {
                    "аá" => ("morphology.vowel-hiatus", 0, 2),
                    _ => ("morphology.invalid-apostrophe", position, position),
                };
                let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                    text, &options, None,
                )
                .expect_err(text);
                let diagnostic = error.to_diagnostic(None, text).expect(text);
                assert_eq!(diagnostic.code, code, "{text:?}");
                let span = &diagnostic.primary_label().span;
                assert_eq!((span.char_start, span.char_end), (start, end), "{text:?}");
                let offsets = text
                    .char_indices()
                    .map(|(index, _)| index)
                    .chain(std::iter::once(text.len()))
                    .collect::<Vec<_>>();
                assert_eq!(
                    (span.byte_start, span.byte_end),
                    (offsets[start], offsets[end]),
                    "{text:?}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn brivla_phonemes_drop_commas() {
        assert_eq!(canonicalize_brivla_phonemes(""), "");
        assert_eq!(canonicalize_brivla_phonemes(","), "");
        assert_eq!(canonicalize_brivla_phonemes(",,"), "");
        let kept = canonicalize_brivla_phonemes("kl,ama");
        assert!(!kept.is_empty());
        assert!(!kept.contains(','));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn fuhivla_rafsi_lookahead_matches_camxes() {
        // Camxes morphology, not the full text grammar. A foreign word is a
        // rejection. Uppercase vowels are camxes stress. Acutes are the same
        // stress in jbotci.
        let accepted = [
            "kanbrtybra",
            "kánbrtybra",
            "KAnbrtybra",
            "spagetybra",
            "spagétybra",
            "spaGEtybra",
            "cmacrntybroda",
            "cmácrntybroda",
            "cmAcrntybroda",
            "klama'ybra",
            "klamá'ybra",
            "klamA'ybra",
            "klama'ybroda",
            "kanbrti'ybroda",
            "kaunbrti",
            "cmarnteti",
            "kanbrbrti",
            "kanybriti",
            "cmajria",
            "cmagnia",
            "cmajriti",
            "cmagniti",
            "gerkrxuiybra",
            "gerkrxuipybra",
            "gerkrxuipykla",
            "gerkrxuipybroda",
            "zbasu'ybroda",
            "kanbrma'ybroda",
            "blanu'ybroda",
        ];
        let expected = [
            "Lujvo:rafsi:kánbrt+hyphen:y+rafsi:bra",
            "Lujvo:rafsi:kánbrt+hyphen:y+rafsi:bra",
            "Lujvo:rafsi:kánbrt+hyphen:y+rafsi:bra",
            "Lujvo:rafsi:spa+rafsi:gét+hyphen:y+rafsi:bra",
            "Lujvo:rafsi:spa+rafsi:gét+hyphen:y+rafsi:bra",
            "Lujvo:rafsi:spa+rafsi:gét+hyphen:y+rafsi:bra",
            "Lujvo:rafsi:cmacrnt+hyphen:y+rafsi:bróda",
            "Lujvo:rafsi:cmácrnt+hyphen:y+rafsi:bro | Cmavo:da",
            "Lujvo:rafsi:cmácrnt+hyphen:y+rafsi:bro | Cmavo:da",
            "Lujvo:rafsi:klamá+hyphen:'y+rafsi:bra",
            "Lujvo:rafsi:klamá+hyphen:'y+rafsi:bra",
            "Lujvo:rafsi:klamá+hyphen:'y+rafsi:bra",
            "Lujvo:rafsi:klama+hyphen:'y+rafsi:bróda",
            "Lujvo:rafsi:kanbrti+hyphen:'y+rafsi:bróda",
            "Fuhivla:káŭnbrti",
            "Fuhivla:cmarntéti",
            "Fuhivla:kánbrbrti",
            "Lujvo:rafsi:kan+hyphen:y+rafsi:bríti",
            "Fuhivla:cmájrĭa",
            "Fuhivla:cmágnĭa",
            "Fuhivla:cmajríti",
            "Fuhivla:cmagníti",
            "Lujvo:rafsi:gerkrxúĭ+hyphen:y+rafsi:bra",
            "Lujvo:rafsi:gerkrxŭíp+hyphen:y+rafsi:bra",
            "Lujvo:rafsi:gerkrxŭíp+hyphen:y+rafsi:kla",
            "Lujvo:rafsi:gerkrxŭip+hyphen:y+rafsi:bróda",
            "Lujvo:rafsi:zbasu+hyphen:'y+rafsi:bróda",
            "Lujvo:rafsi:kanbrma+hyphen:'y+rafsi:bróda",
            "Lujvo:rafsi:blanu+hyphen:'y+rafsi:bróda",
        ];
        for (source, expected) in accepted.iter().zip(expected) {
            assert_eq!(morphology_classes(source), expected, "{source}");
            let marked = stress_marked_output(source);
            assert_eq!(
                morphology_classes(&marked),
                expected,
                "{source} read back as {marked}"
            );
        }
        // `kan` + `br` + `y` is `stressed_y_less_rafsi? initial_pair y`.
        // Camxes rejects the word. `klaMAybra` has no apostrophe, so `' y`
        // does not match, and camxes rejects it too.
        // A brivla rafsi before `'y` needs two vowel syllables. One vowel
        // syllable, with or without a following consonantal syllable, fails
        // the lookahead. Stress on the first syllable fails
        // `&unstressed_syllable` on `stressed_brivla_rafsi`.
        // `gerkrxuipyte` keeps the stressed fu'ivla rafsi and still fails,
        // because `te` is not a short final rafsi.
        for source in [
            "kanbrybra",
            "kánbrybra",
            "KAnbrybra",
            "klaMAybra",
            "cmania",
            "kandia",
            "gerkrxuipyte",
            "gerkrxuipy",
            "kla'ybroda",
            "klá'ybroda",
            "bra'ybroda",
            "brá'ybroda",
            "spa'ykanbrti",
            "spá'ykanbrti",
            "ka'ybra",
            "ká'ybra",
            "kanbr'ybroda",
            "kánbr'ybroda",
            "kláma'ybroda",
            "zbásu'ybroda",
            "kánbrma'ybroda",
        ] {
            let attempt = crate::segment_words_with_modifiers_with_options_and_source_id_attempt(
                source,
                &MorphologyOptions::default(),
                None,
            );
            assert!(attempt.into_data().result.is_err(), "{source} is rejected");
        }
        // Camxes rejects these (`r <- comma* [rR] !h !glide !r` and
        // `n <- comma* [nN] !h !glide !n !affricate`).
        // jbotci keeps the experimental consonant-glide warning.
        // Camxes rejects `gerkrxuipybra`: `u` is not a nucleus before `i`, and
        // `i` is not a glide before `p`, so no syllable starts at `x`.
        // The experimental consonant-glide onset accepts `xui`. The a692
        // parser already accepted this word with the same warning.
        for (source, start, end, text) in [
            ("cmajria", 4, 7, "ria"),
            ("cmagnia", 4, 7, "nia"),
            ("gerkrxuipybra", 5, 8, "xui"),
            ("gerkrxuipykla", 5, 8, "xui"),
            ("gerkrxuipybroda", 5, 8, "xui"),
        ] {
            let attempt = crate::segment_words_with_modifiers_with_options_and_source_id_attempt(
                source,
                &MorphologyOptions::default(),
                None,
            );
            let data = attempt.into_data();
            assert!(data.result.is_ok(), "{source}");
            assert_eq!(data.warnings.len(), 1, "{source}");
            assert_eq!(
                data.warnings[0].kind,
                crate::MorphologyWarningKind::ExperimentalCgv,
                "{source}"
            );
            assert_eq!(data.warnings[0].char_start, start, "{source}");
            assert_eq!(data.warnings[0].char_end, end, "{source}");
            assert_eq!(data.warnings[0].text, text, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stressed_extended_rafsi_keeps_short_final_failure() {
        // The stressed extended rafsi is recognized. The tail is not a
        // `short_final_rafsi`. The diagnostic names that prefix and the tail.
        for (source, prefix, suffix) in [
            ("gerkrxuipyte", "gerkrxuipy", "te"),
            ("kanbrtyte", "kanbrty", "te"),
        ] {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect_err(source);
            let crate::MorphologyError::Invalid {
                kind,
                char_start,
                char_end,
                text,
                detail,
                ..
            } = &error
            else {
                panic!("{source} is an invalid-word error, got {error:?}");
            };
            assert_eq!(*kind, MorphologyErrorKind::InvalidLujvo, "{source}");
            assert_eq!(
                (*char_start, *char_end),
                (0, source.chars().count()),
                "{source}"
            );
            assert_eq!(text, source, "{source}");
            assert_eq!(&text[prefix.len()..], suffix, "{source}");
            let expected = new!(MorphologyErrorDetail::InvalidLujvo {
                parsed_prefix: Some(prefix.to_owned()),
                rafsi_start: 0,
                expected: LujvoParseExpectation::ShortFinalRafsi,
                ends_on_y: true,
            });
            assert_eq!(detail.as_ref(), Some(&expected), "{source}");
            let diagnostic = error.to_diagnostic(None, source).expect(source);
            assert_eq!(diagnostic.code, "morphology.invalid-lujvo", "{source}");
            let note: String = diagnostic
                .styled_notes
                .iter()
                .flat_map(|note| note.segments.iter().map(|segment| segment.text.as_str()))
                .collect();
            assert!(
                note.contains(prefix) && note.contains("a short final rafsi after the `y`"),
                "{source}: {note}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stressed_rafsi_ending_at_y_is_incomplete_lujvo() {
        // A stressed initial rafsi ends on y. The missing part is a short
        // final rafsi. `spagéty` is `spa` plus the stressed y-rafsi `géty`.
        // `bródy` is a stressed long rafsi plus y.
        for (source, prefix) in [
            ("spagéty", "spagéty"),
            ("bródy", "bródy"),
            ("kánbrty", "kánbrty"),
            ("klamá'y", "klamá'y"),
            ("Only", "ónly"),
        ] {
            assert_incomplete_lujvo(source, prefix, LujvoParseExpectation::ShortFinalRafsi);
        }
        // An unstressed y-ending initial rafsi ends the span. The parser can
        // still read another initial rafsi or a final part. No syllable
        // follows the final y, so implicit stress does not apply. `kanbrty`
        // uses this path. `kánbrty` is the stressed form.
        for (source, prefix) in [
            ("kanbrty", "kanbrty"),
            ("spagety", "spagety"),
            ("only", "only"),
            ("probably", "probably"),
            ("brody", "brody"),
            ("klama'y", "klama'y"),
            // Uppercase Y normalizes to ý. The matched production still ends
            // on y, so the note names y.
            ("kanbrtY", "kanbrtý"),
            ("onlY", "onlý"),
            ("probablY", "probablý"),
        ] {
            assert_incomplete_lujvo(source, prefix, LujvoParseExpectation::FinalOrInitialRafsi);
        }
        // `kla'y` has one syllable before apostrophe-y. The vowel is not
        // stressed, because `'y` is not a syllable. That is a hy-rafsi in
        // rafsi_string, not a stressed y-less rafsi. `ka'y` is a cmavo.
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "kla'y",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("kla'y");
        let crate::MorphologyError::Invalid { kind, .. } = &error else {
            panic!("kla'y is an invalid-word error, got {error:?}");
        };
        assert_eq!(*kind, MorphologyErrorKind::UnrecognizedWord);
        assert!(
            crate::segment_words_with_modifiers_with_options_and_source_id(
                "ka'y",
                &MorphologyOptions::default(),
                None,
            )
            .is_ok(),
            "ka'y is a cmavo"
        );
        // A pause ends the word on the y. A comma inside one candidate is
        // removed before the lujvo parse, so a tail after the comma remains.
        assert_incomplete_lujvo(
            "kánbrty.",
            "kánbrty",
            LujvoParseExpectation::ShortFinalRafsi,
        );
        assert_incomplete_lujvo(
            "kánbrty,",
            "kánbrty",
            LujvoParseExpectation::ShortFinalRafsi,
        );
        assert_incomplete_lujvo(
            "kánbrty broda",
            "kánbrty",
            LujvoParseExpectation::ShortFinalRafsi,
        );
        assert_short_final_failure("kanbrty,te", "kanbrty", "te");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn corpus_sentences_keep_incomplete_lujvo_spans() {
        let incomplete = [
            (
                "to purci le nu go'i kei fa le nu do cpacu le tasty food toi",
                45,
                50,
                "tasty",
            ),
            ("Only one broda.", 0, 4, "Only"),
            ("only one selbri", 0, 4, "only"),
            ("i like simplicity", 7, 17, "simplicity"),
            (
                "leka tsali, leka {dexterity}, leka renvi, leka selnelci, leka {manipulation}",
                18,
                27,
                "dexterity",
            ),
            (
                "leka tsali, leka {dexterity}, leka renvi, leka selnelci, leka jitro, leka melbi, leka zgana, leka besna, leka pesysutra",
                18,
                27,
                "dexterity",
            ),
            (
                ".iku'i le preti cu kakne le nu vasru loi raply lerfu",
                41,
                46,
                "raply",
            ),
            ("probably more likely", 0, 8, "probably"),
            ("xirma prami, probably", 13, 21, "probably"),
            (
                "probably more like le stuzi be tu'a le ckire",
                0,
                8,
                "probably",
            ),
            ("uu mi na tavla la ny joi la omny", 28, 32, "omny"),
            ("probably noroi klama", 0, 8, "probably"),
            ("probably me le re lumci kumfa", 0, 8, "probably"),
            ("probably me re le lumci kumfa", 0, 8, "probably"),
            ("probably any size", 0, 8, "probably"),
            ("only one bite", 0, 4, "only"),
        ];
        for (source, start, end, word) in incomplete {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect_err(source);
            let crate::MorphologyError::Invalid {
                kind,
                char_start,
                char_end,
                text,
                ..
            } = &error
            else {
                panic!("{source} is an invalid-word error, got {error:?}");
            };
            assert_eq!(*kind, MorphologyErrorKind::IncompleteLujvo, "{source}");
            assert_eq!(
                (*char_start, *char_end, text.as_str()),
                (start, end, word),
                "{source}"
            );
            // A capital letter stresses the first vowel. `Only` takes the
            // stressed path. The other words have no stress mark. They stay
            // on the unstressed path.
            let continuation = if word == "Only" {
                LujvoParseExpectation::ShortFinalRafsi
            } else {
                LujvoParseExpectation::FinalOrInitialRafsi
            };
            let diagnostic = error.to_diagnostic(None, source).expect(source);
            assert_eq!(
                diagnostic.message,
                continuation.incomplete_headline(),
                "{source}"
            );
            assert_eq!(diagnostic.code, "morphology.incomplete-lujvo", "{source}");
        }
        let unchanged = [
            (
                "some japanese guy?",
                14,
                17,
                "guy",
                MorphologyErrorKind::UnrecognizedWord,
            ),
            (
                "doi p1nky .i xu do xamgu tavla fo la lojban?",
                4,
                9,
                "p1nky",
                MorphologyErrorKind::UnrecognizedWord,
            ),
        ];
        for (source, start, end, word, expected_kind) in unchanged {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect_err(source);
            let crate::MorphologyError::Invalid {
                kind,
                char_start,
                char_end,
                text,
                ..
            } = &error
            else {
                panic!("{source} is an invalid-word error, got {error:?}");
            };
            assert_eq!(*kind, expected_kind, "{source}");
            assert_eq!(
                (*char_start, *char_end, text.as_str()),
                (start, end, word),
                "{source}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn y_ending_rafsi_with_a_short_final_stays_lujvo() {
        for source in [
            "onlybra",
            "Onlybra",
            "klama'ybroda",
            "kanbrtybra",
            "brodybra",
            "probablybroda",
            "brodyklama",
            "klama'yklama",
            "brodybá'i",
            "bródybra",
            "bródykai",
            "brodykanbrtybra",
            "spagétykla",
            "brodykla",
            "kanbrtYbra",
            "brodYbra",
            "klábro",
            "klákla",
            "kanklabra",
            "kairbroda",
            "soirsai",
        ] {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{source} stays a word: {error:?}"));
            assert_eq!(words.len(), 1, "{source}");
            let data!(crate::WordLike::PlainWord(word)) = words[0].as_data() else {
                panic!("{source} is one plain word, got {words:?}");
            };
            assert!(word.lujvo_parts().is_some(), "{source} is a lujvo");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stressed_y_less_and_stressed_y_rafsi_name_the_real_break() {
        // `stressed_y_less_rafsi` matches `klá` and `bró`. The tail is not a
        // short final rafsi. `bróda'y` does not match `bróda`: the stressed
        // CCV is `bró`, and `da'y` remains.
        for (source, prefix, suffix) in [
            ("klá'y", "klá", "'y"),
            ("bróda'y", "bró", "da'y"),
            ("klá'yte", "klá", "'yte"),
            // The r hyphen is part of the stressed CVV rafsi. The anchor is
            // the whole rafsi, `baúr` or `ba'úr`.
            ("baúrte'y", "baúr", "te'y"),
            ("ba'úrte'y", "ba'úr", "te'y"),
            // The n hyphen is the `n` before `r`. The anchor is `baún`.
            ("baúnrte'y", "baún", "rte'y"),
        ] {
            assert_short_final_failure(source, prefix, suffix);
            assert_short_final_note(source, prefix, &format!("after `{prefix}`"));
        }
        // The vowel of `brody` is stressed when one syllable follows it.
        // `klá` is not a short final, because its nucleus is stressed.
        // The recognized prefix is `brody`, and `klá` remains.
        for (source, prefix, suffix) in [
            ("brodyklá", "brody", "klá"),
            ("brodybái", "brody", "bái"),
            ("kanbrtyklá", "kanbrty", "klá"),
            ("bródykanbrty", "bródy", "kanbrty"),
            ("spagétykanbrty", "spagéty", "kanbrty"),
            ("bródykanbrtybra", "bródy", "kanbrtybra"),
            ("bródykanbrta", "bródy", "kanbrta"),
            ("bródykanbrtyra", "bródy", "kanbrtyra"),
            ("bródykana", "bródy", "kana"),
            ("bródyka", "bródy", "ka"),
            ("bródybrbra", "bródy", "brbra"),
            ("bródykanbrtyba'i", "bródy", "kanbrtyba'i"),
            ("bródykanbrty'a", "bródy", "kanbrty'a"),
            ("bródykanbrtyy", "bródy", "kanbrtyy"),
            ("bródyknbrty", "bródy", "knbrty"),
            ("bródybrnbra", "bródy", "brnbra"),
            // CV'V is CVV_final_rafsi, not short_final_rafsi. A stressed
            // initial rafsi cannot take it. The tail stays a failure.
            ("bródyba'i", "bródy", "ba'i"),
            ("bródybá'i", "bródy", "bá'i"),
            ("kánbrtyba'i", "kánbrty", "ba'i"),
        ] {
            assert_short_final_failure(source, prefix, suffix);
            assert_short_final_note(source, prefix, "after the `y`");
        }
        // A stressed y-less rafsi is not an unstressed initial rafsi.
        // One syllable after it makes the first rafsi stressed. The tail is
        // not a short final rafsi.
        for (source, prefix, suffix) in [
            ("klaklá", "kla", "klá"),
            ("kanklá", "kan", "klá"),
            ("kláklá", "klá", "klá"),
            ("kánklá", "kán", "klá"),
            ("xlastmlu", "xla", "stmlu"),
        ] {
            assert_short_final_failure(source, prefix, suffix);
            assert_short_final_note(source, prefix, &format!("after `{prefix}`"));
        }
        // Camxes accepts `klAbrody` and `kAnbrody` as a lujvo plus cmavo `dy`.
        // The next syllable `bra` is not a word. The whole-span guess that
        // `klá` still needs a short final is not that parse state.
        for source in ["klábrodybra", "kánbrodybra"] {
            assert_unrecognized_word_tail(source, "bra");
        }
        assert_incomplete_lujvo(
            "brodykanbrty",
            "brodykanbrty",
            LujvoParseExpectation::FinalOrInitialRafsi,
        );
        // `bródykan` is a cmevla. The other tails stay invalid words.
        let words = crate::segment_words_with_modifiers_with_options_and_source_id(
            "bródykan",
            &MorphologyOptions::default(),
            None,
        )
        .expect("bródykan");
        assert_eq!(words.len(), 1, "bródykan");
        let data!(crate::WordLike::PlainWord(word)) = words[0].as_data() else {
            panic!("bródykan is one plain word, got {words:?}");
        };
        assert_eq!(word.kind(), WordKind::Cmevla, "bródykan");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn bare_stressed_y_less_rafsi_is_incomplete_lujvo() {
        // Camxes-morpho rejects `klA` and `brO` as foreign words.
        // `stressed_y_less_rafsi` matches the stressed CCV, and a short final
        // rafsi is still required. No input remains.
        for source in ["klá", "bró"] {
            assert_incomplete_y_less_short_final(source, source, source);
        }
        // A comma is inside the vowel. The parser drops it.
        // The prefix is the rafsi, `klá` or `bró`.
        for (source, prefix) in [("kl,á", "klá"), ("br,ó", "bró")] {
            assert_incomplete_y_less_short_final(source, prefix, prefix);
        }
        // Camxes-morpho accepts these shapes as words.
        // `bái` and `bá'i` are cmavo. `kán`, `baúr`, and `baún` are cmevla.
        // The lujvo failure path does not run for an accepted word.
        for (source, kind) in [
            ("bái", WordKind::Cmavo),
            ("bá'i", WordKind::Cmavo),
            ("ba'í", WordKind::Cmavo),
            ("kán", WordKind::Cmevla),
            ("baúr", WordKind::Cmevla),
            ("ba'úr", WordKind::Cmevla),
            ("baún", WordKind::Cmevla),
            ("ba'ún", WordKind::Cmevla),
        ] {
            let words = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{source} stays a word: {error:?}"));
            assert_eq!(words.len(), 1, "{source}");
            let data!(crate::WordLike::PlainWord(word)) = words[0].as_data() else {
                panic!("{source} is one plain word, got {words:?}");
            };
            assert_eq!(word.kind(), kind, "{source}");
        }
        // An unstressed short final is not this failure.
        // Camxes rejects `pro`. A CCV vowel inside a diphthong is not a vowel,
        // so `flai` has no rafsi and stays unrecognized too.
        for source in [
            "pro", "flai", "klai", "klau", "klei", "kloi", "trai", "skai", "flái",
        ] {
            let error = crate::segment_words_with_modifiers_with_options_and_source_id(
                source,
                &MorphologyOptions::default(),
                None,
            )
            .expect_err(source);
            let crate::MorphologyError::Invalid { kind, .. } = &error else {
                panic!("{source} is an invalid-word error, got {error:?}");
            };
            assert_eq!(*kind, MorphologyErrorKind::UnrecognizedWord, "{source}");
            let diagnostic = error.to_diagnostic(None, source).expect(source);
            assert_eq!(diagnostic.code, "morphology.unrecognized-word", "{source}");
        }
        // `brá'i` is a slinku'i. Camxes-morpho rejects it.
        // The diagnostic stays `morphology.slinkuhi`.
        let brai = crate::segment_words_with_modifiers_with_options_and_source_id(
            "brá'i",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("brá'i");
        let crate::MorphologyError::Invalid { kind, .. } = &brai else {
            panic!("brá'i is an invalid-word error, got {brai:?}");
        };
        assert_eq!(*kind, MorphologyErrorKind::Slinkuhi, "brá'i");
        let diagnostic = brai.to_diagnostic(None, "brá'i").expect("brá'i");
        assert_eq!(diagnostic.code, "morphology.slinkuhi", "brá'i");
    }

    #[requires(!source.is_empty() && !prefix.is_empty() && !rafsi.is_empty())]
    #[ensures(true)]
    fn assert_incomplete_y_less_short_final(source: &str, prefix: &str, rafsi: &str) {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            source,
            &MorphologyOptions::default(),
            None,
        )
        .expect_err(source);
        let crate::MorphologyError::Invalid {
            kind, text, detail, ..
        } = &error
        else {
            panic!("{source} is an invalid-word error, got {error:?}");
        };
        assert_eq!(*kind, MorphologyErrorKind::IncompleteLujvo, "{source}");
        assert_eq!(text, source, "{source}");
        let detail = detail
            .as_ref()
            .unwrap_or_else(|| panic!("{source} has a detail"));
        let data!(MorphologyErrorDetail::IncompleteLujvo {
            parsed_prefix,
            rafsi_start,
            expected,
            ends_on_y,
        }) = detail.as_data()
        else {
            panic!("{source} detail is {detail:?}");
        };
        assert_eq!(parsed_prefix, prefix, "{source}");
        assert!(!*ends_on_y, "{source}");
        assert_eq!(
            *expected,
            LujvoParseExpectation::ShortFinalRafsi,
            "{source}"
        );
        let span: String = parsed_prefix.chars().skip(*rafsi_start).collect();
        assert_eq!(span, rafsi, "{source}");
        let stripped: String = text.chars().filter(|value| *value != ',').collect();
        assert_eq!(stripped, *parsed_prefix, "{source} has an empty suffix");
        let diagnostic = error.to_diagnostic(None, source).expect(source);
        assert_eq!(diagnostic.code, "morphology.incomplete-lujvo", "{source}");
        assert_eq!(
            diagnostic.message,
            format!("incomplete lujvo: a short final rafsi is needed after `{rafsi}`"),
            "{source}"
        );
        let note: String = diagnostic
            .styled_notes
            .iter()
            .flat_map(|note| note.segments.iter().map(|segment| segment.text.as_str()))
            .collect();
        assert!(
            note.contains(&format!(
                "as a Lojban compound, `{prefix}` needs a short final rafsi after `{rafsi}`"
            )),
            "{source}: {note}"
        );
        assert!(!note.contains("after the `y`"), "{source}: {note}");
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn assert_short_final_note(source: &str, prefix: &str, anchor_phrase: &str) {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            source,
            &MorphologyOptions::default(),
            None,
        )
        .expect_err(source);
        let diagnostic = error.to_diagnostic(None, source).expect(source);
        assert_eq!(diagnostic.code, "morphology.invalid-lujvo", "{source}");
        assert_eq!(
            diagnostic.message, "invalid lujvo decomposition",
            "{source}"
        );
        let note: String = diagnostic
            .styled_notes
            .iter()
            .flat_map(|note| note.segments.iter().map(|segment| segment.text.as_str()))
            .collect();
        assert!(
            note.contains(prefix) && note.contains(anchor_phrase),
            "{source}: {note}"
        );
        let ends_on_y = invalid_lujvo_ends_on_y(&error);
        if anchor_phrase == "after the `y`" {
            assert!(ends_on_y, "{source}");
        } else {
            let span = invalid_lujvo_rafsi_span(&error);
            assert!(!ends_on_y, "{source}");
            assert_eq!(format!("after `{span}`"), anchor_phrase, "{source}");
            assert!(
                !note.contains("after the `y`"),
                "{source} names a y-less rafsi: {note}"
            );
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_lujvo_ends_on_y(error: &crate::MorphologyError) -> bool {
        let crate::MorphologyError::Invalid { detail, .. } = error else {
            panic!("invalid word error");
        };
        let detail = detail.as_ref().expect("lujvo detail");
        let data!(MorphologyErrorDetail::InvalidLujvo { ends_on_y, .. }) = detail.as_data() else {
            panic!("invalid lujvo detail");
        };
        *ends_on_y
    }

    #[requires(true)]
    #[ensures(true)]
    fn invalid_lujvo_rafsi_span(error: &crate::MorphologyError) -> String {
        let crate::MorphologyError::Invalid { detail, .. } = error else {
            panic!("invalid word error");
        };
        let detail = detail.as_ref().expect("lujvo detail");
        let data!(MorphologyErrorDetail::InvalidLujvo {
            parsed_prefix,
            rafsi_start,
            ..
        }) = detail.as_data()
        else {
            panic!("invalid lujvo detail");
        };
        parsed_prefix
            .as_deref()
            .unwrap_or("")
            .chars()
            .skip(*rafsi_start)
            .collect()
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn assert_incomplete_lujvo(
        source: &str,
        prefix: &str,
        expected_continuation: LujvoParseExpectation,
    ) {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            source,
            &MorphologyOptions::default(),
            None,
        )
        .expect_err(source);
        let crate::MorphologyError::Invalid { kind, detail, .. } = &error else {
            panic!("{source} is an invalid-word error, got {error:?}");
        };
        assert_eq!(*kind, MorphologyErrorKind::IncompleteLujvo, "{source}");
        let detail = detail
            .as_ref()
            .unwrap_or_else(|| panic!("{source} has a detail"));
        let data!(MorphologyErrorDetail::IncompleteLujvo {
            parsed_prefix,
            rafsi_start,
            expected,
            ends_on_y,
        }) = detail.as_data()
        else {
            panic!("{source} detail is {detail:?}");
        };
        assert_eq!(parsed_prefix, prefix, "{source}");
        assert_eq!(*expected, expected_continuation, "{source}");
        assert!(*ends_on_y, "{source}");
        let span: String = parsed_prefix.chars().skip(*rafsi_start).collect();
        assert!(!span.is_empty(), "{source}");
        let diagnostic = error.to_diagnostic(None, source).expect(source);
        assert_eq!(diagnostic.code, "morphology.incomplete-lujvo", "{source}");
        assert_eq!(
            diagnostic.message,
            expected_continuation.incomplete_headline(),
            "{source}"
        );
        let note: String = diagnostic
            .styled_notes
            .iter()
            .flat_map(|note| note.segments.iter().map(|segment| segment.text.as_str()))
            .collect();
        let detail_text = match expected_continuation {
            LujvoParseExpectation::ShortFinalRafsi => "needs a short final rafsi after the `y`",
            LujvoParseExpectation::FinalOrInitialRafsi => {
                "needs a final rafsi or another initial rafsi after the `y`"
            }
            LujvoParseExpectation::InitialOrStandaloneFinalRafsi => {
                panic!("{source} is not an initial-only failure")
            }
        };
        assert!(
            note.contains(prefix) && note.contains(detail_text),
            "{source}: {note}"
        );
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn assert_short_final_failure(source: &str, prefix: &str, suffix: &str) {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            source,
            &MorphologyOptions::default(),
            None,
        )
        .expect_err(source);
        let crate::MorphologyError::Invalid {
            kind, text, detail, ..
        } = &error
        else {
            panic!("{source} is an invalid-word error, got {error:?}");
        };
        assert_eq!(*kind, MorphologyErrorKind::InvalidLujvo, "{source}");
        assert!(text.contains(suffix), "{source} text {text}");
        let detail = detail
            .as_ref()
            .unwrap_or_else(|| panic!("{source} has a detail"));
        let data!(MorphologyErrorDetail::InvalidLujvo {
            parsed_prefix,
            rafsi_start,
            expected,
            ..
        }) = detail.as_data()
        else {
            panic!("{source} detail is {detail:?}");
        };
        assert_eq!(parsed_prefix.as_deref(), Some(prefix), "{source}");
        assert_eq!(
            *expected,
            LujvoParseExpectation::ShortFinalRafsi,
            "{source}"
        );
        let span: String = prefix.chars().skip(*rafsi_start).collect();
        assert!(!span.is_empty(), "{source}");
        assert!(prefix.ends_with(span.as_str()), "{source} span `{span}`");
    }

    #[requires(!source.is_empty())]
    #[ensures(!ret.is_empty())]
    fn morphology_classes(source: &str) -> String {
        let attempt = crate::segment_words_with_modifiers_with_options_and_source_id_attempt(
            source,
            &MorphologyOptions::default(),
            None,
        );
        let data = attempt.into_data();
        let Ok(words) = data.result else {
            return "ERR".to_owned();
        };
        words
            .iter()
            .map(|word| match word.as_data() {
                data!(crate::WordLike::PlainWord(word)) => {
                    let body = if let Some(parts) = word.lujvo_parts() {
                        parts
                            .iter()
                            .map(|part| match part {
                                LujvoPart::Rafsi(phonemes) => {
                                    format!("rafsi:{}", phonemes.as_str())
                                }
                                LujvoPart::Hyphen(phonemes) => {
                                    format!("hyphen:{}", phonemes.as_str())
                                }
                            })
                            .collect::<Vec<_>>()
                            .join("+")
                    } else {
                        word.phonemes().as_str().to_owned()
                    };
                    format!("{:?}:{body}", word.kind())
                }
                _ => "other".to_owned(),
            })
            .collect::<Vec<_>>()
            .join(" | ")
    }

    #[requires(!source.is_empty())]
    #[ensures(!ret.is_empty())]
    fn stress_marked_output(source: &str) -> String {
        let attempt = crate::segment_words_with_modifiers_with_options_and_source_id_attempt(
            source,
            &MorphologyOptions::default(),
            None,
        );
        let words = attempt
            .into_data()
            .result
            .unwrap_or_else(|_| panic!("{source}"));
        words
            .iter()
            .map(|word| match word.as_data() {
                data!(crate::WordLike::PlainWord(word)) => word.phonemes().as_str().to_owned(),
                _ => panic!("{source}"),
            })
            .collect::<Vec<_>>()
            .join(" ")
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn explicit_stress_mark_on_either_diphthong_vowel_counts() {
        // `syllable_has_explicit_stress` reads every vowel of the nucleus.
        // The nucleus of `kaí` is `aí`, so the mark on the second vowel counts.
        // Camxes `stressed` reads only the first vowel, so `kaI` is not stressed.
        // That difference is issue 1103. This predicate stays as it is.
        let kai = text_chars("kaí");
        assert!(syllable_has_explicit_stress(&kai, 1, 3));
        let unmarked = text_chars("kai");
        assert!(!syllable_has_explicit_stress(&unmarked, 1, 3));
        let first = text_chars("kái");
        assert!(syllable_has_explicit_stress(&first, 1, 3));
        let cluster = text_chars("káibrodybra");
        assert!(consonant_cluster_follows(&cluster, 3, cluster.len()));
        let spaced = text_chars("kái brodybra");
        assert!(!consonant_cluster_follows(&spaced, 3, spaced.len()));
        let single = text_chars("tádyba'i");
        assert!(!consonant_cluster_follows(&single, 2, single.len()));
        let ended = text_chars("kái");
        assert!(!consonant_cluster_follows(&ended, ended.len(), ended.len()));
        // A comma is not a pause. It can sit before the cluster or between
        // the two consonants. Camxes consonant productions start with comma*.
        let comma_before = text_chars("kái,klama");
        assert!(consonant_cluster_follows(
            &comma_before,
            3,
            comma_before.len()
        ));
        let comma_between = text_chars("káik,lama");
        assert!(consonant_cluster_follows(
            &comma_between,
            3,
            comma_between.len()
        ));
        let commas_around = text_chars("kái,k,lama");
        assert!(consonant_cluster_follows(
            &commas_around,
            3,
            commas_around.len()
        ));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn comma_inside_a_cmavo_form_matches_the_letters() {
        // A comma marks a syllable. The letters are the same cmavo either way.
        assert_eq!(parse_cmavo_form("c,oi"), parse_cmavo_form("coi"));
        assert_eq!(parse_cmavo_form("c,oi").as_deref(), Some("coĭ"));
        assert_eq!(parse_cmavo_form("co,i"), parse_cmavo_form("coi"));
        assert_eq!(parse_cmavo_form("ba,'o"), parse_cmavo_form("ba'o"));
        assert_eq!(parse_cmavo_form("a,'a"), parse_cmavo_form("a'a"));
        assert_eq!(parse_cmavo_form("y,yy"), parse_cmavo_form("yyy"));
        assert_eq!(parse_cmavo_form("y,yy").as_deref(), Some("yyy"));
        assert_eq!(parse_cmavo_form("y,'y"), parse_cmavo_form("y'y"));
        assert_eq!(parse_cmavo_form("i,a"), parse_cmavo_form("ia"));
        assert_eq!(parse_cmavo_form("í,a"), parse_cmavo_form("ía"));
        assert_eq!(parse_cmavo_form("i,á"), parse_cmavo_form("iá"));
        assert_eq!(parse_cmavo_form("c,c"), None);
        assert_eq!(parse_cmavo_form(",coi"), parse_cmavo_form("coi"));
        assert_eq!(parse_cmavo_form("coi,"), parse_cmavo_form("coi"));
        assert_eq!(parse_cmavo_form("m,,i"), parse_cmavo_form("mi"));
        assert_eq!(parse_cmavo_form("b,a,'a"), parse_cmavo_form("ba'a"));
        // The parser sees letters only. `parse_cmavo_form` strips the commas.
        // `y+` consumes the following y. The first y of `yyy` is not a cmavo.
        let yyy = text_chars("yyy");
        assert!(!super::is_cmavo_form_span(&yyy, 0, 1, yyy.len()));
        assert!(super::is_cmavo_form_span(&yyy, 0, yyy.len(), yyy.len()));
        for word in comma_property_words() {
            let Some(plain) = parse_cmavo_form(&word) else {
                continue;
            };
            let chars: Vec<char> = word.chars().collect();
            for at in 0..=chars.len() {
                if !comma_insert_keeps_letters(&chars, at) {
                    continue;
                }
                let (inserted, _) = insert_commas(&chars, &[at]);
                assert_eq!(
                    parse_cmavo_form(&inserted).as_deref(),
                    Some(plain.as_str()),
                    "comma in {word} at {at} gives {inserted}"
                );
                if at > 0 && at < chars.len() {
                    let (doubled, _) = insert_commas(&chars, &[at, at]);
                    assert_eq!(
                        parse_cmavo_form(&doubled).as_deref(),
                        Some(plain.as_str()),
                        "doubled comma in {word} at {at} gives {doubled}"
                    );
                }
            }
            if chars.len() <= 6 && chars.iter().all(|value| !value.is_whitespace()) {
                for left in 0..=chars.len() {
                    if !comma_insert_keeps_letters(&chars, left) {
                        continue;
                    }
                    for right in left..=chars.len() {
                        if !comma_insert_keeps_letters(&chars, right) {
                            continue;
                        }
                        let (inserted, _) = insert_commas(&chars, &[left, right]);
                        assert_eq!(
                            parse_cmavo_form(&inserted).as_deref(),
                            Some(plain.as_str()),
                            "commas in {word} at {left} and {right} give {inserted}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn acute_on_a_diphthong_offglide_matches_the_first_vowel() {
        // Issue #1103. The mark on either vowel of ai, ei, oi, or au is the same stress.
        // Issue #1099. Canonical text keeps that mark on the first vowel.
        for (offglide, first) in [
            ("baúrbro", "báurbro"),
            ("baúrba'i", "báurba'i"),
            ("baúrbrodybra", "báurbrodybra"),
            ("baúnrbro", "báunrbro"),
            ("baúnrba'i", "báunrba'i"),
            ("baúnrbrodybra", "báunrbrodybra"),
            ("maí'ybroda", "mái'ybroda"),
            ("maí'y", "mái'y"),
            ("baúr", "báur"),
            ("baún", "báun"),
            ("baúr", "báúr"),
        ] {
            assert_eq!(
                acute_signature(offglide),
                acute_signature(first),
                "{offglide} and {first}"
            );
        }
        assert_eq!(stress_marked_output("mái'ybroda"), "máĭ'y bróda");
        assert_eq!(stress_marked_output("maí'ybroda"), "máĭ'y bróda");
        assert_eq!(
            stress_marked_output("báurbro"),
            stress_marked_output("baúrbro")
        );
        // Issue #1099. The canonical spelling and a second lex of that spelling
        // name the same words.
        let maiy = stress_marked_output("mái'y");
        assert_eq!(maiy, stress_marked_output("maí'y"));
        assert_eq!(maiy, "máĭ'y");
        assert_eq!(word_kind_phonemes(&maiy), word_kind_phonemes("mái'y"));
        assert_eq!(word_kind_phonemes(&maiy), word_kind_phonemes("maí'y"));
        let phrase = stress_marked_output("mái'ybroda");
        assert_eq!(phrase, stress_marked_output("maí'ybroda"));
        assert_eq!(
            word_kind_phonemes(&phrase),
            word_kind_phonemes("mái'ybroda")
        );
        assert_eq!(stress_marked_output(&phrase), phrase);
        // A rising pair is a glide plus a vowel. A mark on the glide stays dropped.
        assert_eq!(acute_signature("íabu"), acute_signature("iabu"));
        assert_eq!(acute_signature("úa"), acute_signature("ua"));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn moving_an_offglide_acute_keeps_the_segmentation() {
        let mut sources = Vec::new();
        for head in [
            "", "b", "m", "kl", "t", "br", "k", "brod", "brodyb", "tadyk", "citkak", "bi'", "klam",
        ] {
            for (first, second) in [("a", "i"), ("e", "i"), ("o", "i"), ("a", "u")] {
                for tail in [
                    "", "bro", "ba'i", "brodybra", "nrbro", "nrba'i", "'y", "'ybroda", "rbro", "r",
                    "n", "broda", "'ybra", "nbrtybra",
                ] {
                    let acute_second = if second == "i" { "í" } else { "ú" };
                    let acute_first: String = first.chars().map(acute_vowel).collect();
                    sources.push(format!("{head}{first}{acute_second}{tail}"));
                    sources.push(format!("{head}{first},{acute_second}{tail}"));
                    sources.push(format!("{head}{acute_first}{acute_second}{tail}"));
                }
            }
        }
        assert!(
            sources.len() > 100,
            "the generated diphthong set is too small"
        );
        for required in [
            "brodaí",
            "citkakeí",
            "bi'aíbroda",
            "brodybaúrbro",
            "tadykaíbro",
            "baúrbro",
            "baúr",
            "klamaí'ybra",
            "kaúnbrtybra",
            "brodaín",
            "bi'aí",
        ] {
            assert!(
                sources.iter().any(|source| source == required),
                "{required} is missing from the diphthong set"
            );
        }
        for source in sources {
            let moved = relocate_offglide_acute(&source);
            assert_ne!(moved, source, "{source} has an off-glide acute to move");
            assert_eq!(
                acute_signature(&source),
                acute_signature(&moved),
                "{source} -> {moved}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn a_comma_inside_a_word_keeps_the_segmentation() {
        // Issue #1106. A comma is a syllable mark. It does not change the word.
        for (with_comma, plain) in [
            ("d,y", "dy"),
            ("tád,yba'i", "tádyba'i"),
            ("brod,ybra", "brodybra"),
            ("kanbrt,ybra", "kanbrtybra"),
            ("bród,y", "bródy"),
            ("tady,'kla", "tady'kla"),
            ("tady',kla", "tady'kla"),
            ("tad'ykla", "tad'ykla"),
            ("ba',i", "ba'i"),
            ("y,'y", "y'y"),
            ("y',y", "y'y"),
            ("y,yy", "yyy"),
            ("y,yy bu", "yyy bu"),
            ("miy,y", "miyy"),
            ("maii,an", "maiian"),
            ("ba'a,e", "ba'ae"),
            ("aii,a", "aiia"),
            ("sli,nku'i", "slinku'i"),
        ] {
            let commas = comma_indexes_of(with_comma);
            assert_eq!(
                segment_signature(with_comma, &commas, true),
                segment_signature(plain, &[], true),
                "{with_comma} and {plain}"
            );
        }
        let words = comma_property_words();
        assert!(words.len() > 100, "the comma word set is too small");
        for word in words {
            let base = segment_signature(&word, &[], true);
            let chars: Vec<char> = word.chars().collect();
            for at in 0..=chars.len() {
                if !comma_insert_keeps_letters(&chars, at) {
                    continue;
                }
                let (inserted, indexes) = insert_commas(&chars, &[at]);
                assert_eq!(
                    segment_signature(&inserted, &indexes, true),
                    base,
                    "comma in {word} at {at} gives {inserted}"
                );
                if at > 0 && at < chars.len() {
                    let (doubled, doubled_indexes) = insert_commas(&chars, &[at, at]);
                    assert_eq!(
                        segment_signature(&doubled, &doubled_indexes, true),
                        base,
                        "doubled comma in {word} at {at} gives {doubled}"
                    );
                }
            }
            if chars.len() <= 6 && chars.iter().all(|value| !value.is_whitespace()) {
                for left in 0..=chars.len() {
                    if !comma_insert_keeps_letters(&chars, left) {
                        continue;
                    }
                    for right in left..=chars.len() {
                        if !comma_insert_keeps_letters(&chars, right) {
                            continue;
                        }
                        let (inserted, indexes) = insert_commas(&chars, &[left, right]);
                        assert_eq!(
                            segment_signature(&inserted, &indexes, true),
                            base,
                            "commas in {word} at {left} and {right} give {inserted}"
                        );
                    }
                }
            }
        }
    }

    #[requires(!source.is_empty())]
    #[ensures(true)]
    fn word_kind_phonemes(source: &str) -> Vec<String> {
        let attempt = crate::segment_words_with_modifiers_with_options_and_source_id_attempt(
            source,
            &MorphologyOptions::default(),
            None,
        );
        let words = attempt
            .into_data()
            .result
            .unwrap_or_else(|_| panic!("{source}"));
        words.iter().map(|word| word.to_string()).collect()
    }

    #[requires(!source.is_empty())]
    #[ensures(!ret.is_empty())]
    fn acute_signature(source: &str) -> String {
        // A rejection quotes the source. The acute can sit on either vowel there.
        // Move that echo before the compare. Accepted phonemes stay as written.
        let signature = segment_signature(source, &[], false);
        if signature.starts_with("err:") {
            relocate_offglide_acute(&signature)
        } else {
            signature
        }
    }

    #[requires(!source.is_empty())]
    #[ensures(!ret.is_empty())]
    fn segment_signature(source: &str, comma_indexes: &[usize], strip_commas: bool) -> String {
        let attempt = crate::segment_words_with_modifiers_with_options_and_source_id_attempt(
            source,
            &crate::MorphologyOptions::default(),
            None,
        );
        let data = attempt.into_data();
        let render = |text: &str| {
            if strip_commas {
                strip_signature_commas(text)
            } else {
                text.to_owned()
            }
        };
        let warnings = data
            .warnings
            .iter()
            .map(|warning| {
                format!(
                    "{:?}:{}:{}:{}",
                    warning.kind,
                    map_comma_pos(warning.char_start, comma_indexes),
                    map_comma_pos(warning.char_end, comma_indexes),
                    render(&warning.text)
                )
            })
            .collect::<Vec<_>>()
            .join(",");
        // Compare classes, character spans, and phonemes.
        // Each inserted comma shifts later indexes. Byte spans differ when an acute is wider.
        let adjust_prefix_index = |prefix: &str, index: usize| {
            if !strip_commas {
                return index;
            }
            let skipped = prefix
                .chars()
                .take(index)
                .filter(|value| *value == ',')
                .count();
            index.saturating_sub(skipped)
        };
        let format_detail = |detail: Option<&crate::MorphologyErrorDetail>| {
            let Some(detail) = detail else {
                return "none".to_owned();
            };
            match detail.as_data() {
                data!(crate::MorphologyErrorDetail::InvalidLujvo {
                    parsed_prefix,
                    rafsi_start,
                    expected,
                    ends_on_y,
                }) => {
                    let prefix = parsed_prefix.as_deref().unwrap_or("");
                    format!(
                        "invalid-lujvo:{}:{}:{expected:?}:{ends_on_y}",
                        render(prefix),
                        adjust_prefix_index(prefix, *rafsi_start)
                    )
                }
                data!(crate::MorphologyErrorDetail::IncompleteLujvo {
                    parsed_prefix,
                    rafsi_start,
                    expected,
                    ends_on_y,
                }) => format!(
                    "incomplete-lujvo:{}:{}:{expected:?}:{ends_on_y}",
                    render(parsed_prefix),
                    adjust_prefix_index(parsed_prefix, *rafsi_start)
                ),
                data!(crate::MorphologyErrorDetail::FuhivlaContainsY) => "fuhivla-y".to_owned(),
                data!(crate::MorphologyErrorDetail::Slinkuhi) => "slinkuhi".to_owned(),
                data!(crate::MorphologyErrorDetail::ExpectedWord { expected }) => {
                    format!("expected:{expected:?}")
                }
                data!(crate::MorphologyErrorDetail::InvalidZoiDelimiter { reason }) => {
                    format!("zoi-delimiter:{reason:?}")
                }
                data!(crate::MorphologyErrorDetail::Phonotactic { reason }) => {
                    format!("phonotactic:{reason:?}")
                }
            }
        };
        let body = match data.result {
            Ok(words) => words
                .iter()
                .map(|word| {
                    let spans = word
                        .source_spans()
                        .iter()
                        .map(|span| {
                            format!(
                                "{}:{}",
                                map_comma_pos(span.char_start, comma_indexes),
                                map_comma_pos(span.char_end, comma_indexes)
                            )
                        })
                        .collect::<Vec<_>>()
                        .join(",");
                    let parts = match word.as_data() {
                        data!(crate::WordLike::PlainWord(plain)) => plain
                            .lujvo_parts()
                            .map(|parts| {
                                parts
                                    .iter()
                                    .map(|part| render(part.phonemes().as_str()))
                                    .collect::<Vec<_>>()
                                    .join("+")
                            })
                            .unwrap_or_default(),
                        _ => String::new(),
                    };
                    format!("{}:[{spans}]:{parts}", render(&word.to_string()))
                })
                .collect::<Vec<_>>()
                .join(" "),
            Err(error) => match error {
                crate::MorphologyError::Invalid {
                    kind,
                    char_start,
                    char_end,
                    text,
                    detail,
                    ..
                } => format!(
                    "err:{kind:?}:{}:{}:{}:{}",
                    map_comma_pos(char_start, comma_indexes),
                    map_comma_pos(char_end, comma_indexes),
                    render(&text),
                    format_detail(detail.as_ref())
                ),
                crate::MorphologyError::UnterminatedZoiQuote {
                    char_offset,
                    delimiter,
                    ..
                } => format!(
                    "err:zoi:{}:{}",
                    map_comma_pos(char_offset, comma_indexes),
                    render(&delimiter)
                ),
                other => format!("err:{other:?}"),
            },
        };
        format!("{body} warn:[{warnings}]")
    }

    #[requires(true)]
    #[ensures(ret <= pos)]
    fn map_comma_pos(pos: usize, comma_indexes: &[usize]) -> usize {
        pos - comma_indexes.iter().filter(|at| **at < pos).count()
    }

    #[requires(at <= chars.len())]
    #[ensures(true)]
    fn comma_insert_keeps_letters(chars: &[char], at: usize) -> bool {
        at == 0
            || at == chars.len()
            || (!chars[at - 1].is_whitespace() && !chars[at].is_whitespace())
    }

    #[requires(positions.iter().all(|at| *at <= chars.len()))]
    #[ensures(ret.1.len() == positions.len())]
    fn insert_commas(chars: &[char], positions: &[usize]) -> (String, Vec<usize>) {
        let mut pending = positions.to_vec();
        pending.sort_unstable();
        let mut text = String::new();
        let mut indexes = Vec::new();
        let mut cursor = 0;
        for (index, value) in chars.iter().copied().enumerate() {
            while cursor < pending.len() && pending[cursor] == index {
                indexes.push(text.chars().count());
                text.push(',');
                cursor += 1;
            }
            text.push(value);
        }
        while cursor < pending.len() {
            indexes.push(text.chars().count());
            text.push(',');
            cursor += 1;
        }
        (text, indexes)
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|index| text.chars().nth(*index) == Some(',')))]
    fn comma_indexes_of(text: &str) -> Vec<usize> {
        text.chars()
            .enumerate()
            .filter(|(_, value)| *value == ',')
            .map(|(index, _)| index)
            .collect()
    }

    #[requires(true)]
    #[ensures(!ret.contains(','))]
    fn strip_signature_commas(text: &str) -> String {
        text.chars().filter(|value| *value != ',').collect()
    }

    #[requires(!source.is_empty())]
    #[ensures(!ret.is_empty())]
    fn relocate_offglide_acute(source: &str) -> String {
        let mut chars: Vec<char> = source.chars().collect();
        let mut index = 0;
        while index < chars.len() {
            let semivowel = match chars[index] {
                'í' => 'i',
                'ú' => 'u',
                _ => {
                    index += 1;
                    continue;
                }
            };
            if is_diphthong_semivowel(&chars, index, semivowel)
                && let Some((vowel_index, vowel)) = previous_non_comma(&chars, index)
            {
                chars[vowel_index] = acute_vowel(vowel);
                chars[index] = semivowel;
            }
            index += 1;
        }
        chars.into_iter().collect()
    }

    #[requires(true)]
    #[ensures(ret.len() > 100)]
    fn comma_property_words() -> Vec<String> {
        let mut words = Vec::new();
        for onset in ["", "b", "c", "d", "k", "l", "m", "t", "kl", "br", "cm"] {
            for nucleus in [
                "a", "e", "i", "o", "u", "ai", "ei", "oi", "au", "ia", "ua", "y", "a'i", "a'a",
            ] {
                let word = format!("{onset}{nucleus}");
                if word.chars().count() >= 2 {
                    words.push(word);
                }
            }
        }
        words.extend(
            [
                "dy",
                "cy",
                "yy",
                "yyy",
                "yyy bu",
                "miyy",
                "maiian",
                "ba'ae",
                "ba'ai",
                "aiia",
                "babba",
                "apti",
                "y'y",
                "ybu",
                "ba'i",
                "coi",
                "шои",
                "ъъ",
                "аааа",
                ".маан.",
                ".мааан.",
                "mi",
                "lo",
                "le",
                "broda",
                "klama",
                "gerku",
                "tadni",
                "tadykla",
                "brodybra",
                "kanbrtybra",
                "tadyba'i",
                "tádyba'i",
                "báurbro",
                "baurbro",
                "baunrbro",
                "báunrbro",
                "bródy",
                "mái'ybroda",
                "mái'y",
                "cmajria",
                "kanria",
                "melxior",
                "namzi",
                "spageti",
                "klama'yklama",
                "kaiklama",
                "káiklama",
                "zois.",
                "meiin.",
                "tady'kla",
                "tad'ykla",
                "andj",
                "ants",
                "cy.bu",
                "mi klama",
                "ta dy ba'i",
                "kái brodybra",
                "donri",
                "blanu",
                "cmene",
                "bajra",
                "facki",
                "jbena",
                "nelci",
                "prenu",
                "xamgu",
                "zdani",
                "bruna",
                "mensi",
                "patfu",
                "mamta",
                "dunda",
                "bevri",
                "ciska",
                "fanva",
                "gunka",
                "katna",
                "lumci",
                "morji",
                "penmi",
                "rinka",
                "sutra",
                "tcidu",
                "viska",
                "xruti",
                "zbasu",
                "broda brode",
                "la baur.",
                "la .baur.",
            ]
            .into_iter()
            .map(str::to_string),
        );
        words.sort();
        words.dedup();
        words
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stressed_final_cmavo_nucleus_and_cvcy_lujvo_follow_camxes() {
        // Camxes-morpho classes, with uppercase vowels for stress.
        // A foreign word there is a rejection here.
        let splits = [
            (
                "kái brodybra",
                "Cmavo:káĭ | Lujvo:rafsi:bród+hyphen:y+rafsi:bra",
            ),
            (
                "kaibrodybra",
                "Cmavo:kaĭ | Lujvo:rafsi:bród+hyphen:y+rafsi:bra",
            ),
            ("káibro", "Lujvo:rafsi:káĭ+rafsi:bro"),
            ("mÍklama", "Gismu:míkla | Cmavo:ma"),
            ("miklama", "Cmavo:mi | Gismu:kláma"),
            ("tádyba'i", "Cmavo:tá | Cmavo:dy | Cmavo:ba'i"),
            ("tádybá'i", "Cmavo:tá | Cmavo:dy | Cmavo:bá'i"),
            (
                "tádykanbrtybra",
                "Cmavo:tá | Cmavo:dy | Lujvo:rafsi:kánbrt+hyphen:y+rafsi:bra",
            ),
            ("tadyba'i", "Lujvo:rafsi:tad+hyphen:y+rafsi:bá'i"),
            ("tádybai", "Lujvo:rafsi:tád+hyphen:y+rafsi:baĭ"),
            ("tadybai", "Lujvo:rafsi:tád+hyphen:y+rafsi:baĭ"),
            ("tádyklama", "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Cmavo:ma"),
            (
                "tádyklamami",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Cmavo:ma | Cmavo:mi",
            ),
            ("tádybroda", "Lujvo:rafsi:tád+hyphen:y+rafsi:bro | Cmavo:da"),
            ("tádybaido", "Lujvo:rafsi:tád+hyphen:y+rafsi:baĭ | Cmavo:do"),
            ("tadyklama", "Lujvo:rafsi:tad+hyphen:y+rafsi:kláma"),
            ("tá dyba'i", "Cmavo:tá | Cmavo:dy | Cmavo:ba'i"),
            ("brodyklama", "Lujvo:rafsi:brod+hyphen:y+rafsi:kláma"),
            ("klama'yklama", "Lujvo:rafsi:klama+hyphen:'y+rafsi:kláma"),
            ("KLAmami", "Gismu:kláma | Cmavo:mi"),
            ("klamami", "Fuhivla:klamámi"),
            ("mÍ klama", "Cmavo:mí | Gismu:kláma"),
            ("kái", "Cmavo:káĭ"),
            ("bá'aklama", "Cmavo:bá'a | Gismu:kláma"),
            ("kái,klama", "Lujvo:rafsi:káĭ+rafsi:kla | Cmavo:ma"),
            // Unstressed CVC y, then a brivla that ends before the next word.
            (
                "tadyklámami",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:kláma | Cmavo:mi",
            ),
            (
                "tadybá'imi",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:bá'i | Cmavo:mi",
            ),
            (
                "tadyklámabróda",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:kláma | Gismu:bróda",
            ),
            (
                "tadybródado",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:bróda | Cmavo:do",
            ),
            (
                "tadyklámado",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:kláma | Cmavo:do",
            ),
            (
                "tadykanbrtyklámami",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:kanbrt+hyphen:y+rafsi:kláma | Cmavo:mi",
            ),
            (
                "tadybrábrodo",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:brá+rafsi:bro | Cmavo:do",
            ),
            (
                "tadyspagétimi",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:spagéti | Cmavo:mi",
            ),
            // A cmavo, then a brivla that ends before the next word.
            (
                "tadyklámamibródado",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:kláma | Cmavo:mi | Gismu:bróda | Cmavo:do",
            ),
            (
                "tadybá'imibródado",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:bá'i | Cmavo:mi | Gismu:bróda | Cmavo:do",
            ),
            (
                "tadyspagétimibródado",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:spagéti | Cmavo:mi | Gismu:bróda | Cmavo:do",
            ),
            (
                "mi tadyklámami",
                "Cmavo:mi | Lujvo:rafsi:tad+hyphen:y+rafsi:kláma | Cmavo:mi",
            ),
            // Stressed CVC y short-final, then a brivla that ends before the next word.
            (
                "tádyklabródado",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Gismu:bróda | Cmavo:do",
            ),
            (
                "tádyklaklámami",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Gismu:kláma | Cmavo:mi",
            ),
            (
                "tádybrobródado",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:bro | Gismu:bróda | Cmavo:do",
            ),
            (
                "tádyklamibródado",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Cmavo:mi | Gismu:bróda | Cmavo:do",
            ),
            (
                "tádyklamimibródado",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Cmavo:mi | Cmavo:mi | Gismu:bróda | Cmavo:do",
            ),
            (
                "tádyklabródamiklámado",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Gismu:bróda | Cmavo:mi | Gismu:kláma | Cmavo:do",
            ),
            (
                "tádyklami bródado",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Cmavo:mi | Gismu:bróda | Cmavo:do",
            ),
            (
                "tádyklamibróda",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Cmavo:mi | Gismu:bróda",
            ),
            (
                "tádyklamibrodado",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Cmavo:mi | Fuhivla:brodádo",
            ),
            (
                "tádyklabródaklámado",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Gismu:bróda | Gismu:kláma | Cmavo:do",
            ),
            // The mark on `klá` blocks the short final. This stays three cmavo and a gismu.
            (
                "tádyklámami",
                "Cmavo:tá | Cmavo:dy | Gismu:kláma | Cmavo:mi",
            ),
            (
                "tadykláma mi",
                "Lujvo:rafsi:tad+hyphen:y+rafsi:kláma | Cmavo:mi",
            ),
            ("tadyklamado", "Lujvo:rafsi:tad+hyphen:y+rafsi:klamádo"),
            (
                "tádyklamado",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:kla | Cmavo:ma | Cmavo:do",
            ),
            (
                "tádybrodado",
                "Lujvo:rafsi:tád+hyphen:y+rafsi:bro | Cmavo:da | Cmavo:do",
            ),
        ];
        for (source, expected) in splits {
            assert_eq!(morphology_classes(source), expected, "{source}");
        }
        // Camxes consumes the lujvo `kAibro` and the cmavo `dy`, then fails
        // at `bra`. The chunk stays rejected. The error is that tail.
        // A comma does not hide the cluster, so `kái,brodybra` fails the same way.
        // The mark on the second vowel of `kaí` stresses that nucleus.
        // `kaíbrodybra` means the same as `káibrodybra`.
        // Camxes reads only the first vowel and splits `kaI` plus `brodybra`.
        for source in [
            "káibrodybra",
            "kaíbrodybra",
            "báibrodybra",
            "káubrodybra",
            "péibrodybra",
            "sóibrodybra",
            "kái,brodybra",
        ] {
            assert_unrecognized_word_tail(source, "bra");
        }
        // `tády'bai` is not a CVCy lujvo: the stressed alternative has no h.
        // The apostrophe is still illegal. Camxes rejects the chunk.
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            "tády'bai",
            &MorphologyOptions::default(),
            None,
        )
        .expect_err("tády'bai");
        let crate::MorphologyError::Invalid { kind, .. } = &error else {
            panic!("tády'bai is an invalid-word error, got {error:?}");
        };
        assert_eq!(*kind, MorphologyErrorKind::InvalidApostrophe);
        let diagnostic = error.to_diagnostic(None, "tády'bai").expect("tády'bai");
        assert_eq!(diagnostic.code, "morphology.invalid-apostrophe");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cvcy_lujvo_exclusion_accepts_a_brivla_that_ends_early() {
        // `!CVCy_lujvo` is a prefix check. The brivla core can end before the
        // candidate, and `post_word` then reads the next word.
        for source in [
            "tadyklámami",
            "tadybá'imi",
            "tadyklámabróda",
            "tadybródado",
            "tadyklámado",
            "tadykanbrtyklámami",
            "tadybrábrodo",
            "tadyspagétimi",
            "tádyklabródado",
            "tádyklaklámami",
            "tádybrobródado",
            "tádyklamibródado",
            "tadyklámamibródado",
            "tadybá'imibródado",
            "tadyspagétimibródado",
            "tádyklamimibródado",
            "tádyklabródamiklámado",
            "tádyklami bródado",
            "tádyklamibróda",
            "tádyklamibrodado",
            "tádyklabródaklámado",
            "tadykláma",
            "tadyklamami",
            "tádyklama",
            "tádyklamami",
            "tadyba'i",
            "tádybai",
        ] {
            let chars = text_chars(source);
            assert!(
                starts_with_cvcy_lujvo_chars(&chars, 0),
                "{source} is a CVCy lujvo"
            );
        }
        // A stressed CVC whose next syllable is also stressed is not this lujvo.
        // `ba'i` after that CVC is a cmavo, not a short final.
        for source in ["tádyklámami", "tádyba'i", "tádybá'i"] {
            let chars = text_chars(source);
            assert!(
                !starts_with_cvcy_lujvo_chars(&chars, 0),
                "{source} is not a CVCy lujvo"
            );
        }
    }

    #[requires(!source.is_empty() && !tail.is_empty())]
    #[ensures(true)]
    fn assert_unrecognized_word_tail(source: &str, tail: &str) {
        let error = crate::segment_words_with_modifiers_with_options_and_source_id(
            source,
            &MorphologyOptions::default(),
            None,
        )
        .expect_err(source);
        let crate::MorphologyError::Invalid {
            kind,
            char_start,
            char_end,
            text,
            detail,
            ..
        } = &error
        else {
            panic!("{source} is an invalid-word error, got {error:?}");
        };
        assert_eq!(*kind, MorphologyErrorKind::UnrecognizedWord, "{source}");
        assert!(detail.is_none(), "{source} detail is {detail:?}");
        assert_eq!(text, tail, "{source}");
        let source_chars = source.chars().count();
        let tail_chars = tail.chars().count();
        assert_eq!(*char_end, source_chars, "{source}");
        assert_eq!(*char_start, source_chars - tail_chars, "{source}");
        let diagnostic = error.to_diagnostic(None, source).expect(source);
        assert_eq!(diagnostic.code, "morphology.unrecognized-word", "{source}");
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn segment_and_lujvo_pair_matrices_are_equivalent() {
        for first in phonotactics::CONSONANT_ORDER_FOR_TEST.chars() {
            for second in phonotactics::CONSONANT_ORDER_FOR_TEST.chars() {
                assert_eq!(
                    phonotactics::consonant_pair_class_for_test(first, second),
                    crate::lujvo::consonant_pair_class(first, second),
                    "{first}{second}"
                );
            }
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn morphology_recognition_cache_starts_with_no_slots() {
        for char_count in [0, 1, 5, 32, 4_000] {
            let cache = MorphologyRecognitionCache::new(&vec!['a'; char_count]);

            assert_eq!(cache.char_count(), char_count);
            assert_eq!(
                cache.allocated_slots(),
                0,
                "char_count={char_count} allocated a table before any key was stored"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn recognition_cache_owns_its_text_and_nucleus_answers() {
        let mut chars = ['m', 'i'];
        let cmavo = MorphologyRecognitionCache::new(&chars);
        assert!(cmavo.nuclei().starts(1));
        assert!(cmavo_word_slice_with_cache(0, 2, &cmavo));

        chars = ['b', 't'];
        let consonants = MorphologyRecognitionCache::new(&chars);
        assert!(!consonants.nuclei().starts(1));
        assert!(!cmavo_word_slice_with_cache(0, 2, &consonants));

        assert_eq!(cmavo.chars(), &['m', 'i']);
        assert!(cmavo.nuclei().starts(1));
        assert!(cmavo_word_slice_with_cache(0, 2, &cmavo));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cached_lujvo_analysis_matches_wrapper_results() {
        let cases = [
            "coi",
            "klama",
            "jetcybolxada",
            "spageti",
            "alis",
            "xlaglymlu",
            "jbaugri",
            "coi klama",
            "zgikemfi'inalka'esefsysajyke'ejvekemsefsyda'atoiflike'ejvejagborkemjilryjvesefsyborxenze'a",
        ];

        for source in cases {
            let chars = text_chars(source);
            let expected = analyze_lujvo_part_ranges_chars(&chars);
            let cache = MorphologyRecognitionCache::new(&chars);
            let actual =
                analyze_lujvo_part_ranges_chars_with_cache(&RecognitionSpelling::whole(cache));

            assert_eq!(actual, expected, "{source}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cached_slice_helpers_match_wrapper_results() {
        let cases = [
            "coi",
            "klama",
            "jetcybolxada",
            "spageti",
            "alis",
            "xlaglymlu",
            "jbaugri",
            "coi klama",
            "jbojevysofkemsuzgugje'ake'eborkemfaipaltrusi'oke'ekemgubyseltru",
        ];

        for source in cases {
            let chars = text_chars(source);
            for (start, end) in selected_ranges(chars.len()) {
                assert_cached_slice_helpers_match_wrappers(source, &chars, start, end);
            }
        }
    }

    #[requires(start <= end && end <= chars.len())]
    #[ensures(true)]
    fn assert_cached_slice_helpers_match_wrappers(
        source: &str,
        chars: &[char],
        start: usize,
        end: usize,
    ) {
        let cache = MorphologyRecognitionCache::new(chars);
        assert_eq!(
            cmavo_word_slice_with_cache(start, end, &cache),
            cmavo_word_slice(chars, start, end),
            "{source} {start}..{end} cmavo"
        );
        assert_eq!(
            brivla_word_slice_with_cache(start, end, &cache),
            brivla_word_slice(chars, start, end),
            "{source} {start}..{end} brivla"
        );
        assert_eq!(
            is_lujvo_slice_with_cache(start, end, &cache),
            is_lujvo_slice(chars, start, end),
            "{source} {start}..{end} lujvo"
        );
        assert_eq!(
            is_fuhivla_shape_slice_with_cache(start, end, &cache),
            is_fuhivla_shape_slice(chars, start, end),
            "{source} {start}..{end} fuhivla"
        );
        assert_eq!(
            lojban_word_slice_with_cache(start, end, &cache),
            lojban_word_slice(chars, start, end),
            "{source} {start}..{end} word"
        );
        assert_eq!(
            slinkuhi_slice_with_cache(start, end, &cache),
            slinkuhi_slice(chars, start, end),
            "{source} {start}..{end} slinkuhi"
        );
        assert_eq!(
            rafsi_string_starts_slice_with_cache(start, end, &cache),
            rafsi_string_starts_slice(chars, start, end),
            "{source} {start}..{end} rafsi string"
        );
        assert_eq!(
            post_word_slice_with_cache(start, end, &cache),
            post_word_slice(chars, start, end),
            "{source} {start}..{end} post-word"
        );
        assert_eq!(
            starts_with_cvcy_lujvo_chars_with_cache(start, end, &cache),
            starts_with_cvcy_lujvo_chars(&chars[..end], start),
            "{source} {start}..{end} CVC-y lujvo"
        );
    }

    #[requires(true)]
    #[ensures(ret.iter().all(|(start, end)| start <= end && *end <= char_count))]
    fn selected_ranges(char_count: usize) -> Vec<(usize, usize)> {
        let mut ranges = vec![(0, char_count), (char_count, char_count)];
        if char_count > 0 {
            ranges.push((0, 1));
            ranges.push((1, char_count));
        }
        if char_count > 3 {
            ranges.push((0, 3));
            ranges.push((2, char_count));
        }
        if char_count > 8 {
            ranges.push((3, 8));
        }
        ranges.sort_unstable();
        ranges.dedup();
        ranges
    }

    /// Body executions for `cíniconulová` repeated `groups` times.
    ///
    /// The repeated piece is 12 characters. `tcíniconuloválsicu` is 18
    /// characters, not 12. The cap is the key space: 29 two-index slots, 8
    /// three-index maps, and 1 four-index map. A body runs once per stored
    /// key, so the count cannot pass that space. Growth from one size to the
    /// next stays inside four times the four-index ratio.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stressed_cmavo_groups_execute_polynomially_many_recognizer_bodies() {
        let mut previous_bodies = 0u64;
        let mut previous_n = 0u64;
        for groups in 1..=3 {
            let input = "cíniconulová".repeat(groups);
            let char_count = input.chars().count();
            let cap = recognition_key_space(char_count);
            let counter = super::recognition_cache::begin_recognition_body_budget(cap);
            let words = crate::segment_words_for_display_with_options_and_source_id(
                &input,
                &crate::MorphologyOptions::default(),
                None,
            )
            .unwrap_or_else(|error| panic!("{input}: {error}"));
            let bodies = counter.count();
            assert!(!words.words.is_empty(), "{input}");
            assert!(
                bodies <= cap,
                "groups={groups} chars={char_count} bodies={bodies} cap={cap}"
            );
            assert!(
                bodies > previous_bodies,
                "groups={groups} bodies={bodies} previous={previous_bodies}"
            );
            if previous_bodies > 0 {
                let n = u64::try_from(char_count).unwrap_or(u64::MAX);
                assert!(
                    bodies.saturating_mul(previous_n.saturating_pow(4))
                        <= previous_bodies
                            .saturating_mul(n.saturating_pow(4))
                            .saturating_mul(4),
                    "groups={groups} bodies={bodies} previous={previous_bodies} n={n} previous_n={previous_n}"
                );
            }
            previous_bodies = bodies;
            previous_n = u64::try_from(char_count).unwrap_or(u64::MAX);
        }
    }

    /// Body executions for `tádykla`, then `mibróda` repeated `groups` times, then `do`.
    ///
    /// Camxes-morpho splits each copy into the cmavo `mi` and the gismu `bróda`.
    /// The lujvo is `tádykla`, and the last word is the cmavo `do`. The cap is
    /// the same key space as the stressed-cmavo groups. A body runs once per
    /// stored key. Growth from one size to the next stays inside four times
    /// the four-index ratio.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn cvcy_prefix_cmavo_brivla_chain_executes_polynomially_many_recognizer_bodies() {
        let mut previous_bodies = 0u64;
        let mut previous_n = 0u64;
        for groups in 1..=3 {
            let input = format!("tádykla{}do", "mibróda".repeat(groups));
            let char_count = input.chars().count();
            let cap = recognition_key_space(char_count);
            let counter = super::recognition_cache::begin_recognition_body_budget(cap);
            let got = morphology_classes(&input);
            let bodies = counter.count();
            let mut expected = String::from("Lujvo:rafsi:tád+hyphen:y+rafsi:kla");
            for _ in 0..groups {
                expected.push_str(" | Cmavo:mi | Gismu:bróda");
            }
            expected.push_str(" | Cmavo:do");
            assert_eq!(got, expected, "{input}");
            assert!(
                bodies <= cap,
                "groups={groups} chars={char_count} bodies={bodies} cap={cap}"
            );
            assert!(
                bodies > previous_bodies,
                "groups={groups} bodies={bodies} previous={previous_bodies}"
            );
            if previous_bodies > 0 {
                let n = u64::try_from(char_count).unwrap_or(u64::MAX);
                assert!(
                    bodies.saturating_mul(previous_n.saturating_pow(4))
                        <= previous_bodies
                            .saturating_mul(n.saturating_pow(4))
                            .saturating_mul(4),
                    "groups={groups} bodies={bodies} previous={previous_bodies} n={n} previous_n={previous_n}"
                );
            }
            previous_bodies = bodies;
            previous_n = u64::try_from(char_count).unwrap_or(u64::MAX);
        }
    }

    /// Issue #1083. The acute marks are explicit stress. A brivla has one
    /// stress, on the penultimate syllable (CLL 4.3), and cmavo need none
    /// (CLL 4.2). Each stressed piece here is a five-letter gismu shape with
    /// that stress, and the pieces between them are cmavo. The same breaks
    /// are what `vlasei` already returned for the shorter words before this
    /// change. The apostrophe in the long word is U+2019.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn explicit_stress_segments_the_reported_words() {
        assert_eq!(
            display_words("nolotcíniconuloválsicu"),
            [
                "cmavo:no",
                "cmavo:lo",
                "gismu:tcíni",
                "cmavo:co",
                "cmavo:nu",
                "cmavo:lo",
                "gismu:válsi",
                "cmavo:cu",
            ]
        );
        assert_eq!(
            display_words("danoroidjúnolotcíniconuloválsicunu\u{2019}osárcu"),
            [
                "cmavo:da",
                "cmavo:no",
                "cmavo:ro\u{12d}",
                "gismu:djúno",
                "cmavo:lo",
                "gismu:tcíni",
                "cmavo:co",
                "cmavo:nu",
                "cmavo:lo",
                "gismu:válsi",
                "cmavo:cu",
                "cmavo:nu'o",
                "gismu:sárcu",
            ]
        );
    }

    /// Issue #1119. U+02BC is an apostrophe in a Lojban word. It reads as the
    /// ASCII apostrophe. A longer word with several U+02BC marks normalizes
    /// the same way. The displayed text matches the U+2019 form.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn modifier_letter_apostrophe_reads_as_ascii_apostrophe() {
        let options = MorphologyOptions::default();
        assert_eq!(display_words("jo\u{02bc}a"), ["cmavo:jo'a"]);
        assert_eq!(display_words("jo\u{02bc}a"), display_words("jo'a"));
        assert_eq!(display_words("jo\u{02bc}a"), display_words("jo\u{2019}a"));
        assert_eq!(
            normalize_word_checked_with_options("jo\u{02bc}a", &options).as_deref(),
            Some("jo'a")
        );
        assert_eq!(
            normalize_word_checked_with_options("jo\u{02bc}a", &options),
            normalize_word_checked_with_options("jo\u{2019}a", &options)
        );

        let ascii = "co'a'a";
        let modifier = "co\u{02bc}a\u{02bc}a";
        let curly = "co\u{2019}a\u{2019}a";
        assert_eq!(display_words(modifier), ["cmavo:co'a'a"]);
        assert_eq!(display_words(modifier), display_words(ascii));
        assert_eq!(display_words(modifier), display_words(curly));
        assert_eq!(
            normalize_word_checked_with_options(modifier, &options).as_deref(),
            Some(ascii)
        );
        assert_eq!(
            normalize_word_checked_with_options(modifier, &options),
            normalize_word_checked_with_options(ascii, &options)
        );
        assert_eq!(
            normalize_word_checked_with_options(modifier, &options),
            normalize_word_checked_with_options(curly, &options)
        );

        let curly_text = "danoroidjúnolotcíniconuloválsicunu\u{2019}osárcu";
        let modifier_text = curly_text.replace('\u{2019}', "\u{02bc}");
        assert_eq!(display_words(&modifier_text), display_words(curly_text));
        assert_eq!(
            normalize_word_checked_with_options(&modifier_text, &options),
            normalize_word_checked_with_options(curly_text, &options)
        );
    }

    #[requires(!input.is_empty())]
    #[ensures(!ret.is_empty())]
    fn display_words(input: &str) -> Vec<String> {
        crate::segment_words_for_display_with_options_and_source_id(
            input,
            &crate::MorphologyOptions::default(),
            None,
        )
        .unwrap_or_else(|error| panic!("{input}: {error}"))
        .words
        .iter()
        .map(|word| word.to_string())
        .collect()
    }

    /// 26 two-index tables and 12 three-index tables, 38 in all.
    ///
    /// The two-index tables hold span keys, point keys, and keys with
    /// one flag of a few values. The flags are the initial-rafsi state
    /// of `lujvo_from` and of the lujvo parse, the `y` rule, the head
    /// rule, a syllable kind, a stress terminal, and a word mode. The
    /// three-index tables hold a span or a point with a lookahead end.
    /// They are the `BoundedRecognition` tables, the stress queries,
    /// the chain and head fold queries, and the word candidate query.
    /// `m = char_count + 1`.
    #[requires(char_count < usize::MAX)]
    #[ensures(ret >= 38)]
    fn recognition_key_space(char_count: usize) -> u64 {
        let m = u64::try_from(char_count)
            .unwrap_or(u64::MAX)
            .saturating_add(1);
        let m2 = m.saturating_mul(m);
        let m3 = m2.saturating_mul(m);
        m2.saturating_mul(26).saturating_add(m3.saturating_mul(12))
    }

    /// Hash capacity is at most about twice the stored keys, plus spare
    /// buckets across the 38 tables.
    #[requires(char_count < usize::MAX)]
    #[ensures(ret >= recognition_key_space(char_count))]
    fn recognition_slot_cap(char_count: usize) -> u64 {
        recognition_key_space(char_count)
            .saturating_mul(2)
            .saturating_add(1024)
    }

    /// Slots a nested dense cache allocated for `lo` repeated `char_count / 2`
    /// times. Each suffix kept 18 squares. The shared region has to stay
    /// under that sum.
    #[requires(char_count > 0)]
    #[ensures(ret >= 18)]
    fn nested_dense_slots(char_count: usize) -> u64 {
        let mut total = 0u64;
        let mut len = char_count;
        while len > 0 {
            let stride = u64::try_from(len).unwrap_or(u64::MAX).saturating_add(1);
            total = total.saturating_add(stride.saturating_mul(stride).saturating_mul(18));
            if len < 2 {
                break;
            }
            len -= 2;
        }
        total
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn coda_scan_matches_the_old_recurrence_and_stays_linear() {
        for length in 1..=14 {
            // The old recurrence omits codas before a pause. Compare its
            // medial rule on a run that ends in a vowel-bearing syllable.
            let mut chars = vec!['l'; length];
            chars.push('a');
            let (old_ends, old_calls, old_starts) = legacy_coda_ends(&chars, 0, chars.len());
            let start_steps = super::recognition_cache::begin_syllable_step_budget(length as u64);
            assert_eq!(
                starts_any_syllable(NucleusIndex::new(&chars).read(), 0, chars.len()),
                old_starts,
                "length {length}"
            );
            assert!(
                start_steps.count() <= length as u64,
                "length {length} start steps={}",
                start_steps.count()
            );
            drop(start_steps);
            let steps = super::recognition_cache::begin_syllable_step_budget(length as u64);
            let new_ends = coda_ends(
                NucleusIndex::new(&chars).read(),
                0,
                chars.len(),
                chars.len(),
            );
            assert_eq!(new_ends, old_ends, "length {length}");
            assert!(
                steps.count() <= length as u64,
                "length {length} steps={} cap={length}",
                steps.count()
            );
            assert!(
                old_calls > length as u64 || length < 4,
                "length {length} old calls {old_calls}"
            );
        }
        for (length, published) in [(10u64, 143u64), (13, 609), (16, 2_583), (19, 10_945)] {
            let chars = vec!['l'; usize::try_from(length).unwrap_or(0)];
            let (_ends, calls, _starts) = legacy_coda_ends(&chars, 0, chars.len());
            assert_eq!(calls, published, "length {length}");
            assert!(published > length, "length {length} published {published}");
        }
        let chars = vec!['l'; 64];
        let steps = super::recognition_cache::begin_syllable_step_budget(chars.len() as u64);
        let ends = coda_ends(
            NucleusIndex::new(&chars).read(),
            0,
            chars.len(),
            chars.len(),
        );
        assert_eq!(ends.first().copied(), Some(0));
        assert!(ends.len() <= 2, "{ends:?}");
        assert!(
            steps.count() <= chars.len() as u64,
            "steps={}",
            steps.count()
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn coda_before_pause_uses_the_actual_boundary() {
        // BPFK coda-before-pause permits one consonant or a syllabic
        // consonant followed by another consonant. A medial span is not a pause.
        for (text, expected) in [("m", vec![0, 1]), ("rm", vec![0, 2]), ("jr", vec![0])] {
            let chars = text.chars().collect::<Vec<_>>();
            let index = NucleusIndex::new(&chars);
            assert_eq!(
                coda_ends(index.read(), 0, chars.len(), chars.len()),
                expected,
                "{text}"
            );
        }
        let chars = "rmklama".chars().collect::<Vec<_>>();
        let index = NucleusIndex::new(&chars);
        assert!(!coda_ends(index.read(), 0, 2, chars.len()).contains(&2));
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn syllabic_consonant_run_counts_inner_scan_steps() {
        for reps in [4usize, 8, 12] {
            let input = format!("ba{}a", "rl".repeat(reps));
            let char_count = input.chars().count();
            let body_cap = recognition_key_space(char_count);
            let step_cap = recognition_key_space(char_count);
            let bodies = super::recognition_cache::begin_recognition_body_budget(body_cap);
            let steps = super::recognition_cache::begin_syllable_step_budget(step_cap);
            let words = crate::segment_words_for_display_with_options_and_source_id(
                &input,
                &crate::MorphologyOptions::default(),
                None,
            );
            assert!(
                bodies.count() <= body_cap,
                "reps={reps} bodies={} cap={body_cap}",
                bodies.count()
            );
            assert!(
                steps.count() <= step_cap,
                "reps={reps} chars={char_count} steps={} cap={step_cap}",
                steps.count()
            );
            // Camxes accepts this run as one fu'ivla.
            // The split is `bar`, then `lr` once for each remaining pair, then `la`.
            // The counts above bound that scan.
            let words = words
                .unwrap_or_else(|error| panic!("{input}: {error:?}"))
                .into_data()
                .words;
            assert_eq!(words.len(), 1, "{input}");
            let word = words[0]
                .bare_word()
                .unwrap_or_else(|| panic!("{input}: {words:?}"));
            assert_eq!(word.kind(), crate::WordKind::Fuhivla, "{input}");
            assert_eq!(
                word.phonemes().as_str(),
                format!("bá{}a", "rl".repeat(reps)),
                "{input}"
            );
            let mut expected_syllables = Vec::with_capacity(reps + 1);
            expected_syllables.push("bar");
            expected_syllables.extend(std::iter::repeat_n("lr", reps - 1));
            expected_syllables.push("la");
            let got_syllables =
                pronunciation_syllable_texts(&input).unwrap_or_else(|| panic!("{input} syllables"));
            assert_eq!(
                got_syllables.iter().map(String::as_str).collect::<Vec<_>>(),
                expected_syllables,
                "{input}"
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn repeated_lo_reuses_one_sparse_region() {
        for copies in [20usize, 40, 80] {
            let input = "lo".repeat(copies);
            let char_count = input.chars().count();
            let body_cap = recognition_key_space(char_count);
            let slot_cap = recognition_slot_cap(char_count);
            let dense = nested_dense_slots(char_count);
            let peak = super::recognition_cache::RecognitionSlotPeak::begin();
            let bodies = super::recognition_cache::begin_recognition_body_budget(body_cap);
            let words = display_words(&input);
            assert_eq!(words.len(), copies, "{input}");
            assert!(words.iter().all(|word| word == "cmavo:lo"), "{words:?}");
            assert!(
                bodies.count() <= body_cap,
                "copies={copies} bodies={} cap={body_cap}",
                bodies.count()
            );
            assert!(
                peak.get() <= slot_cap,
                "copies={copies} slots={} cap={slot_cap}",
                peak.get()
            );
            assert!(
                peak.get() < dense,
                "copies={copies} slots={} nested dense slots={dense}",
                peak.get()
            );
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn rejected_vowel_run_allocates_no_dense_square() {
        for copies in [64usize, 256] {
            let input = format!("b{}", "a".repeat(copies));
            let char_count = input.chars().count();
            let square = u64::try_from(char_count)
                .unwrap_or(u64::MAX)
                .saturating_add(1)
                .saturating_pow(2);
            let peak = super::recognition_cache::RecognitionSlotPeak::begin();
            let _result = crate::segment_words_for_display_with_options_and_source_id(
                &input,
                &crate::MorphologyOptions::default(),
                None,
            );
            assert!(
                peak.get() < square,
                "chars={char_count} slots={} one square={square}",
                peak.get()
            );
        }
    }

    /// Inner coda scans on repeated `lo` and `lo'a`.
    ///
    /// Each query visits the syllabic-consonant run only. These strings have
    /// no such run, so doubling the length keeps the step count inside five
    /// times the previous count.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn repeated_lo_and_loa_scan_quadratically() {
        for piece in ["lo", "lo'a"] {
            let mut previous_steps = 0u64;
            let mut previous_n = 0u64;
            let copies = if piece == "lo" {
                [40usize, 80, 160]
            } else {
                [20, 40, 80]
            };
            for copies in copies {
                let input = piece.repeat(copies);
                let n = u64::try_from(input.chars().count()).unwrap_or(u64::MAX);
                let cap = n.saturating_mul(n).saturating_mul(64);
                let steps = super::recognition_cache::begin_syllable_step_budget(cap);
                let words = display_words(&input);
                let got = steps.count();
                assert_eq!(words.len(), copies, "{input}");
                assert!(
                    words.iter().all(|word| word == &format!("cmavo:{piece}")),
                    "{words:?}"
                );
                assert!(got > 0, "{piece} copies={copies} scanned no indexes");
                assert!(
                    got <= cap,
                    "{piece} copies={copies} chars={n} steps={got} cap={cap}"
                );
                if previous_steps > 0 {
                    assert!(
                        got.saturating_mul(previous_n.saturating_pow(2))
                            .saturating_mul(4)
                            <= previous_steps
                                .saturating_mul(n.saturating_pow(2))
                                .saturating_mul(5),
                        "{piece} steps={got} previous={previous_steps} n={n} previous_n={previous_n}"
                    );
                }
                previous_steps = got;
                previous_n = n;
            }
        }
    }

    /// 3,200 copies of `lo`, then 800 copies of `lo'a`, on a 256 KiB thread.
    ///
    /// A Rust stack overflow aborts the process. The segmentation runs in a
    /// child process, so an abort fails this test and leaves the test binary
    /// alive. Native morphology grows the stack at each per-word call. On the
    /// head before that growth, this child aborts.
    #[test]
    #[cfg(not(target_arch = "wasm32"))]
    #[requires(true)]
    #[ensures(true)]
    fn long_unspaced_cmavo_chain_finishes_on_a_small_stack() {
        const CHILD: &str = "JBOTCI_MORPHOLOGY_SMALL_STACK_CHILD";
        if std::env::var_os(CHILD).is_some() {
            let lo = segment_on_small_stack("lo".repeat(3_200));
            assert_eq!(lo.len(), 3_200);
            assert!(lo.iter().all(|word| word == "cmavo:lo"));
            let loa = segment_on_small_stack("lo'a".repeat(800));
            assert_eq!(loa.len(), 800);
            assert!(loa.iter().all(|word| word == "cmavo:lo'a"));
            return;
        }
        let exe = std::env::current_exe().unwrap_or_else(|error| panic!("{error}"));
        let output = std::process::Command::new(exe)
            .args([
                "--exact",
                "segment::tests::long_unspaced_cmavo_chain_finishes_on_a_small_stack",
                "--test-threads=1",
            ])
            .env(CHILD, "1")
            .output()
            .unwrap_or_else(|error| panic!("{error}"));
        let stdout = String::from_utf8_lossy(&output.stdout);
        let stderr = String::from_utf8_lossy(&output.stderr);
        assert!(
            output.status.success()
                && stdout.contains("long_unspaced_cmavo_chain_finishes_on_a_small_stack"),
            "small-stack child status: {}\n{stdout}\n{stderr}",
            output.status
        );
    }

    #[cfg(not(target_arch = "wasm32"))]
    #[requires(!input.is_empty())]
    #[ensures(!ret.is_empty())]
    fn segment_on_small_stack(input: String) -> Vec<String> {
        let handle = std::thread::Builder::new()
            .stack_size(256 * 1024)
            .spawn(move || display_words(&input))
            .unwrap_or_else(|error| panic!("{error}"));
        handle
            .join()
            .unwrap_or_else(|_| panic!("small-stack thread panicked"))
    }

    /// The pre-scan recurrence, counted at each entry to `coda_ends`.
    ///
    /// The numbers at lengths 10, 13, 16, and 19 are the ones measured on the
    /// dense-table head. This copy exists so the scan can be compared with that
    /// recurrence on inputs small enough for the recurrence to finish.
    #[requires(index <= end && end <= chars.len())]
    #[ensures(true)]
    fn legacy_coda_ends(chars: &[char], index: usize, end: usize) -> (Vec<usize>, u64, bool) {
        #[requires(index <= end && end <= chars.len())]
        #[ensures(true)]
        fn coda(chars: &[char], index: usize, end: usize, calls: &mut u64) -> Vec<usize> {
            *calls = calls.saturating_add(1);
            let mut ends = vec![index];
            if index < end
                && is_consonant(chars[index])
                && !starts(chars, index, end, calls)
                && starts(chars, index + 1, end, calls)
            {
                ends.push(index + 1);
            }
            ends
        }
        #[requires(end <= chars.len())]
        #[ensures(true)]
        fn starts(chars: &[char], index: usize, end: usize, calls: &mut u64) -> bool {
            if index >= end {
                return false;
            }
            if !consonantal(chars, index, end, calls).is_empty() {
                return true;
            }
            brivla_onset_has_nucleus_end_at_or_before(NucleusIndex::new(chars).read(), index, end)
        }
        #[requires(end <= chars.len())]
        #[ensures(true)]
        fn consonantal(chars: &[char], index: usize, end: usize, calls: &mut u64) -> Vec<usize> {
            if index >= end
                || !is_consonant(chars[index])
                || !chars
                    .get(index + 1)
                    .is_some_and(|value| is_syllabic(*value))
            {
                return Vec::new();
            }
            coda(chars, index + 1, end, calls)
                .into_iter()
                .filter(|coda_end| *coda_end > index + 1)
                .collect()
        }
        let mut calls = 0;
        let ends = coda(chars, index, end, &mut calls);
        // `starts` calls `coda` again. The published counts above are the first
        // `coda` entry total, so keep that total before the extra lookup.
        let call_count = calls;
        let starts_here = starts(chars, index, end, &mut calls);
        (ends, call_count, starts_here)
    }

    /// Issue #1093. A consonantal syllable can follow a stressed syllable that
    /// ends in a consonant. It can also stand before the stress, after an open
    /// syllable or a closed one. A pair such as `tl` can be that syllable even
    /// when it is not a valid onset. The lists are the camxes syllable splits.
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn consonantal_syllable_fuhivla_match_camxes() {
        let accepted: &[(&str, &str, &str, &[&str])] = &[
            ("kanbrti", "Fuhivla", "kánbrti", &["kan", "br", "ti"]),
            ("tanbrti", "Fuhivla", "tánbrti", &["tan", "br", "ti"]),
            ("kanbrta", "Fuhivla", "kánbrta", &["kan", "br", "ta"]),
            ("tarbrtu", "Fuhivla", "tárbrtu", &["tar", "br", "tu"]),
            (
                "kanbrtana",
                "Fuhivla",
                "kanbrtána",
                &["kan", "br", "ta", "na"],
            ),
            ("kanbrata", "Lujvo", "kanbráta", &["kan", "bra", "ta"]),
            (
                "cmacrntegrale",
                "Fuhivla",
                "cmacrntegrále",
                &["cmac", "rn", "te", "gra", "le"],
            ),
            (
                "tarmrnintegrale",
                "Fuhivla",
                "tarmrnintegrále",
                &["tar", "mr", "nin", "te", "gra", "le"],
            ),
            ("cmacrnte", "Fuhivla", "cmácrnte", &["cmac", "rn", "te"]),
            (
                "kanbrmrti",
                "Fuhivla",
                "kánbrmrti",
                &["kan", "br", "mr", "ti"],
            ),
            (
                "kanbrlnti",
                "Fuhivla",
                "kánbrlnti",
                &["kan", "br", "ln", "ti"],
            ),
            (
                "kanbrmrtana",
                "Fuhivla",
                "kanbrmrtána",
                &["kan", "br", "mr", "ta", "na"],
            ),
            ("kánbrti", "Fuhivla", "kánbrti", &["kán", "br", "ti"]),
            (
                "cmacrntegrále",
                "Fuhivla",
                "cmacrntegrále",
                &["cmac", "rn", "te", "grá", "le"],
            ),
            (
                "tamrnitegrale",
                "Fuhivla",
                "tamrnitegrále",
                &["ta", "mr", "ni", "te", "gra", "le"],
            ),
            (
                "kabrnitegrale",
                "Fuhivla",
                "kabrnitegrále",
                &["ka", "br", "ni", "te", "gra", "le"],
            ),
            (
                "kanrnlati",
                "Fuhivla",
                "kanrnláti",
                &["kan", "rn", "la", "ti"],
            ),
            ("cmajriti", "Fuhivla", "cmajríti", &["cmaj", "ri", "ti"]),
            ("cmagniti", "Fuhivla", "cmagníti", &["cmag", "ni", "ti"]),
            (
                "cmatclatana",
                "Fuhivla",
                "cmatclatána",
                &["cmat", "cla", "ta", "na"],
            ),
            (
                "cidjrspageti",
                "Fuhivla",
                "cidjrspagéti",
                &["cid", "jr", "spa", "ge", "ti"],
            ),
            (
                "barlrlrlrla",
                "Fuhivla",
                "bárlrlrlrla",
                &["bar", "lr", "lr", "lr", "la"],
            ),
            ("kanrtlti", "Fuhivla", "kánrtlti", &["ka", "nr", "tl", "ti"]),
            (
                "kanrtltana",
                "Fuhivla",
                "kanrtltána",
                &["ka", "nr", "tl", "ta", "na"],
            ),
            ("kartlti", "Fuhivla", "kártlti", &["kar", "tl", "ti"]),
            ("cmartlti", "Fuhivla", "cmártlti", &["cmar", "tl", "ti"]),
            (
                "tarmrtlti",
                "Fuhivla",
                "tármrtlti",
                &["tar", "mr", "tl", "ti"],
            ),
            ("kandlti", "Fuhivla", "kándlti", &["kan", "dl", "ti"]),
            (
                "kanbrtlti",
                "Fuhivla",
                "kánbrtlti",
                &["kan", "br", "tl", "ti"],
            ),
            ("kanmlti", "Fuhivla", "kánmlti", &["kan", "ml", "ti"]),
            ("kanrdlti", "Fuhivla", "kánrdlti", &["ka", "nr", "dl", "ti"]),
            ("kadbmti", "Fuhivla", "kádbmti", &["kad", "bm", "ti"]),
            (
                "kadbmtana",
                "Fuhivla",
                "kadbmtána",
                &["kad", "bm", "ta", "na"],
            ),
            ("kadbnti", "Fuhivla", "kádbnti", &["kad", "bn", "ti"]),
            (
                "kadbntana",
                "Fuhivla",
                "kadbntána",
                &["kad", "bn", "ta", "na"],
            ),
            ("kabdlti", "Fuhivla", "kábdlti", &["kab", "dl", "ti"]),
            (
                "kabdltana",
                "Fuhivla",
                "kabdltána",
                &["kab", "dl", "ta", "na"],
            ),
            ("kabdmti", "Fuhivla", "kábdmti", &["kab", "dm", "ti"]),
            (
                "kabdmtana",
                "Fuhivla",
                "kabdmtána",
                &["kab", "dm", "ta", "na"],
            ),
            ("kabdnti", "Fuhivla", "kábdnti", &["kab", "dn", "ti"]),
            (
                "kabdntana",
                "Fuhivla",
                "kabdntána",
                &["kab", "dn", "ta", "na"],
            ),
            ("kacfmti", "Fuhivla", "kácfmti", &["kac", "fm", "ti"]),
            (
                "kacfmtana",
                "Fuhivla",
                "kacfmtána",
                &["kac", "fm", "ta", "na"],
            ),
            ("kacfnti", "Fuhivla", "kácfnti", &["kac", "fn", "ti"]),
            (
                "kacfntana",
                "Fuhivla",
                "kacfntána",
                &["kac", "fn", "ta", "na"],
            ),
            ("kabgmti", "Fuhivla", "kábgmti", &["kab", "gm", "ti"]),
            (
                "kabgmtana",
                "Fuhivla",
                "kabgmtána",
                &["kab", "gm", "ta", "na"],
            ),
            ("kabgnti", "Fuhivla", "kábgnti", &["kab", "gn", "ti"]),
            (
                "kabgntana",
                "Fuhivla",
                "kabgntána",
                &["kab", "gn", "ta", "na"],
            ),
            ("kabjlti", "Fuhivla", "kábjlti", &["kab", "jl", "ti"]),
            (
                "kabjltana",
                "Fuhivla",
                "kabjltána",
                &["kab", "jl", "ta", "na"],
            ),
            ("kabjnti", "Fuhivla", "kábjnti", &["kab", "jn", "ti"]),
            (
                "kabjntana",
                "Fuhivla",
                "kabjntána",
                &["kab", "jn", "ta", "na"],
            ),
            ("kabjrti", "Fuhivla", "kábjrti", &["kab", "jr", "ti"]),
            (
                "kabjrtana",
                "Fuhivla",
                "kabjrtána",
                &["kab", "jr", "ta", "na"],
            ),
            ("kackmti", "Fuhivla", "káckmti", &["kac", "km", "ti"]),
            (
                "kackmtana",
                "Fuhivla",
                "kackmtána",
                &["kac", "km", "ta", "na"],
            ),
            ("kacknti", "Fuhivla", "kácknti", &["kac", "kn", "ti"]),
            (
                "kackntana",
                "Fuhivla",
                "kackntána",
                &["kac", "kn", "ta", "na"],
            ),
            ("kablmti", "Fuhivla", "káblmti", &["kab", "lm", "ti"]),
            (
                "kablmtana",
                "Fuhivla",
                "kablmtána",
                &["kab", "lm", "ta", "na"],
            ),
            ("kablnti", "Fuhivla", "káblnti", &["kab", "ln", "ti"]),
            (
                "kablntana",
                "Fuhivla",
                "kablntána",
                &["kab", "ln", "ta", "na"],
            ),
            ("kablrti", "Fuhivla", "káblrti", &["kab", "lr", "ti"]),
            (
                "kablrtana",
                "Fuhivla",
                "kablrtána",
                &["kab", "lr", "ta", "na"],
            ),
            ("kabmnti", "Fuhivla", "kábmnti", &["kab", "mn", "ti"]),
            (
                "kabmntana",
                "Fuhivla",
                "kabmntána",
                &["kab", "mn", "ta", "na"],
            ),
            ("kabnlti", "Fuhivla", "kábnlti", &["kab", "nl", "ti"]),
            (
                "kabnltana",
                "Fuhivla",
                "kabnltána",
                &["kab", "nl", "ta", "na"],
            ),
            ("kabnmti", "Fuhivla", "kábnmti", &["kab", "nm", "ti"]),
            (
                "kabnmtana",
                "Fuhivla",
                "kabnmtána",
                &["kab", "nm", "ta", "na"],
            ),
            ("kabnrti", "Fuhivla", "kábnrti", &["kab", "nr", "ti"]),
            (
                "kabnrtana",
                "Fuhivla",
                "kabnrtána",
                &["kab", "nr", "ta", "na"],
            ),
            ("kacpmti", "Fuhivla", "kácpmti", &["kac", "pm", "ti"]),
            (
                "kacpmtana",
                "Fuhivla",
                "kacpmtána",
                &["kac", "pm", "ta", "na"],
            ),
            ("kacpnti", "Fuhivla", "kácpnti", &["kac", "pn", "ti"]),
            (
                "kacpntana",
                "Fuhivla",
                "kacpntána",
                &["kac", "pn", "ta", "na"],
            ),
            ("kabrlti", "Fuhivla", "kábrlti", &["kab", "rl", "ti"]),
            (
                "kabrltana",
                "Fuhivla",
                "kabrltána",
                &["kab", "rl", "ta", "na"],
            ),
            ("kabrmti", "Fuhivla", "kábrmti", &["kab", "rm", "ti"]),
            (
                "kabrmtana",
                "Fuhivla",
                "kabrmtána",
                &["kab", "rm", "ta", "na"],
            ),
            ("kabrnti", "Fuhivla", "kábrnti", &["kab", "rn", "ti"]),
            (
                "kabrntana",
                "Fuhivla",
                "kabrntána",
                &["kab", "rn", "ta", "na"],
            ),
            ("kactlti", "Fuhivla", "káctlti", &["kac", "tl", "ti"]),
            (
                "kactltana",
                "Fuhivla",
                "kactltána",
                &["kac", "tl", "ta", "na"],
            ),
            ("kactmti", "Fuhivla", "káctmti", &["kac", "tm", "ti"]),
            (
                "kactmtana",
                "Fuhivla",
                "kactmtána",
                &["kac", "tm", "ta", "na"],
            ),
            ("kactnti", "Fuhivla", "káctnti", &["kac", "tn", "ti"]),
            (
                "kactntana",
                "Fuhivla",
                "kactntána",
                &["kac", "tn", "ta", "na"],
            ),
            ("kabvmti", "Fuhivla", "kábvmti", &["kab", "vm", "ti"]),
            (
                "kabvmtana",
                "Fuhivla",
                "kabvmtána",
                &["kab", "vm", "ta", "na"],
            ),
            ("kabvnti", "Fuhivla", "kábvnti", &["kab", "vn", "ti"]),
            (
                "kabvntana",
                "Fuhivla",
                "kabvntána",
                &["kab", "vn", "ta", "na"],
            ),
            ("kafxmti", "Fuhivla", "káfxmti", &["kaf", "xm", "ti"]),
            (
                "kafxmtana",
                "Fuhivla",
                "kafxmtána",
                &["kaf", "xm", "ta", "na"],
            ),
            ("kafxnti", "Fuhivla", "káfxnti", &["kaf", "xn", "ti"]),
            (
                "kafxntana",
                "Fuhivla",
                "kafxntána",
                &["kaf", "xn", "ta", "na"],
            ),
            ("kabzlti", "Fuhivla", "kábzlti", &["kab", "zl", "ti"]),
            (
                "kabzltana",
                "Fuhivla",
                "kabzltána",
                &["kab", "zl", "ta", "na"],
            ),
            ("kabznti", "Fuhivla", "kábznti", &["kab", "zn", "ti"]),
            (
                "kabzntana",
                "Fuhivla",
                "kabzntána",
                &["kab", "zn", "ta", "na"],
            ),
            ("kabzrti", "Fuhivla", "kábzrti", &["kab", "zr", "ti"]),
            (
                "kabzrtana",
                "Fuhivla",
                "kabzrtána",
                &["kab", "zr", "ta", "na"],
            ),
        ];
        for &(word, kind, phonemes, syllables) in accepted {
            let (got_kind, got_phonemes) = classify_word(word).unwrap_or_else(|| panic!("{word}"));
            assert_eq!(format!("{got_kind:?}"), kind, "{word}");
            assert_eq!(got_phonemes, phonemes, "{word}");
            let got_syllables =
                pronunciation_syllable_texts(word).unwrap_or_else(|| panic!("{word} syllables"));
            assert_eq!(
                got_syllables.iter().map(String::as_str).collect::<Vec<_>>(),
                syllables,
                "{word}"
            );
            let (again_kind, again_phonemes) = classify_word(&got_phonemes)
                .unwrap_or_else(|| panic!("{word} stress mark {got_phonemes}"));
            assert_eq!(format!("{again_kind:?}"), kind, "{word} stress mark");
            assert_eq!(again_phonemes, got_phonemes, "{word} stress mark");
            if kind == "Lujvo" {
                assert_eq!(
                    morphology_classes(word),
                    morphology_classes(&got_phonemes),
                    "{word} stress mark split"
                );
            }
        }
        // Camxes rejects these two. jbotci accepts them with the experimental
        // consonant-glide warning. See `fuhivla_rafsi_lookahead_matches_camxes`.
        for word in ["cmajria", "cmagnia"] {
            let (got_kind, _) = classify_word(word).unwrap_or_else(|| panic!("{word}"));
            assert_eq!(got_kind, WordKind::Fuhivla, "{word}");
        }
        for word in [
            "kanbrtí",
            "cmácrntegrale",
            "brlnti",
            "kanbxti",
            "banrtlinganu",
            "bangrtlingana",
            "kartlati",
            "kannrti",
        ] {
            assert!(classify_word(word).is_none(), "{word}");
        }
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn lookup_transcription_stops_before_scanning_an_ignored_suffix() {
        let input = format!("a{}", "\u{ed8c}".repeat(1024));
        let _ = super::take_lookup_converter_units_consumed();

        let mut clear_steps = Vec::new();
        super::transcribe_lookup_run_cancellable(
            &input,
            &jbotci_interrupt::CancellationToken::never(),
            |step| clear_steps.push(step),
        )
        .expect("clear token finishes ignored-suffix transcription");
        assert_eq!(clear_steps, vec![new!(LookupStep::Letter('a'))]);
        assert_eq!(super::take_lookup_converter_units_consumed(), 1025);

        let source = jbotci_interrupt::CancellationSource::new();
        let token = source.token();
        let mut tripped_steps = Vec::new();
        let result = super::transcribe_lookup_run_cancellable(&input, &token, |step| {
            tripped_steps.push(step);
            // Cancel inside the first emitted callback (`a`), after all three
            // canonicalization passes have completed and right before the
            // 1,024-unit U+ED8C ignored suffix is walked.
            source.cancel();
        });
        let consumed = super::take_lookup_converter_units_consumed();
        assert_eq!(tripped_steps, vec![new!(LookupStep::Letter('a'))]);
        assert!(
            matches!(result, Err(jbotci_interrupt::Interrupted)),
            "expected Err(Interrupted) across ignored suffix, got {result:?}"
        );
        assert!(
            (1..=jbotci_interrupt::WorkCounter::CHUNK + 1).contains(&consumed),
            "expected <= {} consumed converter units after tripping on `a`, got {consumed}",
            jbotci_interrupt::WorkCounter::CHUNK + 1
        );
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn combining_mark_counting_sort_preserves_stable_canonical_order_and_stops_when_cancelled() {
        // Alternate marks with ccc 232 (U+0315), ccc 230 (U+0301 and U+0306,
        // testing relative stability within equal combining classes), and
        // ccc 220 (U+0323).
        let marks = ['\u{0315}', '\u{0306}', '\u{0323}', '\u{0301}'];
        let mut input = String::from("a");
        for idx in 0..700 {
            input.push(marks[idx % marks.len()]);
        }

        let options = MorphologyOptions::default();
        let mut expected = input
            .chars()
            .enumerate()
            .map(|(idx, ch)| {
                new!(super::ConverterUnit {
                    start: idx,
                    end: idx + 1,
                    value: ch,
                    source_value: ch,
                })
            })
            .collect::<Vec<_>>();
        expected[1..].sort_by_key(|piece| {
            unicode_normalization::char::canonical_combining_class(piece.value)
        });

        let mut actual = input
            .chars()
            .enumerate()
            .map(|(idx, ch)| {
                new!(super::ConverterUnit {
                    start: idx,
                    end: idx + 1,
                    value: ch,
                    source_value: ch,
                })
            })
            .collect::<Vec<_>>();
        let mut work = jbotci_interrupt::WorkCounter::new();
        super::sort_combining_mark_run_cancellable(
            &mut actual[1..],
            &mut work,
            &jbotci_interrupt::CancellationToken::never(),
        )
        .expect("clear token sorts combining marks");
        assert_eq!(actual, expected);

        let actual_units = super::canonical_converter_units(input.chars().enumerate(), &options);
        assert_eq!(actual_units.len(), input.chars().count());

        // Arm cancellation strictly inside `morphology.lookup-mark-sort` so
        // canonical decomposition and run discovery finish with a clear token,
        // and require interruption inside `sort_combining_mark_run_cancellable`
        // before sorting finishes.
        let stage = jbotci_interrupt::CancellationStage::new("morphology.lookup-mark-sort");
        for after_first_clear in [false, true] {
            let _ = super::take_lookup_mark_sorts_started();
            let _ = super::take_lookup_mark_sort_chunks();
            let _ = super::take_lookup_mark_sorts_finished();
            let _ = super::take_lookup_converter_units_consumed();

            let source = jbotci_interrupt::CancellationSource::new();
            let token = source.token();
            let observer = jbotci_interrupt::StageObserver::begin();
            if after_first_clear {
                observer.arm_after_first_clear(&source, stage);
            } else {
                observer.arm_at_first_work(&source, stage);
            }
            let mut emitted_steps = Vec::new();
            let cancelled = super::transcribe_lookup_run_cancellable(&input, &token, |step| {
                emitted_steps.push(step);
            });
            let started = super::take_lookup_mark_sorts_started();
            let chunks = super::take_lookup_mark_sort_chunks();
            let finished = super::take_lookup_mark_sorts_finished();
            let consumed = super::take_lookup_converter_units_consumed();

            assert!(
                matches!(cancelled, Err(jbotci_interrupt::Interrupted)),
                "combining-mark sort must stop when cancelled inside morphology.lookup-mark-sort"
            );
            assert!(
                observer.trigger_fired(),
                "mark-sort stage trigger must fire"
            );
            assert!(
                observer.work_saw(stage, &token),
                "mark-sort work poll must observe the cancelled token"
            );
            assert_eq!(started, 1, "must enter sort_combining_mark_run_cancellable");
            assert_eq!(
                finished, 0,
                "must interrupt inside sort_combining_mark_run_cancellable before sorting finishes"
            );
            assert_eq!(
                consumed, 0,
                "must stop before composition and converter walking begin"
            );
            assert!(emitted_steps.is_empty());
            if after_first_clear {
                assert_eq!(
                    chunks, 1,
                    "after-first-clear completes one sort chunk and stops before sort finishes"
                );
            } else {
                assert_eq!(
                    chunks, 0,
                    "at-first-work stops at the first sort poll before completing a chunk"
                );
            }
        }
    }
}
