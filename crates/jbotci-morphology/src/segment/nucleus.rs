use bityzba::{invariant, new, requires};
use std::cell::OnceCell;

use super::{accepted_diphthong_pair, is_y, single_vowel};

#[cfg(all(test, feature = "morphology_work_test_hook"))]
thread_local! {
    pub(super) static FORWARD_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    pub(super) static NUCLEUS_WORK: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
}

macro_rules! count_work {
    () => {
        $crate::segment::count_recognition_work!(Nucleus, Evaluate);
        #[cfg(all(test, feature = "morphology_work_test_hook"))]
        {
            #[cfg(feature = "expensive_contracts")]
            let checking = $crate::segment::reference_checks::checking();
            #[cfg(not(feature = "expensive_contracts"))]
            let checking = false;
            if !checking {
                $crate::segment::nucleus::NUCLEUS_WORK.with(|work| work.set(work.get() + 1));
            }
        }
    };
}

macro_rules! count_forward_work {
    () => {
        $crate::segment::nucleus::count_work!();
        #[cfg(all(test, feature = "morphology_work_test_hook"))]
        {
            #[cfg(feature = "expensive_contracts")]
            let checking = $crate::segment::reference_checks::checking();
            #[cfg(not(feature = "expensive_contracts"))]
            let checking = false;
            if !checking {
                $crate::segment::nucleus::FORWARD_WORK.with(|work| work.set(work.get() + 1));
            }
        }
    };
}

pub(super) use {count_forward_work, count_work};

/// The nucleus chosen at a non-comma letter, with diphthongs tried first.
#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) enum Nucleus {
    None,
    Single,
    Diphthong,
}

impl Nucleus {
    #[requires(true)]
    #[ensures(true)]
    fn at(
        first: char,
        second: Option<char>,
        third: Option<char>,
        next_is_nucleus: bool,
        after_next_is_nucleus: bool,
    ) -> Self {
        if !after_next_is_nucleus && accepted_diphthong_pair(first, second, third) {
            Self::Diphthong
        } else if !next_is_nucleus && single_vowel(first) {
            Self::Single
        } else {
            Self::None
        }
    }

    #[requires(true)]
    #[ensures(true)]
    fn exists(self) -> bool {
        !matches!(self, Self::None)
    }
}

/// Index of the letters and the first decisive nucleus answer at each letter.
///
/// Between decisive answers, each vowel negates the answer at the next
/// letter. A nonvowel answers false. A permitted diphthong pair answers true
/// because either the pair or its first vowel succeeds.
#[invariant(if ranks.is_empty() {
    letters.is_empty()
} else {
    ranks.len() > letters.len() && ranks.last() == Some(&anchors.len()) && letters.len() == anchors.len()
})]
#[derive(Debug)]
struct NucleusTable {
    // Empty for a comma-free slice. In that case a letter rank is its index.
    ranks: smallvec::SmallVec<[usize; 8]>,
    letters: smallvec::SmallVec<[usize; 8]>,
    anchors: smallvec::SmallVec<[usize; 16]>,
}

impl NucleusTable {
    #[requires(true)]
    #[ensures(ret.len() == chars.len())]
    #[bityzba::expensive_ensures(super::reference_checks::compare(|| ret.matches_reference(chars)))]
    fn new(chars: &[char]) -> Self {
        let mut ranks = smallvec::SmallVec::new();
        let mut letters = smallvec::SmallVec::new();
        if chars.iter().any(|&value| {
            super::count_recognition_work!(Nucleus, Read);
            value == ','
        }) {
            ranks.reserve(chars.len() + 1);
            for (index, &value) in chars.iter().enumerate() {
                count_work!();
                ranks.push(letters.len());
                if value != ',' {
                    letters.push(index);
                }
            }
            ranks.push(letters.len());
        }
        let len = ranks.last().copied().unwrap_or(chars.len());
        let letter = |rank| {
            chars[if ranks.is_empty() {
                rank
            } else {
                letters[rank]
            }]
        };
        let mut anchors = smallvec::smallvec![len; len];
        let mut anchor = len;
        for rank in (0..len).rev() {
            count_work!();
            let first = letter(rank);
            let second = (rank + 1 < len).then(|| letter(rank + 1));
            let third = (rank + 2 < len).then(|| letter(rank + 2));
            if !single_vowel(first) || accepted_diphthong_pair(first, second, third) {
                anchor = rank;
            }
            anchors[rank] = anchor;
        }
        new!(NucleusTable {
            ranks,
            letters,
            anchors
        })
    }

    #[requires(chars.len() == self.len())]
    #[ensures(true)]
    fn matches_reference(&self, chars: &[char]) -> bool {
        let view = new!(NucleusLookahead {
            chars,
            index: self,
            offset: 0
        });
        let end = chars.len();
        let mut previous = None;
        for at in 0..=end {
            if view.previous(at) != previous {
                return false;
            }
            if chars.get(at).is_some_and(|&value| value != ',') {
                previous = Some(at);
            }
        }
        if view.next(end).is_some() || view.starts(end) {
            return false;
        }
        // The direct recurrence needs only the next two letter positions and
        // their answers. It reads neither ranks nor anchors.
        let mut next: Option<usize> = None;
        let mut after_next: Option<usize> = None;
        let mut next_starts = false;
        let mut after_next_starts = false;
        for (at, &value) in chars.iter().enumerate().rev() {
            if value == ',' {
                if view.next(at) != next || view.starts(at) != next_starts {
                    return false;
                }
                continue;
            }
            let second = next.map(|next| chars[next]);
            let third = after_next.map(|next| chars[next]);
            let single = single_vowel(value) && !next_starts;
            let pair = !after_next_starts && accepted_diphthong_pair(value, second, third);
            let diphthong = if pair {
                next.and_then(|index| {
                    super::diphthong_semivowel(value, chars[index]).map(|glide| (glide, index + 1))
                })
            } else {
                None
            };
            if view.next(at) != Some(at)
                || view.starts(at) != (single || pair)
                || view.single_end(at, end) != single.then_some(at + 1)
                || view.diphthong_end(at, end) != diphthong
            {
                return false;
            }
            // Closing a view can change which diphthong fits at its edge.
            // These checks span at most three letters, so each comma run is
            // read only a constant number of times in the constructor.
            for cap in [
                Some(at + 1),
                next.map(|index| index + 1),
                after_next.map(|index| index + 1),
            ]
            .into_iter()
            .flatten()
            {
                if view.starts_within(at, cap) != reference_starts(&chars[..cap], at)
                    || view.single_end(at, cap) != super::parse_single_vowel_end(&chars[..cap], at)
                    || view.diphthong_end(at, cap) != super::parse_diphthong_end(&chars[..cap], at)
                {
                    return false;
                }
            }
            after_next = next;
            next = Some(at);
            after_next_starts = next_starts;
            next_starts = single || pair;
        }
        true
    }

    #[requires(true)]
    #[ensures(true)]
    fn len(&self) -> usize {
        if self.ranks.is_empty() {
            self.anchors.len()
        } else {
            self.ranks.len() - 1
        }
    }

    #[requires(index <= self.len())]
    #[ensures(ret <= self.anchors.len())]
    fn rank(&self, index: usize) -> usize {
        self.ranks.get(index).copied().unwrap_or(index)
    }

    #[requires(rank < self.anchors.len())]
    #[ensures(ret < self.len())]
    fn index(&self, rank: usize) -> usize {
        self.letters.get(rank).copied().unwrap_or(rank)
    }
}

/// The only two constructors bind this lazy table to a borrowed or owned spelling.
#[invariant(true)]
#[derive(Debug)]
pub(crate) struct IndexedNuclei<Text> {
    text: Text,
    table: OnceCell<NucleusTable>,
}

pub(crate) type NucleusIndex<'text> = IndexedNuclei<&'text [char]>;

#[cfg(test)]
impl<Text> IndexedNuclei<Text> {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn capacity(&self) -> usize {
        self.table.get().map_or(0, |table| {
            table.ranks.capacity() + table.letters.capacity() + table.anchors.capacity()
        })
    }
}

impl<'text> NucleusIndex<'text> {
    #[requires(true)]
    #[ensures(std::ptr::eq(ret.chars(), chars))]
    pub(crate) fn new(chars: &'text [char]) -> Self {
        Self {
            text: chars,
            table: OnceCell::new(),
        }
    }
}

impl IndexedNuclei<Box<[char]>> {
    #[requires(true)]
    #[ensures(ret.chars().len() == chars.len())]
    #[bityzba::expensive_ensures(ret.chars() == chars)]
    pub(super) fn owned(chars: &[char]) -> Self {
        Self {
            text: Box::from(chars),
            table: OnceCell::new(),
        }
    }
}

impl<Text: AsRef<[char]>> IndexedNuclei<Text> {
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn chars(&self) -> &[char] {
        self.text.as_ref()
    }

    #[requires(true)]
    #[ensures(std::ptr::eq(ret.chars, self.chars()))]
    pub(crate) fn read(&self) -> NucleusLookahead<'_> {
        let chars = self.chars();
        new!(NucleusLookahead {
            chars,
            index: self.table.get_or_init(|| NucleusTable::new(chars)),
            offset: 0
        })
    }
}

#[invariant(*offset <= index.len() && chars.len() <= index.len() - *offset)]
#[derive(Clone, Copy)]
pub(crate) struct NucleusLookahead<'a> {
    pub(super) chars: &'a [char],
    index: &'a NucleusTable,
    offset: usize,
}

#[invariant(start < end)]
#[derive(Debug, Clone, Copy)]
struct SelectedNucleus {
    start: usize,
    end: usize,
    single: bool,
    stressable: bool,
}

/// Successors for the diphthong-first scan in the complete nucleus view.
#[invariant(!first.is_empty() && first.last().unwrap().is_none())]
#[derive(Debug)]
pub(super) struct SelectedNuclei {
    first: Box<[Option<SelectedNucleus>]>,
}

impl SelectedNuclei {
    #[requires(true)]
    #[ensures(ret.first.len() == nuclei.chars.len() + 1)]
    pub(super) fn new(nuclei: NucleusLookahead<'_>) -> Self {
        let end = nuclei.chars.len();
        let mut first = vec![None; end + 1];
        for at in (0..end).rev() {
            super::count_recognition_work!(Nucleus, Read);
            let single = nuclei.single_end(at, end);
            first[at] = match nuclei.diphthong_end(at, end) {
                Some((_, next)) => Some(new!(SelectedNucleus {
                    start: at,
                    end: next,
                    single: single.is_some(),
                    stressable: true,
                })),
                None if single.is_some() => Some(new!(SelectedNucleus {
                    start: at,
                    end: at + 1,
                    single: true,
                    stressable: !is_y(nuclei.chars[at]),
                })),
                None => first[at + 1],
            };
        }
        new!(SelectedNuclei {
            first: first.into_boxed_slice(),
        })
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn capacity(&self) -> usize {
        self.first.len()
    }

    #[requires(start <= end && end < self.first.len())]
    #[ensures(true)]
    pub(super) fn has_two(&self, start: usize, end: usize) -> bool {
        // If the first diphthong crosses the end, no second letter follows
        // its first vowel inside the span. For a second diphthong that crosses
        // the end, the original single-vowel alternative can still count.
        super::count_recognition_work!(Nucleus, Evaluate);
        self.first[start]
            .filter(|first| first.end < end)
            .and_then(|first| self.first[first.end])
            .is_some_and(|second| second.end <= end || (second.start < end && second.single))
    }

    #[requires(start <= end && end < self.first.len())]
    #[ensures(true)]
    pub(super) fn stressable_ends(
        &self,
        start: usize,
        end: usize,
    ) -> impl Iterator<Item = usize> + '_ {
        std::iter::successors(self.first[start], |nucleus| self.first[nucleus.end])
            .take_while(move |nucleus| nucleus.end < end)
            .inspect(|_| {
                super::count_recognition_work!(CvcyCore, VisitCandidate);
            })
            .filter_map(|nucleus| nucleus.stressable.then_some(nucleus.end))
    }
}

// Apply the original two lookahead predicates at each letter from right to
// left. This reference does not use ranks, anchors, or the index parity rule.
#[requires(start <= chars.len())]
#[ensures(true)]
pub(super) fn reference_starts(chars: &[char], start: usize) -> bool {
    let mut next = None;
    let mut after_next = None;
    let mut next_starts = false;
    let mut after_next_starts = false;
    for value in chars[start..]
        .iter()
        .copied()
        .rev()
        .filter(|&value| value != ',')
    {
        let starts = (!after_next_starts && accepted_diphthong_pair(value, next, after_next))
            || (!next_starts && single_vowel(value));
        after_next = next;
        next = Some(value);
        after_next_starts = next_starts;
        next_starts = starts;
    }
    next_starts
}

impl<'a> NucleusLookahead<'a> {
    #[requires(start <= end && end <= self.chars.len())]
    #[ensures(true)]
    pub(super) fn is_comma_free(self, start: usize, end: usize) -> bool {
        self.index.rank(self.offset + end) - self.index.rank(self.offset + start) == end - start
    }

    #[requires(start <= end && end <= self.chars.len())]
    #[ensures(ret.chars.len() == end - start)]
    pub(super) fn slice(self, start: usize, end: usize) -> Self {
        new!(NucleusLookahead {
            chars: &self.chars[start..end],
            index: self.index,
            offset: self.offset + start,
        })
    }

    #[requires(start <= end && end <= self.chars.len())]
    #[ensures(true)]
    pub(super) fn starts_within(self, start: usize, end: usize) -> bool {
        count_work!();
        let start = self.index.rank(self.offset + start);
        let end = self.index.rank(self.offset + end);
        if start == end {
            return false;
        }

        let anchor = self.index.anchors[start];
        let letter = |rank| self.chars[self.index.index(rank) - self.offset];
        // Closing the slice can permit a diphthong at its last two letters
        // when another copy of the semivowel followed those letters.
        let (stop, value) = if anchor + 2 < end || (anchor < end && !single_vowel(letter(anchor))) {
            (anchor, single_vowel(letter(anchor)))
        } else if end - start >= 2
            && super::diphthong_semivowel(letter(end - 2), letter(end - 1)).is_some()
        {
            (end - 2, true)
        } else {
            (end, false)
        };
        value ^ ((stop - start) % 2 != 0)
    }

    #[requires(start <= self.chars.len())]
    #[ensures(ret.is_none_or(|index| index >= start && index < self.chars.len()))]
    pub(super) fn next(self, start: usize) -> Option<usize> {
        let rank = self.index.rank(self.offset + start);
        (rank < self.index.rank(self.offset + self.chars.len()))
            .then(|| self.index.index(rank) - self.offset)
    }

    #[requires(end <= self.chars.len())]
    #[ensures(ret.is_none_or(|index| index < end))]
    pub(super) fn previous(self, end: usize) -> Option<usize> {
        self.index
            .rank(self.offset + end)
            .checked_sub(1)
            .filter(|rank| *rank >= self.index.rank(self.offset))
            .map(|rank| self.index.index(rank) - self.offset)
    }

    #[requires(start <= end && end <= self.chars.len())]
    #[ensures(ret.is_none_or(|(_, after)| after > start && after <= end))]
    pub(super) fn diphthong_pair(self, start: usize, end: usize) -> Option<(char, usize)> {
        let first = *self.chars.get(start).filter(|_| start < end)?;
        let second = self.next(start + 1).filter(|&second| second < end)?;
        let semivowel = super::diphthong_semivowel(first, self.chars[second])?;
        Some((semivowel, second + 1))
    }

    #[requires(start <= end && end <= self.chars.len())]
    #[ensures(ret.is_none_or(|(_, after)| after > start && after <= end))]
    pub(super) fn diphthong_end(self, start: usize, end: usize) -> Option<(char, usize)> {
        let (semivowel, after) = self.diphthong_pair(start, end)?;
        if self
            .next(after)
            .filter(|&third| third < end)
            .is_some_and(|third| super::matches_diphthong_semivowel(self.chars[third], semivowel))
            || self.starts_within(after, end)
        {
            return None;
        }
        Some((semivowel, after))
    }

    #[requires(start <= end && end <= self.chars.len())]
    #[ensures(ret.is_none_or(|after| after == start + 1 && after <= end))]
    pub(super) fn single_end(self, start: usize, end: usize) -> Option<usize> {
        (start < end && single_vowel(self.chars[start]) && !self.starts_within(start + 1, end))
            .then_some(start + 1)
    }

    #[requires(index <= self.chars.len())]
    #[ensures(true)]
    pub(crate) fn starts(self, index: usize) -> bool {
        self.starts_within(index, self.chars.len())
    }

    #[requires(index <= self.chars.len())]
    #[ensures(true)]
    pub(super) fn glide(self, index: usize) -> bool {
        self.chars
            .get(index)
            .copied()
            .is_some_and(super::can_be_glide)
            && self.starts(index + 1)
    }

    #[requires(index < self.chars.len())]
    #[ensures(true)]
    pub(super) fn semivowel(self, index: usize) -> Option<char> {
        let value = self.chars[index];
        if !super::can_be_glide(value) {
            return None;
        }
        let partner = if matches!(value, 'i' | 'í' | 'ĭ') {
            'ĭ'
        } else {
            'ŭ'
        };
        // The spelling check for an offglide in canonical text uses the
        // previous vowel and !nucleus. It admits repeated semivowels.
        (self.starts(index + 1)
            || self.previous(index).is_some_and(|previous| {
                super::diphthong_semivowel(self.chars[previous], value) == Some(partner)
            }))
        .then_some(partner)
    }
}

#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ExplicitStress {
    Unmarked,
    Misplaced,
    Penultimate,
}

/// Stress at every possible prefix end, with lookahead stopped at that end.
#[invariant(statuses.is_empty() || statuses.len() == *len + 1)]
#[invariant(statuses.first().is_none_or(|status| *status == ExplicitStress::Unmarked))]
#[derive(Debug)]
pub(crate) struct ExplicitStressPrefixes {
    len: usize,
    // Empty when the entire slice has no acute marks.
    statuses: Vec<ExplicitStress>,
}

impl ExplicitStressPrefixes {
    #[requires(true)]
    #[ensures(ret.len == chars.len())]
    #[bityzba::expensive_ensures(super::reference_checks::compare(|| ret.matches_reference(chars)))]
    pub(crate) fn new(chars: &[char]) -> Self {
        let Some(first_mark) = chars.iter().position(|&value| {
            count_work!();
            super::count_recognition_work!(ExplicitStress, Read);
            acute_vowel(value)
        }) else {
            return new!(ExplicitStressPrefixes {
                len: chars.len(),
                statuses: Vec::new()
            });
        };
        let mut statuses = Vec::with_capacity(chars.len() + 1);
        statuses.push(ExplicitStress::Unmarked);
        let mut choices = StressPaths::EMPTY;
        let mut older = None;
        let mut last = None;
        for (index, &value) in chars.iter().enumerate() {
            count_work!();
            super::count_recognition_work!(ExplicitStress, Read);
            if value == ',' {
                statuses.push(*statuses.last().expect("the empty prefix has a status"));
                continue;
            }
            if let Some(older) = older {
                choices = choices.advance(older, last, Some(value));
            }
            older = last;
            last = Some(value);
            if index < first_mark {
                statuses.push(ExplicitStress::Unmarked);
                continue;
            }

            // Close just this prefix. Keep the committed choices for use by
            // the next prefix, where the final two letters gain lookahead.
            let mut closed = choices;
            if let Some(older) = older {
                closed = closed.advance(older, last, None);
            }
            closed = closed.advance(value, None, None);
            let preceding = closed.paths[0][0].stress == StressPosition::Penultimate;
            statuses.push(if preceding {
                ExplicitStress::Penultimate
            } else {
                ExplicitStress::Misplaced
            });
        }
        new!(ExplicitStressPrefixes {
            len: chars.len(),
            statuses
        })
    }

    #[requires(true)]
    #[ensures(ret == !self.statuses.is_empty())]
    pub(super) fn has_marks(&self) -> bool {
        !self.statuses.is_empty()
    }

    #[cfg(test)]
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn capacity(&self) -> usize {
        self.statuses.capacity()
    }

    #[requires(end <= self.len)]
    #[ensures(true)]
    pub(crate) fn at(&self, end: usize) -> ExplicitStress {
        count_work!();
        self.status(end)
    }

    #[requires(end <= self.len)]
    #[ensures(true)]
    fn status(&self, end: usize) -> ExplicitStress {
        self.statuses
            .get(end)
            .copied()
            .unwrap_or(ExplicitStress::Unmarked)
    }

    #[requires(chars.len() == self.len)]
    #[ensures(true)]
    fn matches_reference(&self, chars: &[char]) -> bool {
        if !chars.iter().copied().any(acute_vowel) {
            return (0..=chars.len()).all(|end| self.status(end) == ExplicitStress::Unmarked);
        }
        let letters = chars
            .iter()
            .copied()
            .filter(|&value| value != ',')
            .collect::<Vec<_>>();
        let mut committed = [[ReferenceStress::default(); 2]; 2];
        let mut rank = 0;
        let mut saw_mark = false;
        let mut expected = ExplicitStress::Unmarked;
        for (offset, &value) in chars.iter().enumerate() {
            if value != ',' {
                if rank >= 2 {
                    committed = reference_stress_step(committed, &letters[rank - 2..=rank]);
                }
                saw_mark |= acute_vowel(value);
                let mut closed = committed;
                if rank > 0 {
                    closed = reference_stress_step(closed, &letters[rank - 1..=rank]);
                }
                let summary = reference_stress_step(closed, &letters[rank..=rank])[0][0];
                expected = if !saw_mark {
                    ExplicitStress::Unmarked
                } else if summary.marks == 1 && summary.last_mark + 1 == summary.nuclei {
                    ExplicitStress::Penultimate
                } else {
                    ExplicitStress::Misplaced
                };
                rank += 1;
            }
            if self.status(offset + 1) != expected {
                return false;
            }
        }
        true
    }
}

// Count complete nuclei and marked nuclei independently of StressPosition.
// The four boundary states are the two decisions needed by the raw rule.
#[invariant(marks <= nuclei && last_mark <= nuclei)]
#[derive(Clone, Copy, Default)]
struct ReferenceStress {
    nuclei: usize,
    marks: usize,
    last_mark: usize,
    consumed: bool,
}

#[requires(!letters.is_empty() && letters.len() <= 3)]
#[ensures(true)]
fn reference_stress_step(
    before: [[ReferenceStress; 2]; 2],
    letters: &[char],
) -> [[ReferenceStress; 2]; 2] {
    let first = letters[0];
    let second = letters.get(1).copied();
    let third = letters.get(2).copied();
    let pair = accepted_diphthong_pair(first, second, third);
    std::array::from_fn(|next| {
        std::array::from_fn(|after_next| {
            let diphthong = pair && after_next == 0;
            let single = single_vowel(first) && next == 0;
            let prior = before[usize::from(diphthong || single)][next];
            let consumes_next = !prior.consumed && diphthong;
            let add = !prior.consumed && (diphthong || (single && !is_y(first)));
            let marked =
                add && (acute_vowel(first) || (diphthong && second.is_some_and(acute_vowel)));
            let nuclei = prior.nuclei + usize::from(add);
            new!(ReferenceStress {
                nuclei,
                marks: prior.marks + usize::from(marked),
                last_mark: if marked { nuclei } else { prior.last_mark },
                consumed: consumes_next,
            })
        })
    })
}

#[requires(true)]
#[ensures(true)]
fn acute_vowel(value: char) -> bool {
    matches!(value, 'á' | 'é' | 'í' | 'ó' | 'ú')
}

#[invariant(true)]
#[derive(Clone, Copy, PartialEq, Eq)]
enum StressPosition {
    NoStress,
    Last,
    Penultimate,
    Invalid,
}

impl StressPosition {
    #[requires(true)]
    #[ensures(true)]
    fn push(self, stressed: bool) -> Self {
        match (self, stressed) {
            (Self::NoStress, false) => Self::NoStress,
            (Self::NoStress, true) => Self::Last,
            (Self::Last, false) => Self::Penultimate,
            _ => Self::Invalid,
        }
    }
}

#[invariant(true)]
#[derive(Clone, Copy)]
struct StressPath {
    stress: StressPosition,
    /// The previous choice was a diphthong that already consumed this letter.
    skip: bool,
}

#[invariant(true)]
#[derive(Clone, Copy)]
struct StressPaths {
    /// The two keys say whether a nucleus starts at each of the next two
    /// letters. Each path summarizes the same prefix under those assumptions.
    paths: [[StressPath; 2]; 2],
}

impl StressPaths {
    const EMPTY: Self = Self {
        paths: [[StressPath {
            stress: StressPosition::NoStress,
            skip: false,
        }; 2]; 2],
    };

    #[requires(true)]
    #[ensures(true)]
    fn advance(self, first: char, second: Option<char>, third: Option<char>) -> Self {
        let stressed = acute_vowel(first);
        let second_stressed = second.is_some_and(acute_vowel);
        let paths = [false, true].map(|next_is_nucleus| {
            [false, true].map(|after_next_is_nucleus| {
                count_work!();
                let nucleus =
                    Nucleus::at(first, second, third, next_is_nucleus, after_next_is_nucleus);
                let path = self.paths[usize::from(nucleus.exists())][usize::from(next_is_nucleus)];
                let (stress, skip) = match (path.skip, nucleus) {
                    (false, Nucleus::Diphthong) => {
                        (path.stress.push(stressed || second_stressed), true)
                    }
                    (false, Nucleus::Single) if !is_y(first) => (path.stress.push(stressed), false),
                    _ => (path.stress, false),
                };
                StressPath { stress, skip }
            })
        });
        Self { paths }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[requires(start <= chars.len())]
    #[ensures(true)]
    fn recursive_nucleus(chars: &[char], start: usize) -> Nucleus {
        let Some(start) = super::super::next_non_comma_index(chars, start) else {
            return Nucleus::None;
        };
        if let Some((semivowel, end)) = super::super::raw_diphthong_end(chars, start)
            && super::super::next_non_comma_index(chars, end).is_none_or(|next| {
                !super::super::matches_diphthong_semivowel(chars[next], semivowel)
            })
            && !recursive_nucleus(chars, end).exists()
        {
            return Nucleus::Diphthong;
        }
        if single_vowel(chars[start]) && !recursive_nucleus(chars, start + 1).exists() {
            return Nucleus::Single;
        }
        Nucleus::None
    }

    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn every_prefix_matches_direct_stress_recognition() {
        const ALPHABET: [char; 12] = ['a', 'á', 'e', 'i', 'í', 'ŭ', 'o', 'u', 'y', 'ý', 'b', ','];
        let mut letters = [' '; 5];
        for mut number in 0..ALPHABET.len().pow(letters.len() as u32) {
            for letter in &mut letters {
                *letter = ALPHABET[number % ALPHABET.len()];
                number /= ALPHABET.len();
            }
            for start in 0..=letters.len() {
                let expected = recursive_nucleus(&letters, start);
                assert_eq!(
                    super::super::starts_with_nucleus(&letters, start),
                    expected.exists()
                );
            }
            let index = NucleusIndex::new(&letters);
            let nuclei = index.read();
            for end in 0..=letters.len() {
                for start in 0..=end {
                    let expected = recursive_nucleus(&letters[..end], start);
                    assert_eq!(
                        nuclei.starts_within(start, end),
                        expected.exists(),
                        "{letters:?} {start}..{end}"
                    );
                    assert_eq!(nuclei.slice(start, end).starts(0), expected.exists());
                    assert_eq!(
                        nuclei.diphthong_end(start, end),
                        super::super::parse_diphthong_end(&letters[..end], start)
                    );
                    assert_eq!(
                        nuclei.single_end(start, end),
                        super::super::parse_single_vowel_end(&letters[..end], start)
                    );
                }
            }
            let prefixes = ExplicitStressPrefixes::new(&letters);
            for end in 0..=letters.len() {
                let prefix = &letters[..end];
                let expected = if !prefix.iter().copied().any(acute_vowel) {
                    ExplicitStress::Unmarked
                } else if crate::grammar::explicit_brivla_stress_is_valid_chars(prefix) {
                    ExplicitStress::Penultimate
                } else {
                    ExplicitStress::Misplaced
                };
                assert_eq!(prefixes.at(end), expected, "{prefix:?}");
            }
        }
    }
    #[test]
    #[should_panic]
    #[requires(true)]
    #[ensures(true)]
    fn unmarked_stress_index_rejects_an_end_after_its_input() {
        let _ = ExplicitStressPrefixes::new(&['b', 'a', 'b']).at(4);
    }

    #[cfg(feature = "morphology_work_test_hook")]
    #[test]
    #[requires(true)]
    #[ensures(true)]
    fn stressed_vowel_run_has_bounded_work() {
        for length in [128usize, 256, 512] {
            let candidate = format!("á{}", "o".repeat(length));
            let chars = candidate.chars().collect::<Vec<_>>();
            NUCLEUS_WORK.set(0);
            let stress = ExplicitStressPrefixes::new(&chars);
            for end in 0..=chars.len() {
                let _ = stress.at(end);
            }
            let stress_work = NUCLEUS_WORK.get();
            // Each prefix extends at most one path table and closes at most
            // two more. Each table extension visits four lookahead states.
            assert!(
                stress_work <= 15 * chars.len() + 1,
                "{length}: {stress_work}"
            );

            let input = format!("mi klama {candidate}");
            NUCLEUS_WORK.set(0);
            let result = crate::segment_words_with_modifiers_with_options_and_source_id(
                &input,
                &crate::MorphologyOptions::default(),
                None,
            );
            assert!(result.is_err());
            let total_work = NUCLEUS_WORK.get();
            assert!(total_work > stress_work, "{length}: {total_work}");
            assert!(total_work <= 16 * length * length, "{length}: {total_work}");
        }

        // Match the recovered morphology entry point used by vlasei.
        // Exercise the two glide runs and the reviewer's trailing y syllables.
        for length in [64usize, 128, 256] {
            let glides = "uo".repeat(length);
            for (case, input) in [
                ("stressed", format!("mi klama kla{glides}btábo")),
                ("plain", format!("mi klama {glides}bt")),
                (
                    "stressed with y syllables",
                    format!("mi klama kla{glides}btábo{}", "by".repeat(length)),
                ),
            ] {
                NUCLEUS_WORK.set(0);
                FORWARD_WORK.set(0);
                let result = crate::segment_words_with_modifiers_recovered_with_options_and_source_id_attempt(
                    &input,
                    &crate::MorphologyOptions::default(),
                    None,
                );
                assert!(!result.result.errors.is_empty());
                let total_work = NUCLEUS_WORK.get();
                let forward_work = FORWARD_WORK.get();
                println!("{case} k={length} total={total_work} forward={forward_work}");
                assert!(
                    (length..=64 * length * length).contains(&total_work),
                    "{length}: {total_work} indexed and forward steps for {input:?}"
                );
                assert!(
                    forward_work <= 16 * length * length,
                    "{length}: {forward_work} steps through freshly normalized suffixes"
                );
            }
        }
    }
}
