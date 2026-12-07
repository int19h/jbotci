use bityzba::{invariant, requires};

use super::{NucleusLookahead, accepted_diphthong_pair, single_vowel};

// Each entry maps the next two nucleus answers to the answer at this letter
// and the one after it. Commas leave both answers alone.
type Answers = [bool; 2];
type Step = [Answers; 4];

const PAIRS: Step = [[false, false], [false, true], [true, false], [true, true]];

#[invariant(next.len() == previous.len() && next.len() == full.len() && next.len() == non_y.len())]
#[invariant(!next.is_empty() && next.len() - 1 <= *leaves)]
#[invariant(leaves.is_power_of_two() && steps.len() / 2 == *leaves)]
#[derive(Debug)]
pub(super) struct ReferenceTable {
    next: Vec<usize>,
    previous: Vec<Option<usize>>,
    full: Vec<bool>,
    non_y: Vec<usize>,
    steps: Vec<Step>,
    leaves: usize,
}

#[cfg(feature = "expensive_contracts")]
pub(super) type Reference = ReferenceTable;
#[cfg(not(feature = "expensive_contracts"))]
pub(super) type Reference = ();

#[requires(true)]
#[ensures(true)]
pub(super) fn build(chars: &[char]) -> Reference {
    #[cfg(feature = "expensive_contracts")]
    {
        use bityzba::new;
        let len = chars.len();
        let mut next = vec![len; len + 1];
        let mut previous = vec![None; len + 1];
        for (at, &value) in chars.iter().enumerate() {
            previous[at + 1] = if value == ',' { previous[at] } else { Some(at) };
        }
        let leaves = len.next_power_of_two();
        let mut steps = vec![PAIRS; 2 * leaves];
        let mut full = vec![false; len + 1];
        let mut non_y = vec![len; len + 1];
        let mut after = [false, false];
        for (at, &value) in chars.iter().enumerate().rev() {
            non_y[at] = if super::is_y(value) {
                non_y[at + 1]
            } else {
                at
            };
            if value == ',' {
                next[at] = next[at + 1];
            } else {
                next[at] = at;
                let second = next[at + 1];
                let third = next.get(second + 1).copied().unwrap_or(len);
                let pair = accepted_diphthong_pair(
                    value,
                    chars.get(second).copied(),
                    chars.get(third).copied(),
                );
                steps[leaves + at] = PAIRS.map(|answers| answer(value, pair, answers));
                after = apply(steps[leaves + at], after);
            }
            full[at] = after[0];
        }
        for node in (1..leaves).rev() {
            steps[node] = steps[2 * node + 1].map(|answers| apply(steps[2 * node], answers));
        }
        new!(ReferenceTable {
            next,
            previous,
            full,
            non_y,
            steps,
            leaves
        })
    }
    #[cfg(not(feature = "expensive_contracts"))]
    {
        let _ = chars;
    }
}

impl NucleusLookahead<'_> {
    #[requires(start <= end && end <= self.chars.len())]
    #[ensures(true)]
    pub(in crate::segment) fn reference_all_y(self, start: usize, end: usize) -> bool {
        #[cfg(feature = "expensive_contracts")]
        {
            self.index.reference.non_y[self.offset + start] >= self.offset + end
        }
        #[cfg(not(feature = "expensive_contracts"))]
        {
            self.chars[start..end].iter().copied().all(super::is_y)
        }
    }
}

#[requires(true)]
#[ensures(true)]
pub(super) fn check(reference: &Reference, compare: impl FnOnce(&ReferenceTable) -> bool) -> bool {
    #[cfg(feature = "expensive_contracts")]
    {
        compare(reference)
    }
    #[cfg(not(feature = "expensive_contracts"))]
    {
        let _ = (reference, compare);
        true
    }
}

#[requires(true)]
#[ensures(ret[1] == after[0])]
fn answer(value: char, pair: bool, after: Answers) -> Answers {
    [
        (pair && !after[1]) || (single_vowel(value) && !after[0]),
        after[0],
    ]
}

#[requires(true)]
#[ensures(true)]
fn apply(step: Step, after: Answers) -> Answers {
    step[2 * usize::from(after[0]) + usize::from(after[1])]
}

impl ReferenceTable {
    #[requires(start <= view.chars.len())]
    #[ensures(true)]
    pub(super) fn next(&self, view: NucleusLookahead<'_>, start: usize) -> Option<usize> {
        let next = self.next[view.offset + start] - view.offset;
        (next < view.chars.len()).then_some(next)
    }

    #[requires(end <= view.chars.len())]
    #[ensures(true)]
    pub(super) fn previous(&self, view: NucleusLookahead<'_>, end: usize) -> Option<usize> {
        self.previous[view.offset + end].and_then(|at| at.checked_sub(view.offset))
    }

    #[requires(start <= end && end <= view.chars.len())]
    #[ensures(true)]
    pub(super) fn starts(&self, view: NucleusLookahead<'_>, start: usize, end: usize) -> bool {
        let first = self.next[view.offset + start];
        let cap = view.offset + end;
        if first >= cap || !single_vowel(view.chars[first - view.offset]) {
            return false;
        }
        if cap == self.full.len() - 1 {
            return self.full[first];
        }
        let last = self.previous[cap].expect("the first letter is before the cap");
        let Some(penultimate) = self.previous[last].filter(|&at| at >= first) else {
            return true;
        };
        // Closing a range can change the transitions at its last two letters.
        // Apply the raw rule there before composing the unchanged transitions.
        let last = view.chars[last - view.offset];
        let before_last = view.chars[penultimate - view.offset];
        let tail = answer(
            before_last,
            accepted_diphthong_pair(before_last, Some(last), None),
            [single_vowel(last), false],
        );
        self.fold(first, penultimate, tail)[0]
    }

    #[requires(start <= end && end <= self.leaves)]
    #[ensures(true)]
    fn fold(&self, start: usize, end: usize, mut after: Answers) -> Answers {
        let mut before = PAIRS;
        let mut left = self.leaves + start;
        let mut right = self.leaves + end;
        while left < right {
            if left % 2 == 1 {
                before = self.steps[left].map(|answers| apply(before, answers));
                left += 1;
            }
            if right % 2 == 1 {
                right -= 1;
                after = apply(self.steps[right], after);
            }
            left /= 2;
            right /= 2;
        }
        apply(before, after)
    }

    #[requires(start <= end && end <= view.chars.len())]
    #[ensures(true)]
    pub(super) fn single(
        &self,
        view: NucleusLookahead<'_>,
        start: usize,
        end: usize,
    ) -> Option<usize> {
        if start == end || !single_vowel(view.chars[start]) {
            return None;
        }
        (!self.starts(view, start + 1, end)).then_some(start + 1)
    }

    #[requires(start <= end && end <= view.chars.len())]
    #[ensures(true)]
    pub(super) fn diphthong(
        &self,
        view: NucleusLookahead<'_>,
        start: usize,
        end: usize,
    ) -> Option<(char, usize)> {
        if start == end {
            return None;
        }
        let second = self.next(view, start + 1).filter(|&at| at < end)?;
        let semivowel = super::super::diphthong_semivowel(view.chars[start], view.chars[second])?;
        let after = second + 1;
        let third = self.next(view, after).filter(|&at| at < end);
        if third
            .is_some_and(|at| super::super::matches_diphthong_semivowel(view.chars[at], semivowel))
        {
            return None;
        }
        (!self.starts(view, after, end)).then_some((semivowel, after))
    }
}
