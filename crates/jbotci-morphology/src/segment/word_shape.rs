use std::ops::Range;

use bityzba::{invariant, requires};

use super::recognition_cache::{RecognitionPos, RecognitionSpan};
use super::recognition_eval::{ForwardMemo, Step};
use super::{
    MorphologyRecognitionCache, NucleusLookahead, can_precede_apostrophe, count_recognition_work,
    glide_end_for_span, is_consonant, is_vowel, is_y, mz_pair, nucleus_end_for_span,
    obstruent_voicing, permissible_consonant_pair, starts_repeated_glide_diphthong_sequence,
};

#[invariant(true)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(super) enum ShapeEventKind {
    Apostrophe,
    DigitNucleus,
    GeminatedConsonant,
    YHiatus,
    VowelHiatus,
    VoicingMismatch,
    ForbiddenTriple,
    ForbiddenPair,
    /// A consonant before a glide. The event starts at the consonant, so it
    /// does not depend on the letters before it.
    Cgv,
}

#[invariant(at <= view_end)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct ShapeScanQuery {
    at: RecognitionPos,
    view_end: RecognitionPos,
    kind: ShapeEventKind,
}

#[invariant(true)]
#[derive(Debug)]
pub(super) struct ShapeIndex {
    checked_first: super::reference_checks::Checked<ShapeScanQuery>,
    checked_blocks: super::reference_checks::Checked<RecognitionSpan>,
    first: ForwardMemo<ShapeScanQuery, Option<RecognitionSpan>>,
}

impl ShapeIndex {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn new() -> Self {
        Self {
            checked_first: Default::default(),
            checked_blocks: Default::default(),
            first: ForwardMemo::new(),
        }
    }

    #[requires(true)]
    #[ensures(true)]
    pub(super) fn capacity(&self) -> usize {
        self.first.capacity()
    }

    /// The number of stored entries, for the table size checks of the tests.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret <= self.capacity())]
    pub(super) fn entries(&self) -> usize {
        self.first.entries()
    }

    #[requires(start <= end && end <= cache.char_count())]
    #[ensures(ret.as_ref().is_none_or(|range| start <= range.start && range.start < range.end && range.end <= end))]
    #[bityzba::expensive_ensures(super::reference_checks::once(cache, &cache.storage().shape_index.checked_first, bityzba::new!(ShapeScanQuery {
        at: RecognitionPos(start), view_end: RecognitionPos(end), kind,
    }), || {
        let nuclei = cache.nuclei().slice(start, end);
        let chars = nuclei.chars;
        let reference = match kind {
            ShapeEventKind::Apostrophe => super::invalid_apostrophe_range(nuclei),
            ShapeEventKind::DigitNucleus => super::digit_followed_by_nucleus_range(nuclei),
            ShapeEventKind::YHiatus => super::y_hiatus_range(nuclei),
            ShapeEventKind::VowelHiatus => super::vowel_hiatus_range(nuclei),
            ShapeEventKind::GeminatedConsonant => super::geminated_consonant_range(chars),
            ShapeEventKind::VoicingMismatch => super::voicing_mismatch_range(chars),
            ShapeEventKind::ForbiddenTriple => super::forbidden_consonant_triple_range(chars),
            ShapeEventKind::ForbiddenPair => super::forbidden_consonant_pair_range(chars),
            ShapeEventKind::Cgv => super::cgv_range(nuclei),
        };
        ret == reference.map(|range| start + range.start..start + range.end)
    }))]
    pub(super) fn first(
        cache: &MorphologyRecognitionCache,
        start: usize,
        end: usize,
        kind: ShapeEventKind,
    ) -> Option<Range<usize>> {
        // Only the first non-comma letter can lose a preceding letter when
        // the left boundary moves. The shared scan keeps all later letters.
        let whole = cache.nuclei().slice(0, end);
        let first = whole.next(start)?;
        let left_sensitive = matches!(kind, ShapeEventKind::Apostrophe);
        let first = if left_sensitive {
            let left = whole.slice(start, end);
            if let Some(event) = event_at(left, first - start, kind) {
                return Some(event.start + start..event.end + start);
            }
            whole.next(first + 1)?
        } else {
            first
        };
        let key = bityzba::new!(ShapeScanQuery {
            at: RecognitionPos(first),
            view_end: RecognitionPos(end),
            kind: kind,
        });
        let result = cache
            .storage()
            .shape_index
            .first
            .evaluate(
                key,
                || cache.is_cancelled(),
                |key| {
                    count_recognition_work!(WordShape, Evaluate);
                    cache.note_context(key.at.0, key.view_end.0, cache.char_count());
                },
                |key| {
                    if let Some(event) = event_at(whole, key.at.0, key.kind) {
                        Step::Complete(Some(RecognitionSpan::new(event.start, event.end)))
                    } else if let Some(next) = whole.next(key.at.0 + 1) {
                        count_recognition_work!(WordShape, Follow);
                        Step::Read {
                            child: key.with_data(bityzba::data! { at: RecognitionPos(next) }),
                            continuation: (),
                        }
                    } else {
                        Step::Complete(None)
                    }
                },
                |_, (), result| Step::Complete(result),
            )
            .flatten()
            .map(|span| span.start.0..span.end.0);
        cache.sync_accounted();
        result
    }
}

#[requires(at < nuclei.chars.len() && nuclei.chars[at] != ',')]
#[ensures(ret.as_ref().is_none_or(|range| range.start == at && range.start < range.end && range.end <= nuclei.chars.len()))]
fn event_at(nuclei: NucleusLookahead<'_>, at: usize, kind: ShapeEventKind) -> Option<Range<usize>> {
    count_recognition_work!(WordShape, Read);
    let chars = nuclei.chars;
    let first = chars[at];
    match kind {
        ShapeEventKind::Apostrophe => (first == '\''
            && (!nuclei.starts(at + 1)
                || !nuclei
                    .previous(at)
                    .is_some_and(|previous| can_precede_apostrophe(chars[previous]))))
        .then_some(at..at + 1),

        ShapeEventKind::DigitNucleus | ShapeEventKind::YHiatus => {
            let next = nuclei.next(at + 1)?;
            let prefix = if kind == ShapeEventKind::DigitNucleus {
                first.is_ascii_digit()
            } else {
                is_y(first) && !is_y(chars[next])
            };
            (prefix && nuclei.starts(next)).then(|| at..nucleus_end_for_span(nuclei, next))
        }
        ShapeEventKind::VowelHiatus => {
            if !is_vowel(first) && !matches!(first, 'ĭ' | 'ŭ') {
                return None;
            }
            let next = nuclei.next(at + 1)?;
            let repeated = starts_repeated_glide_diphthong_sequence(nuclei, at);
            let hiatus = || {
                !nuclei.glide(at)
                    && nuclei.diphthong_end(at, chars.len()).is_none()
                    && !nuclei.glide(next)
                    && nuclei.starts(next)
            };
            (repeated || hiatus()).then(|| at..nucleus_end_for_span(nuclei, next))
        }
        ShapeEventKind::GeminatedConsonant => {
            let next = nuclei.next(at + 1)?;
            (is_consonant(first) && first == chars[next]).then_some(at..next + 1)
        }
        ShapeEventKind::VoicingMismatch => {
            let voice = obstruent_voicing(first)?;
            let next = nuclei.next(at + 1)?;
            let voice_after = obstruent_voicing(chars[next])?;
            (voice != voice_after).then_some(at..next + 1)
        }
        ShapeEventKind::ForbiddenTriple => {
            let middle = nuclei.next(at + 1)?;
            let last = nuclei.next(middle + 1)?;
            matches!(
                (first, chars[middle], chars[last]),
                ('n', 'd', 'j' | 'z') | ('n', 't', 'c' | 's')
            )
            .then_some(at..last + 1)
        }
        ShapeEventKind::Cgv => {
            // `cgv_range` reads each glide and the letter before it. The
            // first glide after a consonant is the glide after the first
            // consonant before a glide, so the scan by consonant finds the
            // same event first.
            let next = nuclei.next(at + 1)?;
            (is_consonant(first) && nuclei.glide(next))
                .then(|| at..glide_end_for_span(nuclei, next))
        }
        ShapeEventKind::ForbiddenPair => {
            let next = nuclei.next(at + 1)?;
            let second = chars[next];
            (is_consonant(first)
                && is_consonant(second)
                && !mz_pair(first, second)
                && !permissible_consonant_pair(first, second))
            .then_some(at..next + 1)
        }
    }
}

#[requires(start <= end && end <= cache.char_count())]
#[ensures(true)]
#[bityzba::expensive_ensures(super::reference_checks::once(cache, &cache.storage().shape_index.checked_blocks, RecognitionSpan::new(start, end), ||
    ret == super::blocks_word_shape(cache.nuclei().slice(start, end))
))]
pub(super) fn blocks(cache: &MorphologyRecognitionCache, start: usize, end: usize) -> bool {
    [
        ShapeEventKind::Apostrophe,
        ShapeEventKind::DigitNucleus,
        ShapeEventKind::GeminatedConsonant,
        ShapeEventKind::YHiatus,
        ShapeEventKind::VowelHiatus,
        ShapeEventKind::VoicingMismatch,
        ShapeEventKind::ForbiddenTriple,
        ShapeEventKind::ForbiddenPair,
    ]
    .into_iter()
    .any(|kind| ShapeIndex::first(cache, start, end, kind).is_some())
}
