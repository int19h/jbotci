use bityzba::{invariant, new, requires};
use std::cell::OnceCell;

use super::{accepted_diphthong_pair, is_y, single_vowel};

mod reference;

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
    reference: reference::Reference,
}

impl NucleusTable {
    #[requires(true)]
    #[ensures(ret.len() == chars.len())]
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
            anchors,
            reference: reference::build(chars),
        })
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

    /// The number of stored entries, for the table size checks of the tests.
    #[requires(true)]
    #[ensures(ret <= self.capacity())]
    pub(super) fn entries(&self) -> usize {
        self.table.get().map_or(0, |table| {
            table.ranks.len() + table.letters.len() + table.anchors.len()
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
    /// Take the letters without a copy.
    #[requires(true)]
    #[ensures(ret.chars().len() == old(chars.len()))]
    pub(crate) fn from_boxed(chars: Box<[char]>) -> Self {
        Self {
            text: chars,
            table: OnceCell::new(),
        }
    }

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
    pub(crate) fn chars(&self) -> &[char] {
        self.text.as_ref()
    }

    #[requires(true)]
    #[ensures(std::ptr::eq(ret.chars, self.chars()))]
    #[ensures(ret.offset == 0)]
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
///
/// The nucleus scan from a position `p` reads `first[p]`, then continues at
/// its end. So the nucleus ends that the scan from `p` reaches are the
/// ancestors of `p` in the forest where the parent of a position is the end
/// of its first nucleus. `chain_order` and `chain_size` number that forest in
/// preorder: `a` is a proper ancestor of `d` when `d` comes after `a` and
/// inside the subtree of `a`. `first_stressable[p]` is the first stressable
/// nucleus end that the scan from `p` reaches.
#[invariant(!first.is_empty() && first.last().unwrap().is_none())]
#[invariant(first_stressable.len() == first.len() && chain_order.len() == first.len() && chain_size.len() == first.len())]
#[derive(Debug)]
pub(super) struct SelectedNuclei {
    first: Box<[Option<SelectedNucleus>]>,
    first_stressable: Box<[Option<usize>]>,
    chain_order: Box<[usize]>,
    chain_size: Box<[usize]>,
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
        // Every parent is after its child, so one pass in each direction
        // numbers the forest without a stack.
        let parent = |at: usize| first[at].map(|nucleus| nucleus.end);
        let mut first_stressable = vec![None; end + 1];
        for at in (0..end).rev() {
            super::count_recognition_work!(Nucleus, Read);
            first_stressable[at] = first[at].and_then(|nucleus| {
                if nucleus.stressable {
                    Some(nucleus.end)
                } else {
                    first_stressable[nucleus.end]
                }
            });
        }
        let mut chain_size = vec![1; end + 1];
        for at in 0..=end {
            super::count_recognition_work!(Nucleus, Read);
            if let Some(parent) = parent(at) {
                chain_size[parent] += chain_size[at];
            }
        }
        let mut chain_order = vec![0; end + 1];
        // The next free preorder number below each position.
        let mut next_child = vec![0; end + 1];
        let mut next_root = 0;
        for at in (0..=end).rev() {
            super::count_recognition_work!(Nucleus, Read);
            let order = match parent(at) {
                Some(parent) => {
                    let order = next_child[parent];
                    next_child[parent] += chain_size[at];
                    order
                }
                None => {
                    let order = next_root;
                    next_root += chain_size[at];
                    order
                }
            };
            chain_order[at] = order;
            next_child[at] = order + 1;
        }
        new!(SelectedNuclei {
            first: first.into_boxed_slice(),
            first_stressable: first_stressable.into_boxed_slice(),
            chain_order: chain_order.into_boxed_slice(),
            chain_size: chain_size.into_boxed_slice(),
        })
    }

    /// Whether the nucleus scan from `start` reaches a nucleus that ends at
    /// `end`, and that nucleus is not the first stressable one of the scan.
    ///
    /// A nucleus that ends at `end` is stressable exactly when the letter
    /// before `end` is not a `y` letter: a single vowel is stressable unless
    /// it is a `y` letter, and a diphthong ends in `i` or `u`.
    #[requires(start < end && end + 1 < self.first.len())]
    #[requires(chars.len() + 1 == self.first.len())]
    #[ensures(true)]
    #[bityzba::expensive_ensures(ret == self.stressable_ends(start, self.first.len() - 1).skip(1).any(|nucleus_end| nucleus_end == end))]
    pub(super) fn is_later_stressable_end(&self, chars: &[char], start: usize, end: usize) -> bool {
        super::count_recognition_work!(Nucleus, Evaluate);
        let order = self.chain_order[start];
        let ancestor = self.chain_order[end];
        ancestor < order
            && order < ancestor + self.chain_size[end]
            && !is_y(chars[end - 1])
            && self.first_stressable[start] != Some(end)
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
    ) -> impl Iterator<Item = usize> + Clone + '_ {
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
#[cfg(test)]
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
    #[ensures(std::ptr::eq(ret.chars, &self.chars[start..end]))]
    #[ensures(ret.offset == self.offset + start && std::ptr::eq(ret.index, self.index))]
    pub(super) fn slice(self, start: usize, end: usize) -> Self {
        new!(NucleusLookahead {
            chars: &self.chars[start..end],
            index: self.index,
            offset: self.offset + start,
        })
    }

    #[requires(start <= end && end <= self.chars.len())]
    #[ensures(true)]
    #[bityzba::expensive_ensures(reference::check(&self.index.reference, |reference| reference.starts(self, start, end) == ret))]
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
    #[bityzba::expensive_ensures(reference::check(&self.index.reference, |reference| reference.next(self, start) == ret))]
    pub(super) fn next(self, start: usize) -> Option<usize> {
        let rank = self.index.rank(self.offset + start);
        (rank < self.index.rank(self.offset + self.chars.len()))
            .then(|| self.index.index(rank) - self.offset)
    }

    #[requires(end <= self.chars.len())]
    #[ensures(ret.is_none_or(|index| index < end))]
    #[bityzba::expensive_ensures(reference::check(&self.index.reference, |reference| reference.previous(self, end) == ret))]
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
    #[bityzba::expensive_ensures(reference::check(&self.index.reference, |reference| reference.diphthong(self, start, end) == ret))]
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
    #[bityzba::expensive_ensures(reference::check(&self.index.reference, |reference| reference.single(self, start, end) == ret))]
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
///
/// Product code does not use this table. The brivla loops read stress through
/// `StressMemo` and `PenultimateEnds`. Only reference walks build it: the
/// contracts compare the product answers with `every_brivla_word_end` in
/// `grammar.rs`, with `fresh_cvcy_fuhivla_core_before_end` and
/// `fresh_prefix_brivla_word_before_end` in `segment.rs`, and with the walk in
/// the contract of `penultimate_stress_ends`. Tests build it too.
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct StressPath {
    stress: StressPosition,
    /// The previous choice was a diphthong that already consumed this letter.
    skip: bool,
}

#[invariant(true)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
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

/// The state of the stress walk before a letter.
///
/// The walk decides the nucleus at a letter when it reads the two letters
/// after it. So the state holds up to two letters back, and `held` counts
/// them. On letters without commas, the held letters are the one or two
/// letters before the current position, so the count and the position give
/// them.
#[invariant(*held <= 2)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(super) struct StressState {
    paths: StressPaths,
    held: u8,
}

impl StressState {
    /// The state before the first letter of a word.
    #[requires(true)]
    #[ensures(ret.held == 0)]
    fn start() -> Self {
        new!(StressState {
            paths: StressPaths::EMPTY,
            held: 0,
        })
    }

    /// The state after the letter at `at`, as `ExplicitStressPrefixes::new`
    /// computes it.
    #[requires(at < chars.len() && usize::from(self.held) <= at)]
    #[requires(chars[at] != ',')]
    #[ensures(ret.held == (self.held + 1).min(2))]
    fn advance(self, chars: &[char], at: usize) -> Self {
        super::count_recognition_work!(ExplicitStress, Read);
        if self.held == 2 {
            new!(StressState {
                paths: self
                    .paths
                    .advance(chars[at - 2], Some(chars[at - 1]), Some(chars[at])),
                held: 2,
            })
        } else {
            new!(StressState {
                paths: self.paths,
                held: self.held + 1,
            })
        }
    }

    /// Whether the prefix that ends at `end` has penultimate stress. The
    /// walk closes the prefix as `ExplicitStressPrefixes::new` does, so the
    /// answer reads no letter at or after `end`.
    #[requires(end <= chars.len() && usize::from(self.held) <= end)]
    #[ensures(true)]
    fn is_penultimate(self, chars: &[char], end: usize) -> bool {
        let mut closed = self.paths;
        if self.held == 2 {
            closed = closed.advance(chars[end - 2], Some(chars[end - 1]), None);
        }
        if self.held >= 1 {
            closed = closed.advance(chars[end - 1], None, None);
        }
        closed.paths[0][0].stress == StressPosition::Penultimate
    }
}

/// The positions that bound the stress walk, for letters without commas.
///
/// An acute letter before a `y` letter is exempt: it can only be the glide
/// onset of a fu'ivla rafsi hyphen. `next_mark[p]` is the first acute letter at
/// or after `p` that is not exempt, and `next_y[p]` the first `y` letter at or
/// after `p`. Both are the letter count when there is none.
#[invariant(next_mark.len() == next_y.len() && !next_mark.is_empty())]
#[derive(Debug)]
pub(super) struct StressWindow {
    next_mark: Box<[usize]>,
    next_y: Box<[usize]>,
}

impl StressWindow {
    /// The number of table slots, for the slot accounting of the tests.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret == self.next_mark.len() + self.next_y.len())]
    pub(super) fn capacity(&self) -> usize {
        self.next_mark.len() + self.next_y.len()
    }

    // The comma check scans every letter, and cheap contracts run in release
    // builds, so it is an expensive contract (R1-H1 of #1253).
    #[requires(true)]
    #[bityzba::expensive_requires(!chars.contains(&','))]
    #[ensures(ret.next_mark.len() == chars.len() + 1)]
    pub(super) fn new(chars: &[char]) -> Self {
        let end = chars.len();
        let mut next_mark = vec![end; end + 1];
        let mut next_y = vec![end; end + 1];
        for at in (0..end).rev() {
            super::count_recognition_work!(ExplicitStress, Read);
            let exempt = chars.get(at + 1).copied().is_some_and(is_y);
            next_mark[at] = if acute_vowel(chars[at]) && !exempt {
                at
            } else {
                next_mark[at + 1]
            };
            next_y[at] = if is_y(chars[at]) { at } else { next_y[at + 1] };
        }
        new!(StressWindow {
            next_mark: next_mark.into_boxed_slice(),
            next_y: next_y.into_boxed_slice(),
        })
    }

    #[requires(true)]
    #[ensures(true)]
    fn len(&self) -> usize {
        self.next_mark.len() - 1
    }

    /// The first acute letter at or after `start` that is not exempt.
    #[requires(start <= self.len())]
    #[ensures(ret.is_none_or(|mark| mark >= start && mark < self.len()))]
    pub(super) fn first_mark(&self, start: usize) -> Option<usize> {
        let mark = self.next_mark[start];
        (mark < self.len()).then_some(mark)
    }

    /// The last end that a word with its first unexempt mark at `mark` can
    /// pass: the next unexempt mark at or after `mark + 3`, the second `y`
    /// letter after `mark`, or the end of the letters.
    #[requires(mark < self.len())]
    #[ensures(ret > mark && ret <= self.len())]
    pub(super) fn stop(&self, mark: usize) -> usize {
        let len = self.len();
        let next_mark = self.next_mark[(mark + 3).min(len)];
        let first_y = self.next_y[mark + 1];
        let second_y = if first_y < len {
            self.next_y[first_y + 1]
        } else {
            len
        };
        next_mark.min(second_y)
    }
}

/// The largest number of penultimate ends after one mark (bound L of #1253).
pub(super) const MAX_PENULTIMATE_ENDS: usize = 10;

/// The ends in `(mark, stop]` where the stress is penultimate and the last
/// letter is a vocalic nucleus, in ascending order.
#[invariant(*len <= MAX_PENULTIMATE_ENDS && mark < stop)]
#[invariant(ends[..*len].iter().all(|end| mark < end && end <= stop))]
#[invariant(ends[..*len].windows(2).all(|pair| pair[0] < pair[1]))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct PenultimateEnds {
    mark: usize,
    stop: usize,
    ends: [usize; MAX_PENULTIMATE_ENDS],
    len: usize,
}

impl PenultimateEnds {
    /// Walk the letters from `mark` to `stop`. `state` is the state of the
    /// walk at `mark`.
    #[requires(mark < stop && stop <= chars.len())]
    #[requires(usize::from(state.held) <= mark)]
    #[ensures(ret.mark == mark && ret.stop == stop)]
    pub(super) fn walk(chars: &[char], mark: usize, stop: usize, state: StressState) -> Self {
        let mut ends = [0; MAX_PENULTIMATE_ENDS];
        let mut len = 0;
        let mut state = state;
        for at in mark..stop {
            state = state.advance(chars, at);
            let end = at + 1;
            if state.is_penultimate(chars, end)
                && super::ends_with_vocalic_nucleus(chars, mark, end)
            {
                assert!(
                    len < MAX_PENULTIMATE_ENDS,
                    "bound L allows at most {MAX_PENULTIMATE_ENDS} penultimate ends"
                );
                ends[len] = end;
                len += 1;
            }
        }
        new!(PenultimateEnds {
            mark,
            stop,
            ends,
            len,
        })
    }

    /// An empty list, for a start with no unexempt mark after it.
    #[requires(true)]
    #[ensures(ret.as_slice().is_empty())]
    pub(super) fn none() -> Self {
        new!(PenultimateEnds {
            mark: 0,
            stop: 1,
            ends: [0; MAX_PENULTIMATE_ENDS],
            len: 0,
        })
    }

    #[requires(true)]
    #[ensures(ret.len() == self.len)]
    pub(crate) fn as_slice(&self) -> &[usize] {
        &self.ends[..self.len]
    }

    /// The ends in ascending order, without a borrow of the list.
    #[requires(true)]
    #[ensures(true)]
    pub(crate) fn into_ends(self) -> impl Iterator<Item = usize> {
        self.ends.into_iter().take(self.len)
    }
}

/// A position and the state of the stress walk before the letter there.
#[invariant(usize::from(state.held) <= *at)]
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
struct StressPoint {
    at: usize,
    state: StressState,
}

/// The memos of the stress walk for one spelling.
///
/// `at_mark` maps a point before the first unexempt mark at or after it to
/// the state at that mark. `ends` maps the state at a mark to its penultimate
/// ends. A state has a constant number of values, so each table has a
/// constant number of entries for each position.
#[invariant(true)]
#[derive(Debug, Default)]
pub(super) struct StressMemo {
    at_mark: std::cell::RefCell<std::collections::HashMap<StressPoint, StressState>>,
    ends: std::cell::RefCell<std::collections::HashMap<StressPoint, PenultimateEnds>>,
}

impl StressMemo {
    /// The number of hash slots of both tables, for the slot accounting.
    #[requires(true)]
    #[ensures(true)]
    pub(super) fn capacity(&self) -> u64 {
        let slots = self.at_mark.borrow().capacity() + self.ends.borrow().capacity();
        u64::try_from(slots).unwrap_or(u64::MAX)
    }

    /// The number of stored entries, for the table size checks of the tests.
    #[cfg(test)]
    #[requires(true)]
    #[ensures(ret <= self.capacity())]
    pub(super) fn entries(&self) -> u64 {
        (self.at_mark.borrow().len() + self.ends.borrow().len()) as u64
    }

    /// The penultimate ends of the words that start at `start`.
    ///
    /// The walk runs on the letters from `start` to the first unexempt mark,
    /// then to the stop of that mark (claims K0, K and K2 of #1253). The walk
    /// to the mark is a loop with a heap stack, because it can pass many
    /// letters.
    ///
    /// The comma check scans the letters after `start`. A request calls this
    /// function once for each word start, so a cheap check would read a
    /// quadratic number of letters in release builds. It is an expensive
    /// contract (R1-H1 of #1253).
    #[requires(start <= chars.len() && window.len() == chars.len())]
    #[bityzba::expensive_requires(!chars[start..].contains(&','))]
    #[ensures(ret.as_slice().iter().all(|end| *end > start))]
    pub(super) fn ends(
        &self,
        chars: &[char],
        window: &StressWindow,
        start: usize,
    ) -> PenultimateEnds {
        super::count_recognition_work!(ExplicitStress, Evaluate);
        let Some(mark) = window.first_mark(start) else {
            return PenultimateEnds::none();
        };
        let mut pending = Vec::new();
        let mut point = new!(StressPoint {
            at: start,
            state: StressState::start(),
        });
        let state = loop {
            if point.at == mark {
                break point.state;
            }
            if let Some(state) = self.at_mark.borrow().get(&point).copied() {
                break state;
            }
            pending.push(point);
            point = new!(StressPoint {
                at: point.at + 1,
                state: point.state.advance(chars, point.at),
            });
        };
        let mut at_mark = self.at_mark.borrow_mut();
        for point in pending {
            at_mark.insert(point, state);
        }
        drop(at_mark);
        let key = new!(StressPoint { at: mark, state });
        if let Some(ends) = self.ends.borrow().get(&key).copied() {
            return ends;
        }
        let ends = PenultimateEnds::walk(chars, mark, window.stop(mark), state);
        self.ends.borrow_mut().insert(key, ends);
        ends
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
    fn bounded_nucleus_views_match_the_direct_rules() {
        for input in ["aaaaii", "b,aaaaii", ",aa,aaii,,oa,u,"] {
            let chars = input.chars().collect::<Vec<_>>();
            let index = NucleusIndex::new(&chars);
            let full = index.read();
            for offset in 0..=chars.len() {
                for limit in offset..=chars.len() {
                    let view = full.slice(offset, limit);
                    let text = &chars[offset..limit];
                    for position in 0..=text.len() {
                        assert_eq!(
                            view.next(position),
                            super::super::next_non_comma_index(text, position)
                        );
                        assert_eq!(
                            view.previous(position),
                            text[..position].iter().rposition(|&letter| letter != ',')
                        );
                        for end in position..=text.len() {
                            let bounded = &text[..end];
                            assert_eq!(
                                view.starts_within(position, end),
                                reference_starts(bounded, position)
                            );
                            assert_eq!(
                                view.single_end(position, end),
                                super::super::parse_single_vowel_end(bounded, position)
                            );
                            assert_eq!(
                                view.diphthong_end(position, end),
                                super::super::parse_diphthong_end(bounded, position)
                            );
                        }
                    }
                }
            }
        }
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
    #[should_panic(expected = "at violated: end <= self.len")]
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
